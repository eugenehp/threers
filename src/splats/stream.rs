//! Streamed Gaussian splats: PlayCanvas's streamed SOG (`lod-meta.json`, as
//! `splat-transform` writes it), drawn at the detail each part of the scene
//! needs from the camera and loaded as it comes into view.
//!
//! A streamed SOG is a tree of boxes over the scene. Each leaf holds the
//! splats inside it at several levels of detail — level 0 the finest, each
//! further one coarser — as a run (`offset`, `count`) of one of the files,
//! and each file is a SOG laid out as files (`<level>_<n>/meta.json` and its
//! images). An optional environment (`environment`, level -1) is always
//! drawn.
//!
//! [`SplatStream`] picks a level for every leaf from how far apart its
//! splats lie on screen, asks for the files that needs ([`wanted`]), and
//! draws what has arrived ([`provide`]): a leaf whose level is not loaded
//! yet keeps the nearest one that is, so detail sharpens rather than holes
//! opening. The splats drawn live in a pool of fixed capacity on the GPU,
//! a leaf's run written into a free block of it when it changes level, so a
//! change uploads only what changed.
//!
//! [`wanted`]: SplatStream::wanted
//! [`provide`]: SplatStream::provide

use std::sync::Arc;

use super::render::{
    axis_of, check_capacity, material_for, quads, sh_stride, splat_rows, write_edits,
    write_max_std_dev, STRIDE,
};
use super::{GaussianSplats, SplatEdit, SplatError, SplatOptions, SPLATS_PER_INSTANCE};
use crate::cameras::Camera;
use crate::core::{InstancedMesh, Object3D, ObjectId};
use crate::materials::{Material, ShaderMaterial};
use crate::math::{Matrix4, Vector3};
use crate::scene::Scene;

/// One level of one leaf: a run of a file's splats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    file: usize,
    offset: usize,
    count: usize,
}

/// A leaf of the tree: its box and its run at each level.
#[derive(Debug, Clone)]
struct Leaf {
    min: [f32; 3],
    max: [f32; 3],
    runs: Vec<Option<Run>>,
}

/// A streamed SOG's `lod-meta.json`, read: what [`SplatStream`] streams.
#[derive(Debug, Clone)]
pub struct LodMeta {
    levels: usize,
    filenames: Vec<String>,
    environment: Option<String>,
    leaves: Vec<Leaf>,
    min: [f32; 3],
    max: [f32; 3],
}

impl LodMeta {
    /// Read a `lod-meta.json` (version 1). Fails on JSON that is not one, or
    /// a run that names a level or file the file does not have.
    pub fn from_json(bytes: &[u8]) -> Result<Self, SplatError> {
        let bad = |m: String| SplatError::new(format!("lod-meta.json: {m}"));
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
        if let Some(version) = v["version"].as_u64()
            && version != 1
        {
            return Err(bad(format!("version {version}, not 1")));
        }
        let levels = v["lodLevels"]
            .as_u64()
            .filter(|&l| l > 0 && l <= 64)
            .ok_or_else(|| bad("no lodLevels".into()))? as usize;
        let filenames: Vec<String> = v["filenames"]
            .as_array()
            .ok_or_else(|| bad("no filenames".into()))?
            .iter()
            .map(|f| f.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or_else(|| bad("a filename that is not a string".into()))?;
        let environment = v["environment"].as_str().map(str::to_string);
        let mut leaves = Vec::new();
        let mut stack = vec![&v["tree"]];
        while let Some(node) = stack.pop() {
            if !node.is_object() {
                return Err(bad("a tree node that is not an object".into()));
            }
            if let Some(children) = node["children"].as_array() {
                stack.extend(children.iter().rev());
                continue;
            }
            let corner = |k: &str| -> Result<[f32; 3], SplatError> {
                let a = node["bound"][k]
                    .as_array()
                    .filter(|a| a.len() == 3)
                    .ok_or_else(|| bad(format!("a leaf without bound.{k}")))?;
                Ok(std::array::from_fn(|i| a[i].as_f64().unwrap_or(0.0) as f32))
            };
            let mut runs = vec![None; levels];
            for (key, r) in node["lods"].as_object().into_iter().flatten() {
                let level: usize = key.parse().map_err(|_| bad(format!("level {key}")))?;
                let field = |k: &str| r[k].as_u64().map(|x| x as usize);
                let (Some(file), Some(offset), Some(count)) =
                    (field("file"), field("offset"), field("count"))
                else {
                    return Err(bad(format!(
                        "a run at level {level} without file, offset or count"
                    )));
                };
                if level >= levels || file >= filenames.len() {
                    return Err(bad(format!("a run at level {level} in file {file}")));
                }
                runs[level] = Some(Run {
                    file,
                    offset,
                    count,
                });
            }
            leaves.push(Leaf {
                min: corner("min")?,
                max: corner("max")?,
                runs,
            });
        }
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        for l in &leaves {
            for k in 0..3 {
                min[k] = min[k].min(l.min[k]);
                max[k] = max[k].max(l.max[k]);
            }
        }
        Ok(Self {
            levels,
            filenames,
            environment,
            leaves,
            min,
            max,
        })
    }

    /// How many levels of detail there are; 0 is the finest.
    pub fn levels(&self) -> usize {
        self.levels
    }

    /// How many leaves the tree has.
    pub fn leaves(&self) -> usize {
        self.leaves.len()
    }

    /// The files' paths, relative to the `lod-meta.json`, each a SOG's
    /// `meta.json`; the environment's, if there is one, last.
    pub fn files(&self) -> Vec<&str> {
        self.filenames
            .iter()
            .map(String::as_str)
            .chain(self.environment.as_deref())
            .collect()
    }

    /// Splats at `level` over the whole tree.
    pub fn count(&self, level: usize) -> usize {
        self.leaves
            .iter()
            .filter_map(|l| l.runs.get(level).copied().flatten())
            .map(|r| r.count)
            .sum()
    }

    /// The box round every leaf: `(min, max)`.
    pub fn bounds(&self) -> (Vector3, Vector3) {
        (
            Vector3::new(self.min[0], self.min[1], self.min[2]),
            Vector3::new(self.max[0], self.max[1], self.max[2]),
        )
    }
}

/// Bytes a pool slot of a [`SplatStream`] takes in its larger storage slot
/// (slot 0, [`STRIDE`] floats; the bands take no more): the capacity times
/// this must fit [`SplatOptions::max_storage_bytes`].
pub const STREAM_SLOT_BYTES: usize = STRIDE * 4;

/// How a [`SplatStream`] draws and loads.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamOptions {
    /// How the splats are drawn. `max_sh_degree` is the pool's: every
    /// file's bands are cut or padded to it.
    pub splat: SplatOptions,
    /// The most splats drawn at once, the size of the pool on the GPU
    /// ([`STRIDE`] floats, plus the bands, a splat). Detail is held down to
    /// fit; the coarsest level of the whole scene, and the environment, must
    /// fit it.
    pub capacity: usize,
    /// How far apart, in pixels, a leaf's splats may lie on screen before a
    /// finer level is drawn — the spacing taken as the cube root of the
    /// leaf's volume over its splats. Lower is sharper and more to load.
    pub pixel_spacing: f32,
    /// Decoded files kept in memory beyond those drawn or wanted, in splats,
    /// for coming back to a view without loading again.
    pub cache_splats: usize,
}

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            splat: SplatOptions::default(),
            capacity: 2_000_000,
            pixel_spacing: 2.0,
            cache_splats: 4_000_000,
        }
    }
}

/// Where a file stands.
#[derive(Debug)]
enum FileState {
    Absent,
    /// Handed out by [`SplatStream::wanted`]; waiting for
    /// [`provide`](SplatStream::provide).
    Loading,
    Loaded {
        splats: GaussianSplats,
        /// The update it was last drawn or wanted in.
        used: u64,
    },
    /// It failed to load or decode; not asked for again.
    Failed,
}

/// A block of the pool: `start..start + len`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    start: usize,
    len: usize,
}

/// First fit over the free runs of the pool, kept sorted and merged.
#[derive(Debug, Clone)]
struct FreeList {
    free: Vec<Block>,
}

impl FreeList {
    fn new(capacity: usize) -> Self {
        Self {
            free: vec![Block {
                start: 0,
                len: capacity,
            }],
        }
    }

    fn alloc(&mut self, len: usize) -> Option<Block> {
        if len == 0 {
            return Some(Block { start: 0, len: 0 });
        }
        let k = self.free.iter().position(|b| b.len >= len)?;
        let b = self.free[k];
        if b.len == len {
            self.free.remove(k);
        } else {
            self.free[k] = Block {
                start: b.start + len,
                len: b.len - len,
            };
        }
        Some(Block {
            start: b.start,
            len,
        })
    }

    fn release(&mut self, b: Block) {
        if b.len == 0 {
            return;
        }
        let k = self.free.partition_point(|f| f.start < b.start);
        self.free.insert(k, b);
        // merge with the next, then the previous
        if k + 1 < self.free.len()
            && self.free[k].start + self.free[k].len == self.free[k + 1].start
        {
            self.free[k].len += self.free[k + 1].len;
            self.free.remove(k + 1);
        }
        if k > 0 && self.free[k - 1].start + self.free[k - 1].len == self.free[k].start {
            self.free[k - 1].len += self.free[k].len;
            self.free.remove(k);
        }
    }
}

/// What is drawn for one leaf, or the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    /// The level; `usize::MAX` for the environment.
    level: usize,
    run: Run,
    block: Block,
}

/// A streamed SOG drawn as one splat object: see the module's notes.
///
/// Once a frame, [`update`](Self::update) for the camera, then hand over the
/// files [`wanted`](Self::wanted) lists as they load
/// ([`provide`](Self::provide)); [`load_wanted`](Self::load_wanted) does both
/// halves from a function that reads a file, for a stream on disk.
pub struct SplatStream {
    meta: LodMeta,
    options: StreamOptions,
    degree: u32,
    material: ShaderMaterial,
    files: Vec<FileState>,
    /// What each leaf draws, then the environment.
    shown: Vec<Option<Shown>>,
    /// The level each leaf would draw, from the last update.
    desired: Vec<usize>,
    /// Files to load, most wanted first, from the last update.
    want: Vec<usize>,
    pool: FreeList,
    /// Each pool slot's centre, in the object's space.
    centres: Vec<[f32; 3]>,
    sort: threers_splat_sort::DepthSort,
    /// The pool slot of each centre `sort` holds.
    slots: Vec<u32>,
    /// What the shown set changed since the order was last made.
    dirty: bool,
    last_axis: Option<[f32; 3]>,
    tick: u64,
    /// Projected and sorted on the GPU ([`SplatOptions::gpu_sort`]): the
    /// compute pass looks at every slot of the pool, so a freed block is
    /// cleared to nothing rather than left out of an order.
    gpu: bool,
}

impl SplatStream {
    /// A stream of `meta`'s splats, and the object that draws them, empty
    /// until files are provided. Fails if the coarsest level and the
    /// environment cannot fit [`StreamOptions::capacity`], or the pool the
    /// storage limit ([`SplatOptions::max_storage_bytes`]).
    pub fn new(meta: LodMeta, options: StreamOptions) -> Result<(Object3D, Self), SplatError> {
        let capacity = options.capacity;
        check_capacity(capacity, 1, &options.splat)?;
        let coarsest = meta.count(meta.levels - 1);
        if coarsest > capacity {
            return Err(SplatError::new(format!(
                "the coarsest level holds {coarsest} splats, past a capacity of {capacity}"
            )));
        }
        let degree = options.splat.max_sh_degree.min(3);
        let mut data = vec![0.0; (capacity + 1) * STRIDE];
        data[capacity * STRIDE..].copy_from_slice(&Matrix4::identity().elements);
        let sh = vec![0.0; capacity * sh_stride(degree)];
        let mut material = material_for(capacity, 1, degree, &options.splat, data, sh);
        let gpu = material.compute.is_some();
        if !gpu {
            // Nothing drawn yet: every slot of the order past the last splat.
            material.storage1 = vec![capacity as f32; capacity];
        }
        let instances = capacity.div_ceil(SPLATS_PER_INSTANCE as usize);
        let mut mesh = InstancedMesh::from_arc(
            Arc::new(quads(SPLATS_PER_INSTANCE as usize)),
            Arc::new(Material::Shader(material.clone())),
            instances,
        );
        mesh.instance_version = Some(0);
        let mut object = Object3D::instanced_mesh(mesh);
        object.name = "GaussianSplatStream".into();
        object.cast_shadow = options.splat.cast_shadows;
        object.receive_shadow = false;
        let files = meta.files().len();
        let leaves = meta.leaves.len();
        let coarsest_level = meta.levels - 1;
        let stream = Self {
            files: (0..files).map(|_| FileState::Absent).collect(),
            shown: vec![None; leaves + 1],
            desired: vec![coarsest_level; leaves],
            want: Vec::new(),
            pool: FreeList::new(capacity),
            centres: vec![[0.0; 3]; capacity],
            sort: threers_splat_sort::DepthSort::new(&[]),
            slots: Vec::new(),
            dirty: false,
            last_axis: None,
            tick: 0,
            gpu,
            degree,
            material,
            options,
            meta,
        };
        Ok((object, stream))
    }

    /// The tree being streamed.
    pub fn meta(&self) -> &LodMeta {
        &self.meta
    }

    /// The splats drawn now.
    pub fn drawn(&self) -> usize {
        self.shown.iter().flatten().map(|s| s.run.count).sum()
    }

    /// How many leaves draw each level now (index = level), and how many
    /// draw nothing yet, last.
    pub fn levels_drawn(&self) -> Vec<usize> {
        let mut out = vec![0; self.meta.levels + 1];
        for s in &self.shown[..self.meta.leaves.len()] {
            match s {
                Some(s) => out[s.level] += 1,
                None => out[self.meta.levels] += 1,
            }
        }
        out
    }

    /// Path of file `file`, relative to the `lod-meta.json`: a SOG's
    /// `meta.json`, whose images lie beside it.
    pub fn file_path(&self, file: usize) -> &str {
        self.meta.files()[file]
    }

    /// Hide or recolour regions, as [`SplatSorter::set_edits`](super::SplatSorter::set_edits)
    /// does.
    pub fn set_edits(&mut self, edits: &[SplatEdit]) {
        write_edits(&self.material, edits);
    }

    /// How far each splat reaches, as
    /// [`SplatSorter::set_max_std_dev`](super::SplatSorter::set_max_std_dev).
    pub fn set_max_std_dev(&mut self, max_std_dev: f32) {
        write_max_std_dev(&self.material, max_std_dev);
    }

    /// Choose each leaf's level for `camera` viewing the stream's object
    /// `id`, drawn `viewport_height` pixels tall; draw what is loaded of it;
    /// and sort what is drawn back to front. Returns whether what is drawn,
    /// or its order, changed. Call [`wanted`](Self::wanted) after it.
    pub fn update<C: Camera + ?Sized>(
        &mut self,
        scene: &mut Scene,
        id: ObjectId,
        camera: &C,
        viewport_height: f32,
    ) -> bool {
        scene.update_world();
        let Some(object) = scene.get(id) else {
            return false;
        };
        let model_view = camera.view_matrix().multiply(&object.matrix_world);
        let projection = camera.projection_matrix();
        self.update_for(&model_view, &projection, viewport_height)
    }

    /// [`update`](Self::update) from the object-to-view and projection
    /// matrices.
    pub fn update_for(
        &mut self,
        model_view: &Matrix4,
        projection: &Matrix4,
        viewport_height: f32,
    ) -> bool {
        self.tick += 1;
        self.choose(model_view, projection, viewport_height);
        let changed = self.show();
        self.evict();
        changed | self.sort(model_view)
    }

    /// The files to load, most wanted first: the environment and the
    /// coarsest level before anything finer, then near leaves before far
    /// ones. Each is handed out once, and is then waiting for
    /// [`provide`](Self::provide) or [`failed`](Self::failed).
    pub fn wanted(&mut self) -> Vec<usize> {
        let out: Vec<usize> = self
            .want
            .iter()
            .copied()
            .filter(|&f| matches!(self.files[f], FileState::Absent))
            .collect();
        for &f in &out {
            self.files[f] = FileState::Loading;
        }
        out
    }

    /// The files [`wanted`](Self::wanted) handed out and not yet provided.
    pub fn loading(&self) -> usize {
        self.files
            .iter()
            .filter(|f| matches!(f, FileState::Loading))
            .count()
    }

    /// File `file`'s contents: its `meta.json` and the images it names
    /// ([`sog_file_names`](super::sog_file_names)), by name. Drawn from the
    /// next [`update`](Self::update). A file that does not decode is marked
    /// failed and not asked for again.
    pub fn provide(
        &mut self,
        file: usize,
        members: &[(String, Vec<u8>)],
    ) -> Result<(), SplatError> {
        let decoded = GaussianSplats::from_sog_files(members);
        match decoded {
            Ok(splats) => {
                // Every run into it must lie inside it.
                let short = self
                    .meta
                    .leaves
                    .iter()
                    .flat_map(|l| l.runs.iter().flatten())
                    .chain(self.environment_run().as_ref())
                    .any(|r| r.file == file && r.offset + r.count > splats.len());
                if short {
                    self.files[file] = FileState::Failed;
                    return Err(SplatError::new(format!(
                        "{}: fewer splats than its runs",
                        self.file_path(file)
                    )));
                }
                self.files[file] = FileState::Loaded {
                    splats,
                    used: self.tick,
                };
                Ok(())
            }
            Err(e) => {
                self.files[file] = FileState::Failed;
                Err(SplatError::new(format!("{}: {e}", self.file_path(file))))
            }
        }
    }

    /// File `file` could not be loaded: ask for it again (`retry`) or never.
    pub fn failed(&mut self, file: usize, retry: bool) {
        self.files[file] = if retry {
            FileState::Absent
        } else {
            FileState::Failed
        };
    }

    /// Load every wanted file through `read`, which returns the bytes of a
    /// path relative to the `lod-meta.json` — a file on disk, say — and
    /// provide it. Returns how many loaded; the first error, after trying
    /// them all.
    pub fn load_wanted(
        &mut self,
        mut read: impl FnMut(&str) -> std::io::Result<Vec<u8>>,
    ) -> Result<usize, SplatError> {
        let mut first_error = None;
        let mut loaded = 0;
        for file in self.wanted() {
            let path = self.file_path(file).to_string();
            let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
            let join = |name: &str| {
                if dir.is_empty() {
                    name.to_string()
                } else {
                    format!("{dir}/{name}")
                }
            };
            let result = (|| -> Result<(), SplatError> {
                let io = |e: std::io::Error, p: &str| SplatError::new(format!("{p}: {e}"));
                let meta_json = read(&path).map_err(|e| io(e, &path))?;
                let mut members = Vec::new();
                for name in super::sog_file_names(&meta_json)? {
                    let p = join(&name);
                    members.push((name, read(&p).map_err(|e| io(e, &p))?));
                }
                members.push(("meta.json".to_string(), meta_json));
                self.provide(file, &members)
            })();
            match result {
                Ok(()) => loaded += 1,
                Err(e) => {
                    if matches!(self.files[file], FileState::Loading) {
                        self.files[file] = FileState::Failed;
                    }
                    first_error.get_or_insert(e);
                }
            }
        }
        first_error.map_or(Ok(loaded), Err)
    }

    /// The environment as a run: all of its file.
    fn environment_run(&self) -> Option<Run> {
        self.meta.environment.as_ref()?;
        let file = self.meta.filenames.len();
        let count = match &self.files[file] {
            FileState::Loaded { splats, .. } => splats.len(),
            _ => 0,
        };
        Some(Run {
            file,
            offset: 0,
            count,
        })
    }

    /// Each leaf's level for this view, held to the capacity, and the files
    /// to load for it.
    fn choose(&mut self, model_view: &Matrix4, projection: &Matrix4, viewport_height: f32) {
        let levels = self.meta.levels;
        let coarsest = levels - 1;
        let inv = model_view.invert().elements;
        let eye = [inv[12], inv[13], inv[14]];
        let p = projection.elements;
        let perspective = p[15] < 0.5;
        // Pixels per unit at distance 1 (perspective) or anywhere (orthographic).
        let focal = p[5].abs() * 0.5 * viewport_height.max(1.0);
        let view_proj = projection.multiply(model_view);
        let env = self.environment_run().map_or(0, |r| r.count);
        let budget = self.options.capacity.saturating_sub(env);
        // Each leaf's distance, whether it is in view, and its splats' spacing
        // in pixels per level at the base target.
        let mut info: Vec<(f32, bool, Vec<f32>)> = Vec::with_capacity(self.meta.leaves.len());
        for leaf in &self.meta.leaves {
            let d2: f32 = (0..3)
                .map(|k| {
                    let v = (leaf.min[k] - eye[k]).max(0.0) + (eye[k] - leaf.max[k]).max(0.0);
                    v * v
                })
                .sum();
            let dist = d2.sqrt();
            let size: [f32; 3] = std::array::from_fn(|k| (leaf.max[k] - leaf.min[k]).max(1e-6));
            let volume = size[0] * size[1] * size[2];
            let px_per_unit = if perspective {
                focal / dist.max(1e-4)
            } else {
                focal
            };
            let spacing = leaf
                .runs
                .iter()
                .map(|r| {
                    r.map_or(f32::INFINITY, |r| {
                        (volume / r.count.max(1) as f32).cbrt() * px_per_unit
                    })
                })
                .collect();
            info.push((dist, in_view(&view_proj, leaf), spacing));
        }
        // The coarsest level a leaf may draw at `target`: in view, the
        // coarsest whose spacing is under it; out of view, the coarsest.
        let pick = |target: f32, (_, visible, spacing): &(f32, bool, Vec<f32>)| -> usize {
            if !*visible {
                return coarsest;
            }
            (0..levels)
                .rev()
                .find(|&k| spacing[k] <= target)
                .unwrap_or(0)
        };
        let total = |target: f32| -> usize {
            self.meta
                .leaves
                .iter()
                .zip(&info)
                .map(|(leaf, i)| leaf.runs[pick(target, i)].map_or(0, |r| r.count))
                .sum()
        };
        let mut target = self.options.pixel_spacing.max(0.01);
        let mut tries = 0;
        while total(target) > budget && tries < 64 {
            target *= 1.25;
            tries += 1;
        }
        self.desired = info.iter().map(|i| pick(target, i)).collect();
        if total(target) > budget {
            self.desired.fill(coarsest);
        }
        // Files: the environment, the coarsest level everywhere, then the
        // desired levels near to far.
        let mut want: Vec<usize> = Vec::new();
        let mut push = |f: usize| {
            if !want.contains(&f) {
                want.push(f);
            }
        };
        if self.meta.environment.is_some() {
            push(self.meta.filenames.len());
        }
        for leaf in &self.meta.leaves {
            if let Some(r) = leaf.runs[coarsest] {
                push(r.file);
            }
        }
        let mut near: Vec<usize> = (0..self.meta.leaves.len()).collect();
        near.sort_by(|&a, &b| info[a].0.total_cmp(&info[b].0));
        for &i in &near {
            if let Some(r) = self.meta.leaves[i].runs[self.desired[i]] {
                push(r.file);
            }
        }
        // Mark what is drawn or wanted as used, for the cache.
        for &f in &want {
            if let FileState::Loaded { used, .. } = &mut self.files[f] {
                *used = self.tick;
            }
        }
        self.want = want;
    }

    /// Draw, for each leaf, its desired level if loaded, else the nearest
    /// loaded level (coarser first), else what it draws now; and the
    /// environment once loaded. Returns whether anything changed.
    fn show(&mut self) -> bool {
        let levels = self.meta.levels;
        let loaded = |files: &[FileState], run: Option<Run>| {
            run.filter(|r| matches!(files[r.file], FileState::Loaded { .. }))
        };
        let mut next: Vec<Option<(usize, Run)>> = Vec::with_capacity(self.shown.len());
        for (i, leaf) in self.meta.leaves.iter().enumerate() {
            let d = self.desired[i];
            let order = std::iter::once(d).chain(d + 1..levels).chain((0..d).rev());
            let choice = order
                .filter_map(|k| loaded(&self.files, leaf.runs[k]).map(|r| (k, r)))
                .next();
            next.push(choice.or_else(|| self.shown[i].map(|s| (s.level, s.run))));
        }
        next.push(
            self.environment_run()
                .filter(|r| r.count > 0)
                .map(|r| (usize::MAX, r)),
        );
        // Changes: release first, then place, compacting the pool if it has
        // grown too ragged to place them.
        let changed: Vec<usize> = (0..next.len())
            .filter(|&i| next[i] != self.shown[i].map(|s| (s.level, s.run)))
            .collect();
        if changed.is_empty() {
            return false;
        }
        for &i in &changed {
            if let Some(s) = self.shown[i].take() {
                self.pool.release(s.block);
                self.clear(s.block);
            }
        }
        let mut failed = false;
        for &i in &changed {
            if let Some((level, run)) = next[i] {
                match self.pool.alloc(run.count) {
                    Some(block) => {
                        self.write(block, run);
                        self.shown[i] = Some(Shown { level, run, block });
                    }
                    None => failed = true,
                }
            }
        }
        if failed {
            self.compact(&next);
        }
        self.dirty = true;
        true
    }

    /// Lay out `next` from the start of the pool again, every block written
    /// anew: for when the free runs are too short to place a change.
    fn compact(&mut self, next: &[Option<(usize, Run)>]) {
        self.pool = FreeList::new(self.options.capacity);
        self.clear(Block {
            start: 0,
            len: self.options.capacity,
        });
        for (i, n) in next.iter().enumerate() {
            self.shown[i] = None;
            if let Some((level, run)) = *n
                && let Some(block) = self.pool.alloc(run.count)
            {
                self.write(block, run);
                self.shown[i] = Some(Shown { level, run, block });
            }
        }
    }

    /// Nothing at `block` (zero opacity), where the compute pass would
    /// otherwise draw what was there.
    fn clear(&mut self, block: Block) {
        if self.gpu && block.len > 0 {
            self.material.set_storage_range(
                0,
                block.start * STRIDE,
                &vec![0.0; block.len * STRIDE],
            );
        }
    }

    /// Run `run`'s splats into the pool at `block`.
    fn write(&mut self, block: Block, run: Run) {
        let FileState::Loaded { splats, used } = &mut self.files[run.file] else {
            return;
        };
        *used = self.tick;
        let range = run.offset..run.offset + run.count;
        let (data, sh) = splat_rows(splats, range.clone(), self.degree, 0, &self.options.splat);
        self.material
            .set_storage_range(0, block.start * STRIDE, &data);
        if !sh.is_empty() {
            self.material
                .set_storage_range(2, block.start * sh_stride(self.degree), &sh);
        }
        for (k, i) in range.enumerate() {
            self.centres[block.start + k] = splats.positions[i];
        }
    }

    /// Drop decoded files neither drawn nor wanted, least recently used first,
    /// down to the cache's size.
    fn evict(&mut self) {
        let mut in_use = vec![false; self.files.len()];
        for s in self.shown.iter().flatten() {
            in_use[s.run.file] = true;
        }
        for &f in &self.want {
            in_use[f] = true;
        }
        let mut idle: Vec<(u64, usize, usize)> = self
            .files
            .iter()
            .enumerate()
            .filter_map(|(f, st)| match st {
                FileState::Loaded { splats, used } if !in_use[f] => Some((*used, f, splats.len())),
                _ => None,
            })
            .collect();
        let mut kept: usize = idle.iter().map(|i| i.2).sum();
        idle.sort();
        for (_, f, n) in idle {
            if kept <= self.options.cache_splats {
                break;
            }
            self.files[f] = FileState::Absent;
            kept -= n;
        }
    }

    /// Order what is drawn back to front for `model_view`, when it or the
    /// view axis changed.
    fn sort(&mut self, model_view: &Matrix4) -> bool {
        if self.gpu {
            // Sorted on the GPU, from the pool as it stands.
            return std::mem::take(&mut self.dirty);
        }
        let Some(axis) = axis_of(model_view) else {
            return false;
        };
        if !self.dirty && self.last_axis == Some(axis) {
            return false;
        }
        if self.dirty {
            self.slots.clear();
            let mut centres = Vec::new();
            for s in self.shown.iter().flatten() {
                for slot in s.block.start..s.block.start + s.block.len {
                    self.slots.push(slot as u32);
                    centres.push(self.centres[slot]);
                }
            }
            self.sort = threers_splat_sort::DepthSort::new(&centres);
            self.dirty = false;
        }
        self.last_axis = Some(axis);
        self.sort.sort(axis);
        let capacity = self.options.capacity;
        let mut order = Vec::with_capacity(capacity);
        order.extend(
            self.sort
                .order()
                .iter()
                .map(|&i| self.slots[i as usize] as f32),
        );
        // The rest past the last splat, which the vertex stage skips.
        order.resize(capacity, capacity as f32);
        self.material.set_storage(1, order);
        true
    }
}

/// Whether any of `leaf`'s box may be in view: not all eight corners past
/// one side of the clip volume.
fn in_view(view_proj: &Matrix4, leaf: &Leaf) -> bool {
    let e = view_proj.elements;
    let mut outside = [true; 5];
    for c in 0..8 {
        let p = [
            if c & 1 == 0 { leaf.min[0] } else { leaf.max[0] },
            if c & 2 == 0 { leaf.min[1] } else { leaf.max[1] },
            if c & 4 == 0 { leaf.min[2] } else { leaf.max[2] },
        ];
        let clip: [f32; 4] =
            std::array::from_fn(|r| e[r] * p[0] + e[4 + r] * p[1] + e[8 + r] * p[2] + e[12 + r]);
        let w = clip[3];
        let tests = [
            clip[0] < -w,
            clip[0] > w,
            clip[1] < -w,
            clip[1] > w,
            w <= 0.0,
        ];
        for (o, t) in outside.iter_mut().zip(tests) {
            *o &= t;
        }
    }
    !outside.iter().any(|&o| o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_free_list_reuses_and_merges() {
        let mut f = FreeList::new(100);
        let a = f.alloc(30).unwrap();
        let b = f.alloc(30).unwrap();
        let c = f.alloc(30).unwrap();
        assert_eq!((a.start, b.start, c.start), (0, 30, 60));
        assert!(f.alloc(20).is_none());
        f.release(b);
        assert_eq!(f.alloc(25).unwrap().start, 30);
        f.release(a);
        f.release(c);
        // 0..30 free, 30..55 taken, 55..100 free (c merged with the tail)
        assert_eq!(
            f.free,
            vec![Block { start: 0, len: 30 }, Block { start: 55, len: 45 }]
        );
        f.release(Block { start: 30, len: 25 });
        assert_eq!(f.free, vec![Block { start: 0, len: 100 }]);
    }
}
