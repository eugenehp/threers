//! OpenVDB files: the sparse voxel grids smoke, fire and cloud simulations
//! are exchanged in (Houdini, Blender, EmberGen all write them).
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use threers::loaders::vdb::VdbFile;
//! let file = VdbFile::parse(&std::fs::read("explosion.vdb")?)?;
//! let mut scene = threers::Scene::new();
//! // density, and temperature / flame where the file has them
//! scene.volumes.push(file.volume(8.0).expect("no density grid"));
//! # Ok(()) }
//! ```
//!
//! What is read: the standard `Tree_*_5_4_3` layout of float, double and
//! half-float grids, in file format 222 and later (OpenVDB 3 onwards), with
//! no compression, zlib, or Blosc over LZ4 or zlib, and with active-mask
//! compression; linear transforms (`AffineMap`, `UnitaryMap`, `ScaleMap`,
//! `ScaleTranslateMap`, their uniform forms, `TranslationMap`). Grids of
//! other types (vectors, points, masks) are skipped and listed in
//! [`VdbFile::skipped`]; a frustum transform or an instanced grid is an
//! error.
//!
//! Grids are kept sparse as read ([`VdbGrid`]: tiles and 8³ leaves) and made
//! dense over their active bounds when turned into a [`GridVolume`], so a
//! large simulation costs four bytes a voxel of its bounding box there.
//!
//! The format has no specification beyond OpenVDB's source; this follows
//! `io/Archive.cc`, `io/Compression.h`, `tree/RootNode.h`,
//! `tree/InternalNode.h`, `tree/LeafNode.h` and `math/Maps.cc`, and is
//! checked value for value against files and dumps written by OpenVDB 13
//! (`tests/vdb_fixtures`).

use crate::grid_volume::{GridVolume, VoxelGrid};
use crate::math::{Matrix4, Vector3};
use std::fmt;

const MAGIC: u64 = 0x5644_4220;
/// Node-mask (active-mask) compression and per-grid compression flags.
const VERSION_NODE_MASK_COMPRESSION: u32 = 222;
const VERSION_GRID_INSTANCING: u32 = 216;

/// The most voxels [`VdbGrid::dense`] fills: 2³⁰ (4 GB of `f32`), or 2²⁷
/// (512 MB) in wasm, where a failed allocation aborts the page.
#[cfg(not(target_arch = "wasm32"))]
pub const MAX_DENSE_VOXELS: u64 = 1 << 30;
#[cfg(target_arch = "wasm32")]
pub const MAX_DENSE_VOXELS: u64 = 1 << 27;

const COMPRESS_ZIP: u32 = 0x1;
const COMPRESS_ACTIVE_MASK: u32 = 0x2;
const COMPRESS_BLOSC: u32 = 0x4;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq)]
pub enum VdbError {
    /// Not an OpenVDB file.
    NotVdb,
    /// A file format version this reader does not handle.
    Version(u32),
    /// The data ended early or an offset points outside it.
    Truncated,
    /// Something in the file this reader does not support, named.
    Unsupported(String),
    /// A compressed block that did not decode.
    Corrupt(&'static str),
}

impl fmt::Display for VdbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VdbError::NotVdb => write!(f, "not an OpenVDB file"),
            VdbError::Version(v) => write!(
                f,
                "OpenVDB file format {v} is not supported (222 and later are)"
            ),
            VdbError::Truncated => write!(f, "OpenVDB file is truncated"),
            VdbError::Unsupported(s) => write!(f, "OpenVDB: {s} is not supported"),
            VdbError::Corrupt(s) => write!(f, "OpenVDB: corrupt {s}"),
        }
    }
}

impl std::error::Error for VdbError {}

type Result<T> = std::result::Result<T, VdbError>;

/// A grid's constant region: `2^log2` voxels a side from `origin`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VdbTile {
    pub origin: [i32; 3],
    pub log2: u32,
    pub value: f32,
    pub active: bool,
}

/// An 8³ block of voxels, z fastest as OpenVDB stores them.
#[derive(Debug, Clone, PartialEq)]
pub struct VdbLeaf {
    pub origin: [i32; 3],
    pub values: Box<[f32; 512]>,
    /// Which voxels are active, bit `n` of word `n / 64`.
    pub active: [u64; 8],
}

/// One scalar grid as read: its tiles and leaves, in index space.
#[derive(Debug, Clone, PartialEq)]
pub struct VdbGrid {
    pub name: String,
    /// The `class` metadata: `fog volume`, `level set`, or empty.
    pub class: String,
    /// Index space to world space: voxel `(i, j, k)`'s centre is at
    /// `index_to_world · (i, j, k, 1)`.
    pub index_to_world: Matrix4,
    pub background: f32,
    pub tiles: Vec<VdbTile>,
    pub leaves: Vec<VdbLeaf>,
}

impl VdbGrid {
    /// The smallest box (inclusive corners) holding every active voxel and
    /// active tile, `None` for an empty grid.
    pub fn active_bounds(&self) -> Option<([i32; 3], [i32; 3])> {
        let mut lo = [i32::MAX; 3];
        let mut hi = [i32::MIN; 3];
        let mut grow = |a: [i32; 3], b: [i32; 3]| {
            for c in 0..3 {
                lo[c] = lo[c].min(a[c]);
                hi[c] = hi[c].max(b[c]);
            }
        };
        for t in self.tiles.iter().filter(|t| t.active) {
            let n = (1i32 << t.log2) - 1;
            grow(t.origin, t.origin.map(|o| o.saturating_add(n)));
        }
        for l in &self.leaves {
            for (w, &word) in l.active.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let n = w * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let p = [
                        l.origin[0] + (n >> 6) as i32,
                        l.origin[1] + ((n >> 3) & 7) as i32,
                        l.origin[2] + (n & 7) as i32,
                    ];
                    grow(p, p);
                }
            }
        }
        (lo[0] <= hi[0]).then_some((lo, hi))
    }

    /// Every voxel's value over the box `lo`–`hi` (inclusive), x fastest;
    /// what is in neither a tile nor a leaf is the background. `None` for an
    /// empty box or one over [`MAX_DENSE_VOXELS`].
    pub fn dense(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<VoxelGrid> {
        let side = |c: usize| {
            (hi[c] as i64 - lo[c] as i64 + 1)
                .try_into()
                .ok()
                .filter(|&n: &u32| n > 0)
        };
        let dims = [side(0)?, side(1)?, side(2)?];
        if dims.iter().map(|&d| d as u64).product::<u64>() > MAX_DENSE_VOXELS {
            return None;
        }
        let (nx, ny) = (dims[0] as usize, dims[1] as usize);
        let mut values = vec![self.background; nx * ny * dims[2] as usize];
        let at = |p: [i32; 3]| {
            ((p[2] - lo[2]) as usize * ny + (p[1] - lo[1]) as usize) * nx + (p[0] - lo[0]) as usize
        };
        for t in &self.tiles {
            let n = 1i64 << t.log2;
            let a: [i32; 3] = std::array::from_fn(|c| t.origin[c].max(lo[c]));
            let b: [i32; 3] =
                std::array::from_fn(|c| (t.origin[c] as i64 + n - 1).min(hi[c] as i64) as i32);
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        values[at([x, y, z])] = t.value;
                    }
                }
            }
        }
        for l in &self.leaves {
            for n in 0..512usize {
                let p = [
                    l.origin[0] + (n >> 6) as i32,
                    l.origin[1] + ((n >> 3) & 7) as i32,
                    l.origin[2] + (n & 7) as i32,
                ];
                if (0..3).all(|c| p[c] >= lo[c] && p[c] <= hi[c]) {
                    values[at(p)] = l.values[n];
                }
            }
        }
        Some(VoxelGrid::new(dims, values))
    }

    /// Dense over its active bounds, and the transform that puts the unit
    /// cube those values fill where the grid is in the world
    /// ([`GridVolume::transform`]). `None` for an empty grid.
    pub fn to_voxel_grid(&self) -> Option<(VoxelGrid, Matrix4)> {
        let (lo, hi) = self.active_bounds()?;
        let grid = self.dense(lo, hi)?;
        Some((grid, self.unit_cube_transform(lo, hi)))
    }

    /// The transform taking the unit cube onto voxels `lo`–`hi`: sample
    /// `(i, j, k)` of a dense grid over them sits at the centre of its cell,
    /// which is the voxel's index-space position.
    pub fn unit_cube_transform(&self, lo: [i32; 3], hi: [i32; 3]) -> Matrix4 {
        let n = Vector3::new(
            (hi[0] - lo[0] + 1) as f32,
            (hi[1] - lo[1] + 1) as f32,
            (hi[2] - lo[2] + 1) as f32,
        );
        let start = Vector3::new(lo[0] as f32 - 0.5, lo[1] as f32 - 0.5, lo[2] as f32 - 0.5);
        self.index_to_world
            .multiply(&Matrix4::translation(start))
            .multiply(&Matrix4::scale(n))
    }
}

/// An OpenVDB file's scalar grids.
#[derive(Debug, Clone, PartialEq)]
pub struct VdbFile {
    pub grids: Vec<VdbGrid>,
    /// Grids left out, as `name (type)`.
    pub skipped: Vec<String>,
}

impl VdbFile {
    /// Read every scalar grid in `bytes`.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        parse(bytes)
    }

    /// The grid called `name`.
    pub fn grid(&self, name: &str) -> Option<&VdbGrid> {
        self.grids.iter().find(|g| g.name == name)
    }

    /// A [`GridVolume`] from the conventional grids: `density` (else the
    /// first grid) with extinction `density_scale` per world unit where it
    /// is 1, `temperature` as a black body in kelvin, `flame` as an orange
    /// emission of strength 4 — change any of them on the result.
    /// The extra grids are resampled into the density's bounds only as
    /// they are looked up, so each keeps its own resolution. `None` without
    /// a non-empty grid.
    pub fn volume(&self, density_scale: f32) -> Option<GridVolume> {
        let d = self.grid("density").or_else(|| self.grids.first())?;
        let (lo, hi) = d.active_bounds()?;
        let mut v = GridVolume::new(d.dense(lo, hi)?, Vector3::ZERO, Vector3::ONE, density_scale)
            .with_name(d.name.clone())
            .with_transform(d.unit_cube_transform(lo, hi));
        // Another grid, sampled over the density's unit cube.
        let (unit, dims) = (v.transform, v.density.dims);
        let aligned = |g: &VdbGrid| {
            let (glo, ghi) = g.active_bounds()?;
            let src = g.dense(glo, ghi)?;
            let to_src = g.unit_cube_transform(glo, ghi).invert().multiply(&unit);
            Some(VoxelGrid::from_fn(dims, |p| {
                src.sample(p.apply_matrix4(&to_src))
            }))
        };
        if let Some(t) = self
            .grid("temperature")
            .filter(|g| !std::ptr::eq(*g, d))
            .and_then(aligned)
        {
            v = v.with_temperature(t, 1.0);
        }
        if let Some(f) = self
            .grid("flame")
            .filter(|g| !std::ptr::eq(*g, d))
            .and_then(aligned)
        {
            v = v.with_emission(f, Vector3::new(1.0, 0.55, 0.2), 4.0);
        }
        Some(v)
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    version: u32,
    /// The grid being read's compression flags.
    compression: u32,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or(VdbError::Truncated)?;
        let s = self.bytes.get(self.at..end).ok_or(VdbError::Truncated)?;
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn coord(&mut self) -> Result<[i32; 3]> {
        Ok([self.i32()?, self.i32()?, self.i32()?])
    }
    fn vec3d(&mut self) -> Result<[f64; 3]> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }
    fn mask(&mut self, bits: usize) -> Result<Vec<u64>> {
        let words = bits / 64;
        let raw = self.take(words * 8)?;
        Ok(raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect())
    }
    /// A metadata table: `name → string value` for the string entries (the
    /// rest skipped by their byte counts).
    fn meta(&mut self) -> Result<Vec<(String, String)>> {
        let n = self.u32()?;
        let mut out = Vec::new();
        for _ in 0..n {
            let name = self.string()?;
            let ty = self.string()?;
            let size = self.u32()? as usize;
            let body = self.take(size)?;
            if ty == "string" {
                out.push((name, String::from_utf8_lossy(body).into_owned()));
            }
        }
        Ok(out)
    }
}

/// The scalar a grid's type name says it holds, and whether it is saved as
/// half floats; `None` for any other type.
fn scalar_kind(ty: &str) -> Option<(Scalar, bool)> {
    let (base, half) = match ty.strip_suffix("_HalfFloat") {
        Some(b) => (b, true),
        None => (ty, false),
    };
    match base {
        "Tree_float_5_4_3" => Some((Scalar::F32, half)),
        "Tree_double_5_4_3" => Some((Scalar::F64, half)),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scalar {
    F32,
    F64,
}

impl Scalar {
    fn size(self) -> usize {
        match self {
            Scalar::F32 => 4,
            Scalar::F64 => 8,
        }
    }
    fn read(self, b: &[u8]) -> f32 {
        match self {
            Scalar::F32 => f32::from_le_bytes(b[..4].try_into().unwrap()),
            Scalar::F64 => f64::from_le_bytes(b[..8].try_into().unwrap()) as f32,
        }
    }
}

fn parse(bytes: &[u8]) -> Result<VdbFile> {
    let mut r = Reader {
        bytes,
        at: 0,
        version: 0,
        compression: 0,
    };
    if bytes.len() < 8 || u64::from_le_bytes(bytes[..8].try_into().unwrap()) != MAGIC {
        return Err(VdbError::NotVdb);
    }
    r.at = 8;
    r.version = r.u32()?;
    if r.version < VERSION_NODE_MASK_COMPRESSION {
        return Err(VdbError::Version(r.version));
    }
    let _library = (r.u32()?, r.u32()?);
    let has_offsets = r.u8()? != 0;
    let _uuid = r.take(36)?;
    r.meta()?;
    if !has_offsets {
        return Err(VdbError::Unsupported("a file without grid offsets".into()));
    }
    let count = r.u32()?;
    let mut grids = Vec::new();
    let mut skipped = Vec::new();
    for _ in 0..count {
        let name = r.string()?;
        let ty = r.string()?;
        let parent = if r.version >= VERSION_GRID_INSTANCING {
            r.string()?
        } else {
            String::new()
        };
        let grid_pos = r.i64()?;
        let _block_pos = r.i64()?;
        let end_pos = r.i64()?;
        let next = usize::try_from(end_pos).map_err(|_| VdbError::Truncated)?;
        match scalar_kind(&ty) {
            Some(_) if !parent.is_empty() => {
                return Err(VdbError::Unsupported(format!("instanced grid {name}")));
            }
            Some((scalar, half)) => {
                let at = usize::try_from(grid_pos).map_err(|_| VdbError::Truncated)?;
                let mut g = Reader {
                    bytes,
                    at,
                    version: r.version,
                    compression: 0,
                };
                // Names carry a `[n]` suffix when a file has several of one
                // name; strip it, as OpenVDB does.
                let clean = name.split('\x1e').next().unwrap_or(&name).to_string();
                grids.push(read_grid(&mut g, clean, scalar, half)?);
            }
            None => skipped.push(format!("{name} ({ty})")),
        }
        r.at = next;
    }
    Ok(VdbFile { grids, skipped })
}

fn read_grid(r: &mut Reader, name: String, scalar: Scalar, half: bool) -> Result<VdbGrid> {
    r.compression = r.u32()?;
    let meta = r.meta()?;
    let class = meta
        .iter()
        .find(|(k, _)| k == "class")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let index_to_world = read_transform(r)?;

    // Topology.
    let buffers = r.i32()?;
    if buffers != 1 {
        return Err(VdbError::Unsupported(format!("{buffers} buffers per node")));
    }
    let background = scalar.read(r.take(scalar.size())?);
    let num_tiles = r.u32()?;
    let num_children = r.u32()?;
    let mut grid = VdbGrid {
        name,
        class,
        index_to_world,
        background,
        tiles: Vec::new(),
        leaves: Vec::new(),
    };
    for _ in 0..num_tiles {
        let origin = r.coord()?;
        let value = scalar.read(r.take(scalar.size())?);
        let active = r.u8()? != 0;
        grid.tiles.push(VdbTile {
            origin,
            log2: 12,
            value,
            active,
        });
    }
    // Leaves in the order their buffers follow: depth first, children in
    // index order.
    let mut leaf_masks: Vec<[i32; 3]> = Vec::new();
    for _ in 0..num_children {
        let origin = r.coord()?;
        read_internal(r, &mut grid, origin, 5, 7, scalar, half, &mut leaf_masks)?;
    }

    // Buffers: each leaf's mask again, then its values.
    for origin in leaf_masks {
        let mask = r.mask(512)?;
        let active: [u64; 8] = mask.try_into().unwrap();
        let mut values = Box::new([0.0f32; 512]);
        read_values(r, &mut values[..], &active, scalar, half, background)?;
        grid.leaves.push(VdbLeaf {
            origin,
            values,
            active,
        });
    }
    Ok(grid)
}

/// An internal node of `2^log2` children a side, whose children span
/// `2^child_total` voxels a side; recursing until the leaves, whose origins
/// it lists in order.
#[allow(clippy::too_many_arguments)]
fn read_internal(
    r: &mut Reader,
    grid: &mut VdbGrid,
    origin: [i32; 3],
    log2: u32,
    child_total: u32,
    scalar: Scalar,
    half: bool,
    leaves: &mut Vec<[i32; 3]>,
) -> Result<()> {
    let n = 1usize << (3 * log2);
    let child_mask = r.mask(n)?;
    let value_mask = r.mask(n)?;
    let mut values = vec![0.0f32; n];
    read_values(r, &mut values, &value_mask, scalar, half, grid.background)?;
    let local = |i: usize| {
        let x = (i >> (2 * log2)) as i32;
        let y = ((i >> log2) & ((1 << log2) - 1)) as i32;
        let z = (i & ((1 << log2) - 1)) as i32;
        [
            origin[0] + (x << child_total),
            origin[1] + (y << child_total),
            origin[2] + (z << child_total),
        ]
    };
    let on = |m: &[u64], i: usize| m[i >> 6] >> (i & 63) & 1 == 1;
    for (i, &v) in values.iter().enumerate() {
        if !on(&child_mask, i) && (on(&value_mask, i) || v != grid.background) {
            grid.tiles.push(VdbTile {
                origin: local(i),
                log2: child_total,
                value: v,
                active: on(&value_mask, i),
            });
        }
    }
    for i in (0..n).filter(|&i| on(&child_mask, i)) {
        let o = local(i);
        if child_total == 3 {
            // A leaf: only its mask here; values come with the buffers.
            r.mask(512)?;
            leaves.push(o);
        } else {
            read_internal(r, grid, o, child_total - 3, 3, scalar, half, leaves)?;
        }
    }
    Ok(())
}

/// `io::readCompressedValues`: `dest.len()` values of a node whose active
/// mask is `mask`, perhaps only the active ones stored, the inactive ones
/// restored from up to two stored values and a selection mask.
fn read_values(
    r: &mut Reader,
    dest: &mut [f32],
    mask: &[u64],
    scalar: Scalar,
    half: bool,
    background: f32,
) -> Result<()> {
    let n = dest.len();
    let meta = r.u8()?;
    let mut inactive0 = if meta == 0 { background } else { -background };
    let mut inactive1 = background;
    if matches!(meta, 2 | 4 | 5) {
        inactive0 = scalar.read(r.take(scalar.size())?);
        if meta == 5 {
            inactive1 = scalar.read(r.take(scalar.size())?);
        }
    }
    let selection = if matches!(meta, 3..=5) {
        Some(r.mask(n)?)
    } else {
        None
    };
    let on = |m: &[u64], i: usize| m[i >> 6] >> (i & 63) & 1 == 1;
    let masked = r.compression & COMPRESS_ACTIVE_MASK != 0 && meta != 6;
    let count = if masked {
        (0..n).filter(|&i| on(mask, i)).count()
    } else {
        n
    };
    let size = if half { 2 } else { scalar.size() };
    // `HalfWriter` writes nothing at all for no values — not even the block
    // length a full-float node writes for none.
    let raw = if half && count == 0 {
        Vec::new()
    } else {
        read_data(r, count * size)?
    };
    let value = |k: usize| {
        let b = &raw[k * size..];
        if half {
            f16_to_f32(u16::from_le_bytes([b[0], b[1]]))
        } else {
            scalar.read(b)
        }
    };
    if masked {
        let mut k = 0;
        for (i, d) in dest.iter_mut().enumerate() {
            *d = if on(mask, i) {
                k += 1;
                value(k - 1)
            } else if selection.as_ref().is_some_and(|s| on(s, i)) {
                inactive1
            } else {
                inactive0
            };
        }
    } else {
        for (i, d) in dest.iter_mut().enumerate() {
            *d = value(i);
        }
    }
    Ok(())
}

/// `io::readData`'s bytes: raw, zlib or Blosc as the grid says, each
/// compressed block behind its length (negative: stored raw).
fn read_data(r: &mut Reader, len: usize) -> Result<Vec<u8>> {
    if r.compression & (COMPRESS_BLOSC | COMPRESS_ZIP) == 0 {
        return Ok(r.take(len)?.to_vec());
    }
    let n = r.i64()?;
    if n <= 0 {
        let raw = r.take(n.unsigned_abs() as usize)?;
        if raw.len() != len {
            return Err(VdbError::Corrupt("uncompressed block length"));
        }
        return Ok(raw.to_vec());
    }
    let block = r.take(n as usize)?;
    let out = if r.compression & COMPRESS_BLOSC != 0 {
        blosc_decompress(block, len)?
    } else {
        super::deflate::inflate_zlib(block).map_err(|_| VdbError::Corrupt("zlib block"))?
    };
    if out.len() != len {
        return Err(VdbError::Corrupt("block length"));
    }
    Ok(out)
}

/// A Blosc 1 chunk: blocks of LZ4 or zlib, each perhaps split into one
/// stream per byte of the type, then byte-unshuffled.
fn blosc_decompress(src: &[u8], expected: usize) -> Result<Vec<u8>> {
    if src.len() < 16 {
        return Err(VdbError::Corrupt("Blosc header"));
    }
    let flags = src[2];
    let typesize = (src[3] as usize).max(1);
    let nbytes = u32::from_le_bytes(src[4..8].try_into().unwrap()) as usize;
    let blocksize = u32::from_le_bytes(src[8..12].try_into().unwrap()) as usize;
    if nbytes != expected {
        return Err(VdbError::Corrupt("Blosc chunk length"));
    }
    const MEMCPYED: u8 = 0x2;
    const SHUFFLE: u8 = 0x1;
    const BITSHUFFLE: u8 = 0x4;
    const NO_SPLIT: u8 = 0x10;
    if flags & MEMCPYED != 0 {
        return src
            .get(16..16 + nbytes)
            .map(<[u8]>::to_vec)
            .ok_or(VdbError::Corrupt("Blosc chunk"));
    }
    if flags & BITSHUFFLE != 0 {
        return Err(VdbError::Unsupported("Blosc bit-shuffle".into()));
    }
    if blocksize == 0 {
        return Ok(Vec::new());
    }
    let codec = flags >> 5;
    let nblocks = nbytes.div_ceil(blocksize);
    let mut out = Vec::with_capacity(nbytes);
    for b in 0..nblocks {
        let at = 16 + b * 4;
        let start = u32::from_le_bytes(
            src.get(at..at + 4)
                .ok_or(VdbError::Corrupt("Blosc block table"))?
                .try_into()
                .unwrap(),
        ) as usize;
        let bsize = blocksize.min(nbytes - b * blocksize);
        let leftover = bsize < blocksize;
        let split = flags & NO_SPLIT == 0 && typesize <= 16 && bsize / typesize >= 128 && !leftover;
        let streams = if split { typesize } else { 1 };
        let per = bsize / streams;
        let mut block = Vec::with_capacity(bsize);
        let mut p = start;
        for _ in 0..streams {
            let cbytes = i32::from_le_bytes(
                src.get(p..p + 4)
                    .ok_or(VdbError::Corrupt("Blosc stream"))?
                    .try_into()
                    .unwrap(),
            );
            p += 4;
            if cbytes < 0 {
                return Err(VdbError::Unsupported("Blosc run-length streams".into()));
            }
            let body = src
                .get(p..p + cbytes as usize)
                .ok_or(VdbError::Corrupt("Blosc stream"))?;
            p += cbytes as usize;
            if cbytes as usize == per {
                block.extend_from_slice(body);
                continue;
            }
            let data = match codec {
                1 => super::lz4_block::decode(body, per).ok_or(VdbError::Corrupt("LZ4 stream"))?,
                3 => super::deflate::inflate_zlib(body)
                    .map_err(|_| VdbError::Corrupt("zlib stream"))?,
                c => return Err(VdbError::Unsupported(format!("Blosc codec {c}"))),
            };
            if data.len() != per {
                return Err(VdbError::Corrupt("Blosc stream length"));
            }
            block.extend_from_slice(&data);
        }
        if block.len() != bsize {
            return Err(VdbError::Corrupt("Blosc block length"));
        }
        if flags & SHUFFLE != 0 && typesize > 1 {
            // Byte `k` of element `i` was stored at `k · n + i`.
            let n = bsize / typesize;
            let mut un = vec![0u8; bsize];
            for i in 0..n {
                for k in 0..typesize {
                    un[i * typesize + k] = block[k * n + i];
                }
            }
            un[n * typesize..].copy_from_slice(&block[n * typesize..]);
            block = un;
        }
        out.extend_from_slice(&block);
    }
    Ok(out)
}

/// A grid's `Transform`: a linear map, index to world, as a column-major
/// matrix acting on column vectors.
fn read_transform(r: &mut Reader) -> Result<Matrix4> {
    let ty = r.string()?;
    // OpenVDB's matrices act on row vectors (translation in the last row);
    // `rows[i][j]` is row i, column j — transposed into threers's layout.
    let affine = |r: &mut Reader| -> Result<Matrix4> {
        let mut m = Matrix4::identity();
        for i in 0..4 {
            for j in 0..4 {
                // Element (row j, column i) of the column-vector matrix.
                m.elements[i * 4 + j] = r.f64()? as f32;
            }
        }
        Ok(m)
    };
    let scale_translate = |scale: [f64; 3], t: [f64; 3]| {
        let mut m = Matrix4::identity();
        m.elements[0] = scale[0] as f32;
        m.elements[5] = scale[1] as f32;
        m.elements[10] = scale[2] as f32;
        m.elements[12] = t[0] as f32;
        m.elements[13] = t[1] as f32;
        m.elements[14] = t[2] as f32;
        m
    };
    match ty.as_str() {
        "AffineMap" | "UnitaryMap" => affine(r),
        "ScaleMap" | "UniformScaleMap" => {
            let scale = r.vec3d()?;
            for _ in 0..4 {
                r.vec3d()?;
            }
            Ok(scale_translate(scale, [0.0; 3]))
        }
        "ScaleTranslateMap" | "UniformScaleTranslateMap" => {
            let t = r.vec3d()?;
            let scale = r.vec3d()?;
            for _ in 0..4 {
                r.vec3d()?;
            }
            Ok(scale_translate(scale, t))
        }
        "TranslationMap" => {
            let t = r.vec3d()?;
            Ok(scale_translate([1.0; 3], t))
        }
        other => Err(VdbError::Unsupported(format!("transform {other}"))),
    }
}

/// IEEE 754 binary16 to f32, subnormals, infinities and NaN included.
fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = match exp {
        0 if frac == 0 => sign,
        0 => {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut f = frac;
            while f & 0x400 == 0 {
                f <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((f & 0x3ff) << 13)
        }
        0x1f => sign | 0x7f80_0000 | (frac << 13),
        _ => sign | ((exp + 127 - 15) << 23) | (frac << 13),
    };
    f32::from_bits(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_convert_exactly() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x7bff), 65504.0);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
        assert_eq!(f16_to_f32(0x03ff), 1023.0 * 2f32.powi(-24));
        assert_eq!(f16_to_f32(0x3555), 0.333_251_95);
        assert!(f16_to_f32(0x7c00).is_infinite());
        assert!(f16_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn not_a_vdb() {
        assert_eq!(
            VdbFile::parse(b"hello world, not a voxel").unwrap_err(),
            VdbError::NotVdb
        );
    }
}
