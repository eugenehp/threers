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
//! // and out again
//! std::fs::write("copy.vdb", file.write()?)?;
//! # Ok(()) }
//! ```
//!
//! What is read: the standard `Tree_*_5_4_3` layout of float, double and
//! half-float grids, and of grids of vectors of them (`vec3s`, `vec3d`:
//! velocity), in file format 222 and later (OpenVDB 3 onwards), with no
//! compression, zlib, or Blosc over LZ4 or zlib, and with active-mask
//! compression; linear transforms (`AffineMap`, `UnitaryMap`, `ScaleMap`,
//! `ScaleTranslateMap`, their uniform forms, `TranslationMap`). Grids of
//! other types (integers, points, masks) are skipped and listed in
//! [`VdbFile::skipped`]; a frustum transform or an instanced grid is an
//! error.
//!
//! Grids are kept sparse as read ([`VdbGrid`], [`VdbVectorGrid`]: tiles and
//! 8³ leaves) and made dense over their active bounds when turned into a
//! [`GridVolume`], so a large simulation costs four bytes a voxel of its
//! bounding box there.
//!
//! What is written ([`VdbFile::write`]): the same grids as single-precision
//! floats and vectors, in format 224 with active-mask compression and no
//! other, which every OpenVDB since version 3 reads. A grid comes from a
//! block of values ([`VdbGridOf::from_dense`]), a [`VoxelGrid`], a whole
//! [`GridVolume`] ([`VdbFile::from_volume`]), a fire
//! ([`Fire::vdb`](crate::fire::Fire::vdb)) or a geometry-nodes volume
//! ([`VdbGrid::from_node_volume`]).
//!
//! The format has no specification beyond OpenVDB's source; this follows
//! `io/Archive.cc`, `io/Compression.h`, `tree/RootNode.h`,
//! `tree/InternalNode.h`, `tree/LeafNode.h` and `math/Maps.cc`, and is
//! checked value for value against OpenVDB 13 in both directions: its
//! files read here, and the files written here read by it
//! (`tests/vdb_fixtures`, `tests/vdb_loader.rs`).

use crate::grid_volume::{GridVolume, VoxelGrid};
use crate::math::{Matrix4, Vector3};
use std::collections::BTreeMap;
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

/// What a grid holds at each voxel: `f32`, or `[f32; 3]` in a vector grid.
pub trait VdbValue: Copy + PartialEq + fmt::Debug + 'static {
    /// How many floats a value is.
    const COMPONENTS: usize;
    const ZERO: Self;
    /// The name OpenVDB gives a tree of these.
    #[doc(hidden)]
    const TREE: &'static str;
    /// A value from each of its floats.
    fn from_fn(f: impl FnMut(usize) -> f32) -> Self;
    /// Float `c` of it.
    fn get(&self, c: usize) -> f32;
    /// Every float negated.
    fn negated(self) -> Self {
        Self::from_fn(|c| -self.get(c))
    }
}

impl VdbValue for f32 {
    const COMPONENTS: usize = 1;
    const ZERO: Self = 0.0;
    const TREE: &'static str = "Tree_float_5_4_3";
    fn from_fn(mut f: impl FnMut(usize) -> f32) -> Self {
        f(0)
    }
    fn get(&self, _: usize) -> f32 {
        *self
    }
}

impl VdbValue for [f32; 3] {
    const COMPONENTS: usize = 3;
    const ZERO: Self = [0.0; 3];
    const TREE: &'static str = "Tree_vec3s_5_4_3";
    fn from_fn(f: impl FnMut(usize) -> f32) -> Self {
        std::array::from_fn(f)
    }
    fn get(&self, c: usize) -> f32 {
        self[c]
    }
}

/// A grid's constant region: `2^log2` voxels a side from `origin`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VdbTileOf<T> {
    pub origin: [i32; 3],
    pub log2: u32,
    pub value: T,
    pub active: bool,
}

/// A scalar grid's tile.
pub type VdbTile = VdbTileOf<f32>;

/// An 8³ block of voxels, z fastest as OpenVDB stores them.
#[derive(Debug, Clone, PartialEq)]
pub struct VdbLeafOf<T> {
    pub origin: [i32; 3],
    pub values: Box<[T; 512]>,
    /// Which voxels are active, bit `n` of word `n / 64`.
    pub active: [u64; 8],
}

/// A scalar grid's leaf.
pub type VdbLeaf = VdbLeafOf<f32>;

/// One grid: its tiles and leaves, in index space.
#[derive(Debug, Clone, PartialEq)]
pub struct VdbGridOf<T> {
    pub name: String,
    /// The `class` metadata: `fog volume`, `level set`, `staggered`, or
    /// empty.
    pub class: String,
    /// The grid's other string metadata, as `(name, value)` — a vector
    /// grid's `vector_type` among them. What OpenVDB writes about the file
    /// itself (`file_compression` and the like) is left out.
    pub metadata: Vec<(String, String)>,
    /// Index space to world space: voxel `(i, j, k)`'s centre is at
    /// `index_to_world · (i, j, k, 1)`.
    pub index_to_world: Matrix4,
    pub background: T,
    pub tiles: Vec<VdbTileOf<T>>,
    pub leaves: Vec<VdbLeafOf<T>>,
}

/// A grid of floats: density, temperature, a signed distance.
pub type VdbGrid = VdbGridOf<f32>;

/// A grid of vectors: velocity, a gradient, a colour.
pub type VdbVectorGrid = VdbGridOf<[f32; 3]>;

impl<T: VdbValue> VdbGridOf<T> {
    /// An empty grid.
    pub fn new(name: impl Into<String>, index_to_world: Matrix4, background: T) -> Self {
        Self {
            name: name.into(),
            class: String::new(),
            metadata: Vec::new(),
            index_to_world,
            background,
            tiles: Vec::new(),
            leaves: Vec::new(),
        }
    }

    /// A grid from a block of `dims` values, x fastest, whose first is voxel
    /// `lo`. Voxels that are not the background are active; leaves with none
    /// are left out, which is what makes the grid sparse.
    ///
    /// # Panics
    /// If `values` is not `dims[0] * dims[1] * dims[2]` long.
    pub fn from_dense(
        name: impl Into<String>,
        dims: [u32; 3],
        values: &[T],
        lo: [i32; 3],
        index_to_world: Matrix4,
        background: T,
    ) -> Self {
        let n = dims.map(|d| d as usize);
        assert_eq!(
            values.len(),
            n[0] * n[1] * n[2],
            "VdbGrid: values for {dims:?}"
        );
        let mut grid = Self::new(name, index_to_world, background);
        if values.is_empty() {
            return grid;
        }
        // Leaves by their place in a lattice of 8³ blocks over the values.
        let first = lo.map(|c| c.div_euclid(8));
        let last: [i32; 3] = std::array::from_fn(|c| (lo[c] + dims[c] as i32 - 1).div_euclid(8));
        for bx in first[0]..=last[0] {
            for by in first[1]..=last[1] {
                for bz in first[2]..=last[2] {
                    let origin = [bx * 8, by * 8, bz * 8];
                    let mut leaf = Box::new([background; 512]);
                    let mut active = [0u64; 8];
                    for x in 0..8usize {
                        let i = origin[0] + x as i32 - lo[0];
                        if i < 0 || i >= dims[0] as i32 {
                            continue;
                        }
                        for y in 0..8usize {
                            let j = origin[1] + y as i32 - lo[1];
                            if j < 0 || j >= dims[1] as i32 {
                                continue;
                            }
                            for z in 0..8usize {
                                let k = origin[2] + z as i32 - lo[2];
                                if k < 0 || k >= dims[2] as i32 {
                                    continue;
                                }
                                let v =
                                    values[(k as usize * n[1] + j as usize) * n[0] + i as usize];
                                if v != background {
                                    let at = (x << 6) | (y << 3) | z;
                                    leaf[at] = v;
                                    active[at >> 6] |= 1 << (at & 63);
                                }
                            }
                        }
                    }
                    if active != [0; 8] {
                        grid.leaves.push(VdbLeafOf {
                            origin,
                            values: leaf,
                            active,
                        });
                    }
                }
            }
        }
        grid
    }

    /// With the `class` metadata set: `fog volume`, `level set`, `staggered`.
    pub fn with_class(mut self, class: impl Into<String>) -> Self {
        self.class = class.into();
        self
    }

    /// With a string metadata entry, replacing one of that name.
    pub fn with_metadata(mut self, name: &str, value: impl Into<String>) -> Self {
        self.metadata.retain(|(k, _)| k != name);
        self.metadata.push((name.to_string(), value.into()));
        self
    }

    /// The string metadata entry called `name`.
    pub fn metadata(&self, name: &str) -> Option<&str> {
        self.metadata
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// How many voxels are active, tiles counted whole.
    pub fn active_voxels(&self) -> u64 {
        let leaves: u64 = self
            .leaves
            .iter()
            .map(|l| l.active.iter().map(|w| w.count_ones() as u64).sum::<u64>())
            .sum();
        let tiles: u64 = self
            .tiles
            .iter()
            .filter(|t| t.active)
            .map(|t| 1u64 << (3 * t.log2))
            .sum();
        leaves + tiles
    }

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

    /// Every voxel's value over the box `lo`–`hi` (inclusive), x fastest,
    /// with the box's sides; what is in neither a tile nor a leaf is the
    /// background. `None` for an empty box or one over
    /// [`MAX_DENSE_VOXELS`].
    pub fn dense_values(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<([u32; 3], Vec<T>)> {
        let side = |c: usize| {
            (hi[c] as i64 - lo[c] as i64 + 1)
                .try_into()
                .ok()
                .filter(|&n: &u32| n > 0)
        };
        let dims = [side(0)?, side(1)?, side(2)?];
        if dims.iter().map(|&d| d as u64).product::<u64>() > MAX_DENSE_VOXELS / T::COMPONENTS as u64
        {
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
        Some((dims, values))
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

/// The index-to-world transform of a grid whose voxels `(0, 0, 0)` onward
/// are the samples of a [`VoxelGrid`] of `dims` filling `unit_cube`'s image
/// of the unit cube.
fn index_transform(dims: [u32; 3], unit_cube: &Matrix4) -> Matrix4 {
    let inv = Vector3::new(
        1.0 / dims[0] as f32,
        1.0 / dims[1] as f32,
        1.0 / dims[2] as f32,
    );
    unit_cube
        .multiply(&Matrix4::scale(inv))
        .multiply(&Matrix4::translation(Vector3::new(0.5, 0.5, 0.5)))
}

impl VdbGridOf<f32> {
    /// A grid from a [`VoxelGrid`] that fills `unit_cube`'s image of the
    /// unit cube ([`GridVolume::transform`]), with a background of 0: what
    /// is 0 is left out.
    pub fn from_voxel_grid(name: impl Into<String>, grid: &VoxelGrid, unit_cube: &Matrix4) -> Self {
        Self::from_dense(
            name,
            grid.dims,
            &grid.values,
            [0; 3],
            index_transform(grid.dims, unit_cube),
            0.0,
        )
    }

    /// Every voxel's value over the box `lo`–`hi` (inclusive), x fastest;
    /// what is in neither a tile nor a leaf is the background. `None` for an
    /// empty box or one over [`MAX_DENSE_VOXELS`].
    pub fn dense(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<VoxelGrid> {
        let (dims, values) = self.dense_values(lo, hi)?;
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
}

#[cfg(not(threers_lean))]
impl VdbGridOf<f32> {
    /// A geometry-nodes [`Volume`](crate::geometry_nodes::Volume) as a grid:
    /// a density as a `fog volume`, what is not the background active; a
    /// signed distance as a `level set`, its band active and the stored
    /// inside left inactive, as OpenVDB keeps one.
    pub fn from_node_volume(
        name: impl Into<String>,
        volume: &crate::geometry_nodes::Volume,
    ) -> Self {
        use crate::geometry_nodes::GridKind;
        let size = volume.voxel_size;
        let to_world = Matrix4::translation(volume.origin + Vector3::new(0.5, 0.5, 0.5) * size)
            .multiply(&Matrix4::scale(Vector3::new(size, size, size)));
        let sdf = volume.kind == GridKind::Sdf;
        let mut grid = Self::new(name, to_world, volume.background).with_class(if sdf {
            "level set"
        } else {
            "fog volume"
        });
        let mut keys: Vec<[i64; 3]> = volume.blocks.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let Some(origin) = key
                .map(|c| i32::try_from(c * 8).ok())
                .into_iter()
                .collect::<Option<Vec<i32>>>()
            else {
                continue;
            };
            let mut values = Box::new([volume.background; 512]);
            let mut active = [0u64; 8];
            let mut stored = false;
            for (n, v) in values.iter_mut().enumerate() {
                let (x, y, z) = ((n >> 6) as i64, ((n >> 3) & 7) as i64, (n & 7) as i64);
                *v = volume.at(key[0] * 8 + x, key[1] * 8 + y, key[2] * 8 + z);
                stored |= *v != volume.background;
                let on = if sdf {
                    v.abs() < volume.background
                } else {
                    *v != volume.background
                };
                if on {
                    active[n >> 6] |= 1 << (n & 63);
                }
            }
            if stored {
                grid.leaves.push(VdbLeafOf {
                    origin: [origin[0], origin[1], origin[2]],
                    values,
                    active,
                });
            }
        }
        grid
    }

    /// The grid as a geometry-nodes [`Volume`](crate::geometry_nodes::Volume),
    /// a signed distance if its class is `level set`. An error for a grid
    /// whose voxels are not cubes square to the axes, or with more voxels
    /// than a volume holds.
    pub fn to_node_volume(&self) -> std::result::Result<crate::geometry_nodes::Volume, String> {
        use crate::geometry_nodes::volume::{Volume, MAX_VOXELS};
        let e = &self.index_to_world.elements;
        let square = [1, 2, 3, 4, 6, 7, 8, 9, 11].iter().all(|&i| e[i] == 0.0)
            && e[0] > 0.0
            && (e[5] - e[0]).abs() <= e[0] * 1e-5
            && (e[10] - e[0]).abs() <= e[0] * 1e-5;
        if !square {
            return Err(format!(
                "grid {}: voxels that are not axis-aligned cubes",
                self.name
            ));
        }
        let size = e[0];
        let origin = Vector3::new(e[12], e[13], e[14]) - Vector3::new(0.5, 0.5, 0.5) * size;
        let mut volume = if self.class == "level set" {
            Volume::new_sdf(origin, size, self.background)?
        } else {
            Volume::new(origin, size)?
        };
        volume.background = self.background;
        let kept = |t: &&VdbTileOf<f32>| t.active || t.value != self.background;
        let voxels = self.leaves.len() as u128 * 512
            + self
                .tiles
                .iter()
                .filter(kept)
                .map(|t| 1u128 << (3 * t.log2))
                .sum::<u128>();
        if voxels > MAX_VOXELS as u128 {
            return Err(format!(
                "grid {}: {voxels} voxels; at most {MAX_VOXELS}",
                self.name
            ));
        }
        for t in self.tiles.iter().filter(kept) {
            let n = 1i64 << t.log2;
            let o = t.origin.map(i64::from);
            for x in 0..n {
                for y in 0..n {
                    for z in 0..n {
                        volume.set(o[0] + x, o[1] + y, o[2] + z, t.value);
                    }
                }
            }
        }
        for l in &self.leaves {
            let o = l.origin.map(i64::from);
            for (n, &v) in l.values.iter().enumerate() {
                if v != self.background {
                    let (x, y, z) = ((n >> 6) as i64, ((n >> 3) & 7) as i64, (n & 7) as i64);
                    volume.set(o[0] + x, o[1] + y, o[2] + z, v);
                }
            }
        }
        Ok(volume)
    }
}

impl VdbGridOf<[f32; 3]> {
    /// A vector grid from one [`VoxelGrid`] a component, all of one size,
    /// filling `unit_cube`'s image of the unit cube; the background is zero.
    ///
    /// # Panics
    /// If the three are not the same size.
    pub fn from_voxel_grids(
        name: impl Into<String>,
        components: [&VoxelGrid; 3],
        unit_cube: &Matrix4,
    ) -> Self {
        let dims = components[0].dims;
        assert!(
            components.iter().all(|g| g.dims == dims),
            "VdbVectorGrid: components of different sizes"
        );
        let values: Vec<[f32; 3]> = (0..components[0].values.len())
            .map(|i| components.map(|g| g.values[i]))
            .collect();
        Self::from_dense(
            name,
            dims,
            &values,
            [0; 3],
            index_transform(dims, unit_cube),
            [0.0; 3],
        )
    }

    /// Each component dense over the box `lo`–`hi` (inclusive). `None` for
    /// an empty box or one too large.
    pub fn components(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<[VoxelGrid; 3]> {
        let (dims, values) = self.dense_values(lo, hi)?;
        Some(std::array::from_fn(|c| {
            VoxelGrid::new(dims, values.iter().map(|v| v[c]).collect())
        }))
    }
}

/// An OpenVDB file's grids.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VdbFile {
    /// The grids of floats.
    pub grids: Vec<VdbGrid>,
    /// The grids of vectors.
    pub vector_grids: Vec<VdbVectorGrid>,
    /// Grids left out, as `name (type)`.
    pub skipped: Vec<String>,
}

impl VdbFile {
    /// Read every float and vector grid in `bytes`.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        parse(bytes)
    }

    /// The file's bytes, as OpenVDB reads them: format 224, each grid's
    /// values uncompressed but for the inactive ones left out (active-mask
    /// compression). An error for a tile that is not one of the tree's
    /// three sizes (8, 128 or 4096 voxels a side, at a multiple of its
    /// size) or a leaf whose origin is not a multiple of 8.
    pub fn write(&self) -> Result<Vec<u8>> {
        write(self)
    }

    /// The float grid called `name`.
    pub fn grid(&self, name: &str) -> Option<&VdbGrid> {
        self.grids.iter().find(|g| g.name == name)
    }

    /// The vector grid called `name`.
    pub fn vector_grid(&self, name: &str) -> Option<&VdbVectorGrid> {
        self.vector_grids.iter().find(|g| g.name == name)
    }

    /// The grids of a [`GridVolume`], under the names [`VdbFile::volume`]
    /// reads them back by: `density`, and `temperature` and `flame` where
    /// the volume has them. Each keeps its own resolution. What the volume
    /// says of how it looks (its extinction, albedo and colours) is not in
    /// the file.
    pub fn from_volume(volume: &GridVolume) -> Self {
        let fog = |name: &str, g: &VoxelGrid| {
            VdbGrid::from_voxel_grid(name, g, &volume.transform).with_class("fog volume")
        };
        let mut grids = vec![fog("density", &volume.density)];
        if let Some(t) = &volume.temperature {
            grids.push(fog("temperature", t));
        }
        if let Some(e) = &volume.emission {
            grids.push(fog("flame", e));
        }
        Self {
            grids,
            ..Self::default()
        }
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

/// What a grid's type name says it holds: floats or doubles, one or three
/// to a value, perhaps saved as half floats. `None` for any other type.
fn kind_of(ty: &str) -> Option<Kind> {
    let (base, half) = match ty.strip_suffix("_HalfFloat") {
        Some(b) => (b, true),
        None => (ty, false),
    };
    let (scalar, components) = match base {
        "Tree_float_5_4_3" => (Scalar::F32, 1),
        "Tree_double_5_4_3" => (Scalar::F64, 1),
        "Tree_vec3s_5_4_3" => (Scalar::F32, 3),
        "Tree_vec3d_5_4_3" => (Scalar::F64, 3),
        _ => return None,
    };
    Some(Kind {
        scalar,
        components,
        half,
    })
}

#[derive(Clone, Copy, PartialEq)]
struct Kind {
    scalar: Scalar,
    components: usize,
    half: bool,
}

impl Kind {
    /// Bytes of a value stored whole (a background, a tile).
    fn size(self) -> usize {
        self.scalar.size() * self.components
    }
    fn read<T: VdbValue>(self, b: &[u8]) -> T {
        T::from_fn(|c| self.scalar.read(&b[c * self.scalar.size()..]))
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
    let mut file = VdbFile::default();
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
        match kind_of(&ty) {
            Some(_) if !parent.is_empty() => {
                return Err(VdbError::Unsupported(format!("instanced grid {name}")));
            }
            Some(kind) => {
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
                if kind.components == 1 {
                    file.grids.push(read_grid(&mut g, clean, kind)?);
                } else {
                    file.vector_grids.push(read_grid(&mut g, clean, kind)?);
                }
            }
            None => file.skipped.push(format!("{name} ({ty})")),
        }
        r.at = next;
    }
    Ok(file)
}

fn read_grid<T: VdbValue>(r: &mut Reader, name: String, kind: Kind) -> Result<VdbGridOf<T>> {
    r.compression = r.u32()?;
    let mut metadata = r.meta()?;
    let class = metadata
        .iter()
        .find(|(k, _)| k == "class")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    metadata.retain(|(k, _)| k != "class" && k != "name" && !k.starts_with("file_"));
    let index_to_world = read_transform(r)?;

    // Topology.
    let buffers = r.i32()?;
    if buffers != 1 {
        return Err(VdbError::Unsupported(format!("{buffers} buffers per node")));
    }
    let background: T = kind.read(r.take(kind.size())?);
    let num_tiles = r.u32()?;
    let num_children = r.u32()?;
    let mut grid = VdbGridOf {
        name,
        class,
        metadata,
        index_to_world,
        background,
        tiles: Vec::new(),
        leaves: Vec::new(),
    };
    for _ in 0..num_tiles {
        let origin = r.coord()?;
        let value = kind.read(r.take(kind.size())?);
        let active = r.u8()? != 0;
        grid.tiles.push(VdbTileOf {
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
        read_internal(r, &mut grid, origin, 5, 7, kind, &mut leaf_masks)?;
    }

    // Buffers: each leaf's mask again, then its values.
    for origin in leaf_masks {
        let mask = r.mask(512)?;
        let active: [u64; 8] = mask.try_into().unwrap();
        let mut values = Box::new([T::ZERO; 512]);
        read_values(r, &mut values[..], &active, kind, background)?;
        grid.leaves.push(VdbLeafOf {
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
fn read_internal<T: VdbValue>(
    r: &mut Reader,
    grid: &mut VdbGridOf<T>,
    origin: [i32; 3],
    log2: u32,
    child_total: u32,
    kind: Kind,
    leaves: &mut Vec<[i32; 3]>,
) -> Result<()> {
    let n = 1usize << (3 * log2);
    let child_mask = r.mask(n)?;
    let value_mask = r.mask(n)?;
    let mut values = vec![T::ZERO; n];
    read_values(r, &mut values, &value_mask, kind, grid.background)?;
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
            grid.tiles.push(VdbTileOf {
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
            read_internal(r, grid, o, child_total - 3, 3, kind, leaves)?;
        }
    }
    Ok(())
}

/// `io::readCompressedValues`: `dest.len()` values of a node whose active
/// mask is `mask`, perhaps only the active ones stored, the inactive ones
/// restored from up to two stored values and a selection mask.
fn read_values<T: VdbValue>(
    r: &mut Reader,
    dest: &mut [T],
    mask: &[u64],
    kind: Kind,
    background: T,
) -> Result<()> {
    let n = dest.len();
    let meta = r.u8()?;
    let mut inactive0 = if meta == 0 {
        background
    } else {
        background.negated()
    };
    let mut inactive1 = background;
    if matches!(meta, 2 | 4 | 5) {
        inactive0 = kind.read(r.take(kind.size())?);
        if meta == 5 {
            inactive1 = kind.read(r.take(kind.size())?);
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
    // One float's bytes, and one value's.
    let float = if kind.half { 2 } else { kind.scalar.size() };
    let size = float * kind.components;
    // `HalfWriter` writes nothing at all for no values — not even the block
    // length a full-float node writes for none.
    let raw = if kind.half && count == 0 {
        Vec::new()
    } else {
        read_data(r, count * size)?
    };
    let value = |k: usize| {
        T::from_fn(|c| {
            let b = &raw[k * size + c * float..];
            if kind.half {
                f16_to_f32(u16::from_le_bytes([b[0], b[1]]))
            } else {
                kind.scalar.read(b)
            }
        })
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

// Writing.

/// The file format written: the one OpenVDB has written since version 3.2.
const VERSION_WRITTEN: u32 = 224;

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn string(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    fn coord(&mut self, c: [i32; 3]) {
        c.iter().for_each(|&v| self.i32(v));
    }
    fn vec3d(&mut self, v: [f64; 3]) {
        v.iter().for_each(|&c| self.f64(c));
    }
    fn mask(&mut self, m: &[u64]) {
        m.iter()
            .for_each(|w| self.0.extend_from_slice(&w.to_le_bytes()));
    }
    fn value<T: VdbValue>(&mut self, v: T) {
        for c in 0..T::COMPONENTS {
            self.0.extend_from_slice(&v.get(c).to_le_bytes());
        }
    }
    fn meta_string(&mut self, name: &str, value: &str) {
        self.string(name);
        self.string("string");
        self.string(value);
    }
}

/// A node of 16³ children: leaves, and tiles of 8 voxels a side.
struct Lower<'a, T> {
    /// What a slot with neither a leaf nor a tile holds.
    fill: (T, bool),
    tiles: BTreeMap<usize, (T, bool)>,
    leaves: BTreeMap<usize, &'a VdbLeafOf<T>>,
}

/// A node of 32³ children: [`Lower`] nodes, and tiles of 128 voxels a side.
struct Upper<'a, T> {
    fill: (T, bool),
    tiles: BTreeMap<usize, (T, bool)>,
    lowers: BTreeMap<usize, Lower<'a, T>>,
}

enum RootEntry<'a, T> {
    Tile(T, bool),
    Node(Upper<'a, T>),
}

/// A grid's tiles and leaves as OpenVDB's tree of them. Where two overlap
/// the finer one wins, the rest of the coarser tile kept around it; a leaf
/// is the finest.
fn build_tree<T: VdbValue>(grid: &VdbGridOf<T>) -> Result<BTreeMap<[i32; 3], RootEntry<'_, T>>> {
    let mut root: BTreeMap<[i32; 3], RootEntry<T>> = BTreeMap::new();
    let background = (grid.background, false);
    let aligned = |o: [i32; 3], log2: u32| o.iter().all(|c| c & ((1 << log2) - 1) == 0);
    // The slot of `p` among a node's `2^log2` children a side, each
    // `2^child` voxels, in a node at a multiple of `2^(log2 + child)`.
    let slot = |p: [i32; 3], log2: u32, child: u32| {
        let m = (1usize << log2) - 1;
        let c = |v: i32| (v >> child) as usize & m;
        (c(p[0]) << (2 * log2)) | (c(p[1]) << log2) | c(p[2])
    };
    fn upper<'r, 'a, T: VdbValue>(
        root: &'r mut BTreeMap<[i32; 3], RootEntry<'a, T>>,
        p: [i32; 3],
        background: (T, bool),
    ) -> &'r mut Upper<'a, T> {
        let entry = root
            .entry(p.map(|c| c & !4095))
            .or_insert(RootEntry::Tile(background.0, background.1));
        if let RootEntry::Tile(v, a) = *entry {
            *entry = RootEntry::Node(Upper {
                fill: (v, a),
                tiles: BTreeMap::new(),
                lowers: BTreeMap::new(),
            });
        }
        match entry {
            RootEntry::Node(n) => n,
            RootEntry::Tile(..) => unreachable!(),
        }
    }
    fn lower<'r, 'a, T: VdbValue>(up: &'r mut Upper<'a, T>, at: usize) -> &'r mut Lower<'a, T> {
        let fill = up.tiles.remove(&at).unwrap_or(up.fill);
        up.lowers.entry(at).or_insert_with(|| Lower {
            fill,
            tiles: BTreeMap::new(),
            leaves: BTreeMap::new(),
        })
    }

    // Coarsest first, so a finer one lands inside what is already there.
    let mut tiles: Vec<&VdbTileOf<T>> = grid.tiles.iter().collect();
    tiles.sort_by_key(|t| std::cmp::Reverse(t.log2));
    for t in tiles {
        if !matches!(t.log2, 3 | 7 | 12) || !aligned(t.origin, t.log2) {
            return Err(VdbError::Unsupported(format!(
                "a tile of 2^{} voxels a side at {:?}",
                t.log2, t.origin
            )));
        }
        let value = (t.value, t.active);
        match t.log2 {
            12 => {
                root.insert(t.origin, RootEntry::Tile(t.value, t.active));
            }
            7 => {
                let up = upper(&mut root, t.origin, background);
                let at = slot(t.origin, 5, 7);
                up.lowers.remove(&at);
                up.tiles.insert(at, value);
            }
            _ => {
                let low = lower(upper(&mut root, t.origin, background), slot(t.origin, 5, 7));
                low.tiles.insert(slot(t.origin, 4, 3), value);
            }
        }
    }
    for leaf in &grid.leaves {
        if !aligned(leaf.origin, 3) {
            return Err(VdbError::Unsupported(format!(
                "a leaf at {:?}",
                leaf.origin
            )));
        }
        let low = lower(
            upper(&mut root, leaf.origin, background),
            slot(leaf.origin, 5, 7),
        );
        let at = slot(leaf.origin, 4, 3);
        low.tiles.remove(&at);
        low.leaves.insert(at, leaf);
    }
    Ok(root)
}

/// `io::writeCompressedValues` with active-mask compression: the active
/// values only, the inactive ones said by a byte, up to two values and a
/// selection mask — or everything, where there are more than two inactive
/// values. `child` marks the slots of an internal node that hold children
/// and so no value.
fn write_values<T: VdbValue>(
    out: &mut Out,
    values: &[T],
    mask: &[u64],
    child: Option<&[u64]>,
    background: T,
) {
    let on = |m: &[u64], i: usize| m[i >> 6] >> (i & 63) & 1 == 1;
    let inactive = |i: usize| !on(mask, i) && !child.is_some_and(|c| on(c, i));
    let mut seen: Vec<T> = Vec::with_capacity(3);
    for (i, v) in values.iter().enumerate() {
        if inactive(i) && !seen.contains(v) {
            seen.push(*v);
            if seen.len() > 2 {
                break;
            }
        }
    }
    let negative = background.negated();
    // The byte, the values stored after it, and the value the selection
    // mask marks.
    let (meta, stored, selected): (u8, &[T], Option<T>) = match seen[..] {
        [] => (0, &[], None),
        [a] if a == background => (0, &[], None),
        [a] if a == negative => (1, &[], None),
        [_] => (2, &seen[..1], None),
        [a, b] if (a == background && b == negative) || (a == negative && b == background) => {
            (3, &[], Some(background))
        }
        [a, _] if a == background => (4, &seen[1..2], Some(background)),
        [_, b] if b == background => (4, &seen[..1], Some(background)),
        [_, b] => (5, &seen[..2], Some(b)),
        _ => (6, &[], None),
    };
    out.u8(meta);
    stored.iter().for_each(|v| out.value(*v));
    if let Some(sel) = selected {
        let mut selection = vec![0u64; values.len() / 64];
        for (i, v) in values.iter().enumerate() {
            if inactive(i) && *v == sel {
                selection[i >> 6] |= 1 << (i & 63);
            }
        }
        out.mask(&selection);
    }
    for (i, v) in values.iter().enumerate() {
        if meta == 6 || on(mask, i) {
            out.value(*v);
        }
    }
}

/// An internal node's masks and values, from what each of its `n` slots
/// holds: a child (`None`) or a value and whether it is active.
fn write_node<T: VdbValue>(
    out: &mut Out,
    n: usize,
    background: T,
    slot: impl Fn(usize) -> Option<(T, bool)>,
) {
    let mut child_mask = vec![0u64; n / 64];
    let mut value_mask = vec![0u64; n / 64];
    let mut values = vec![T::ZERO; n];
    for (i, v) in values.iter_mut().enumerate() {
        match slot(i) {
            None => child_mask[i >> 6] |= 1 << (i & 63),
            Some((value, active)) => {
                *v = value;
                if active {
                    value_mask[i >> 6] |= 1 << (i & 63);
                }
            }
        }
    }
    out.mask(&child_mask);
    out.mask(&value_mask);
    write_values(out, &values, &value_mask, Some(&child_mask), background);
}

/// A linear map as the simplest of OpenVDB's that holds it.
fn write_transform(out: &mut Out, m: &Matrix4) {
    let e = m.elements.map(f64::from);
    let diagonal = [1, 2, 3, 4, 6, 7, 8, 9, 11].iter().all(|&i| e[i] == 0.0) && e[15] == 1.0;
    let scale = [e[0], e[5], e[10]];
    let translation = [e[12], e[13], e[14]];
    if !diagonal || scale.contains(&0.0) {
        out.string("AffineMap");
        e.iter().for_each(|&v| out.f64(v));
        return;
    }
    let uniform = scale[0] == scale[1] && scale[1] == scale[2];
    let moved = translation != [0.0; 3];
    out.string(match (uniform, moved) {
        (true, true) => "UniformScaleTranslateMap",
        (true, false) => "UniformScaleMap",
        (false, true) => "ScaleTranslateMap",
        (false, false) => "ScaleMap",
    });
    if moved {
        out.vec3d(translation);
    }
    let inverse = scale.map(|s| 1.0 / s);
    out.vec3d(scale);
    out.vec3d(scale.map(f64::abs));
    out.vec3d(inverse);
    out.vec3d(inverse.map(|i| i * i));
    out.vec3d(inverse.map(|i| i / 2.0));
}

fn write_grid<T: VdbValue>(out: &mut Out, grid: &VdbGridOf<T>) -> Result<i64> {
    let root = build_tree(grid)?;
    out.u32(COMPRESS_ACTIVE_MASK);

    let named = |k: &str| k == "class" || k == "name" || k.starts_with("file_");
    let extra: Vec<&(String, String)> = grid.metadata.iter().filter(|(k, _)| !named(k)).collect();
    out.u32(extra.len() as u32 + 1 + u32::from(!grid.class.is_empty()));
    if !grid.class.is_empty() {
        out.meta_string("class", &grid.class);
    }
    out.meta_string("name", &grid.name);
    for (k, v) in extra {
        out.meta_string(k, v);
    }
    write_transform(out, &grid.index_to_world);

    // Topology: the tree without its leaves' values.
    out.i32(1);
    out.value(grid.background);
    let tiles = root.values().filter(|e| matches!(e, RootEntry::Tile(..)));
    out.u32(tiles.count() as u32);
    out.u32(
        root.values()
            .filter(|e| matches!(e, RootEntry::Node(_)))
            .count() as u32,
    );
    for (origin, entry) in &root {
        if let RootEntry::Tile(v, active) = entry {
            out.coord(*origin);
            out.value(*v);
            out.u8(u8::from(*active));
        }
    }
    let mut leaves: Vec<&VdbLeafOf<T>> = Vec::new();
    for (origin, entry) in &root {
        let RootEntry::Node(up) = entry else { continue };
        out.coord(*origin);
        write_node(out, 1 << 15, grid.background, |i| {
            (!up.lowers.contains_key(&i)).then(|| *up.tiles.get(&i).unwrap_or(&up.fill))
        });
        for low in up.lowers.values() {
            write_node(out, 1 << 12, grid.background, |i| {
                (!low.leaves.contains_key(&i)).then(|| *low.tiles.get(&i).unwrap_or(&low.fill))
            });
            for leaf in low.leaves.values() {
                out.mask(&leaf.active);
                leaves.push(leaf);
            }
        }
    }

    // Buffers: each leaf's mask again, then its values.
    let blocks = out.0.len() as i64;
    for leaf in leaves {
        out.mask(&leaf.active);
        write_values(out, &leaf.values[..], &leaf.active, None, grid.background);
    }
    Ok(blocks)
}

fn write(file: &VdbFile) -> Result<Vec<u8>> {
    let mut out = Out::default();
    out.0.extend_from_slice(&MAGIC.to_le_bytes());
    out.u32(VERSION_WRITTEN);
    // The library that wrote it: nothing reads these but to report them.
    out.u32(11);
    out.u32(0);
    out.u8(1); // grid offsets follow each name
    let uuid_at = out.0.len();
    out.0.extend_from_slice(&[b'0'; 36]);
    out.u32(0); // no file metadata
    out.u32((file.grids.len() + file.vector_grids.len()) as u32);

    // Several grids of one name are told apart by a suffix, as OpenVDB does.
    let names: Vec<&str> = file
        .grids
        .iter()
        .map(|g| g.name.as_str())
        .chain(file.vector_grids.iter().map(|g| g.name.as_str()))
        .collect();
    let unique = |i: usize| {
        let name = names[i];
        if names.iter().filter(|n| **n == name).count() == 1 {
            return name.to_string();
        }
        let nth = names[..i].iter().filter(|n| **n == name).count();
        format!("{name}\x1e{nth}")
    };
    fn one<T: VdbValue>(out: &mut Out, name: String, grid: &VdbGridOf<T>) -> Result<()> {
        out.string(&name);
        out.string(T::TREE);
        out.string(""); // not an instance of another grid
        let offsets = out.0.len();
        out.0.extend_from_slice(&[0; 24]);
        let start = out.0.len() as i64;
        let blocks = write_grid(out, grid)?;
        let end = out.0.len() as i64;
        for (k, v) in [start, blocks, end].into_iter().enumerate() {
            out.0[offsets + k * 8..offsets + k * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        Ok(())
    }
    for (i, g) in file.grids.iter().enumerate() {
        one(&mut out, unique(i), g)?;
    }
    for (i, g) in file.vector_grids.iter().enumerate() {
        one(&mut out, unique(file.grids.len() + i), g)?;
    }

    // An identifier of the contents: the same grids give the same file.
    let mut h = [0xcbf2_9ce4_8422_2325u64, 0x8422_2325_cbf2_9ce4];
    for (i, b) in out.0.iter().enumerate() {
        let k = i & 1;
        h[k] = (h[k] ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let hex = format!("{:016x}{:016x}", h[0], h[1]);
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    );
    out.0[uuid_at..uuid_at + 36].copy_from_slice(uuid.as_bytes());
    Ok(out.0)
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
