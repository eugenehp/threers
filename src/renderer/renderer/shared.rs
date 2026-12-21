//! Per-geometry GPU data shared by every renderer on a device.
//!
//! Each renderer kept its own copy of everything it uploaded for a geometry,
//! so a scene drawn by several renderers at once (the scene's, a bloom's glow
//! and mask, a pipeline warm-up) uploaded each new mesh once per renderer. A
//! geometry's buffers and textures are the same on any renderer of the device,
//! so the first upload serves the rest: its vertex and index buffers, its extra
//! uv sets, its morph targets (an `InstancedMesh`'s per-instance rows are a
//! renderer's own) and its skinning attributes. So does the buffer pool, so
//! that what one renderer lets go another's next upload can write into.
//!
//! Kept by the geometry's address and its `geometry_version`. Versions come
//! from one counter for every geometry and change with every edit, so a
//! recycled address never meets an old upload. The entries are weak: an
//! upload goes once no renderer keeps it (each drops what it has not drawn for
//! a while). The store goes with the device's last renderer, and with it the
//! pool's hold on the device.
//!
//! A device is known by the `Arc<wgpu::Device>` its renderers were made with,
//! not by `wgpu::Device`'s own equality: that compares wgpu-core ids, which
//! each `wgpu::Instance` numbers from one, so two devices of two instances can
//! be equal, and one would have drawn with the other's buffers. Renderers made
//! from separate `Arc`s around one device each keep their own store.
//!
//! A geometry a compute pass may write (`gpu_writable`) is never shared.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use super::super::gpu_mesh::{lock, BufferPool, GpuMesh};
use super::{MorphTexture, UvSetTexture};
use crate::core::BufferGeometry;

/// A geometry as the store knows it: its address and a version.
type GeomKey = (usize, u32);

/// One kind of upload, by key.
struct Shelf<K, T> {
    by_key: HashMap<K, Weak<T>>,
    /// How many entries to let gather before the gone ones are swept out.
    sweep_at: usize,
}

impl<K, T> Default for Shelf<K, T> {
    fn default() -> Self {
        Self {
            by_key: HashMap::new(),
            sweep_at: 0,
        }
    }
}

impl<K: Eq + Hash, T> Shelf<K, T> {
    fn find(&self, key: &K) -> Option<Arc<T>> {
        self.by_key.get(key).and_then(Weak::upgrade)
    }

    /// Keep `item` unless another renderer kept the same meanwhile; what to
    /// draw with either way.
    fn publish(&mut self, key: K, item: Arc<T>) -> Arc<T> {
        if let Some(kept) = self.find(&key) {
            return kept;
        }
        self.by_key.insert(key, Arc::downgrade(&item));
        if self.by_key.len() >= self.sweep_at {
            self.sweep();
        }
        item
    }

    fn sweep(&mut self) {
        self.by_key.retain(|_, w| w.strong_count() > 0);
        self.sweep_at = (self.by_key.len() * 2).max(256);
    }

    fn live(&self) -> impl Iterator<Item = Arc<T>> + '_ {
        self.by_key.values().filter_map(Weak::upgrade)
    }
}

#[derive(Default)]
struct Shelves {
    /// Also by vertex layout: `compact_vertices` can change on its own.
    meshes: Shelf<(usize, u32, bool), GpuMesh>,
    uv_sets: Shelf<GeomKey, UvSetTexture>,
    morphs: Shelf<GeomKey, MorphTexture>,
    skin_attrs: Shelf<GeomKey, wgpu::Buffer>,
}

/// What the renderers on one device share of their geometry uploads.
pub(super) struct SharedGeometry {
    shelves: Mutex<Shelves>,
    /// Buffers let go of, for the next upload to write into.
    pub(super) pool: Mutex<BufferPool>,
}

fn key(geom: &Arc<BufferGeometry>) -> GeomKey {
    (Arc::as_ptr(geom) as usize, geom.geometry_version)
}

fn vertex_key(geom: &Arc<BufferGeometry>) -> GeomKey {
    (Arc::as_ptr(geom) as usize, geom.vertex_version)
}

impl SharedGeometry {
    fn new() -> Self {
        Self {
            shelves: Mutex::default(),
            pool: Mutex::new(BufferPool::new(BufferPool::DEFAULT_CAP)),
        }
    }

    /// The store `device`'s renderers share, made with the first of them.
    pub(super) fn for_device(device: &Arc<wgpu::Device>) -> Arc<Self> {
        devices(|d| {
            // Live while one of its renderers is, and each of them holds the
            // device: the address cannot have been reused for another.
            let key = Arc::as_ptr(device) as usize;
            if let Some(s) = d.get(&key).and_then(Weak::upgrade) {
                return s;
            }
            let s = Arc::new(Self::new());
            d.retain(|_, w| w.strong_count() > 0);
            d.insert(key, Arc::downgrade(&s));
            s
        })
    }

    /// A store of one renderer's own, which no other sees: sharing off.
    pub(super) fn private() -> Arc<Self> {
        Arc::new(Self::new())
    }

    fn shelves(&self) -> MutexGuard<'_, Shelves> {
        self.shelves.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn mesh_key(geom: &Arc<BufferGeometry>) -> Option<(usize, u32, bool)> {
        let (p, v) = key(geom);
        (!geom.gpu_writable).then_some((p, v, geom.compact_vertices))
    }

    /// `geom`'s buffers as another renderer uploaded them, if one has.
    pub(super) fn mesh(&self, geom: &Arc<BufferGeometry>) -> Option<Arc<GpuMesh>> {
        self.shelves().meshes.find(&Self::mesh_key(geom)?)
    }

    /// Offer `mesh`, just uploaded from `geom`, to the device's other
    /// renderers; what to draw with is returned. Another renderer may have
    /// uploaded the same meanwhile, and then the first kept wins and the
    /// other's buffers go to the pool.
    pub(super) fn publish_mesh(
        &self,
        geom: &Arc<BufferGeometry>,
        mesh: Arc<GpuMesh>,
    ) -> Arc<GpuMesh> {
        let Some(k) = Self::mesh_key(geom) else {
            return mesh;
        };
        let kept = self.shelves().meshes.publish(k, mesh.clone());
        if !Arc::ptr_eq(&kept, &mesh)
            && let Ok(lost) = Arc::try_unwrap(mesh)
        {
            lost.recycle(&self.pool);
        }
        kept
    }

    pub(super) fn uv_sets(&self, geom: &Arc<BufferGeometry>) -> Option<Arc<UvSetTexture>> {
        self.shelves().uv_sets.find(&key(geom))
    }

    pub(super) fn publish_uv_sets(
        &self,
        geom: &Arc<BufferGeometry>,
        t: Arc<UvSetTexture>,
    ) -> Arc<UvSetTexture> {
        self.shelves().uv_sets.publish(key(geom), t)
    }

    pub(super) fn morph(&self, geom: &Arc<BufferGeometry>) -> Option<Arc<MorphTexture>> {
        self.shelves().morphs.find(&key(geom))
    }

    pub(super) fn publish_morph(
        &self,
        geom: &Arc<BufferGeometry>,
        t: Arc<MorphTexture>,
    ) -> Arc<MorphTexture> {
        self.shelves().morphs.publish(key(geom), t)
    }

    /// By `vertex_version`: they are vertex data, which an index swap leaves.
    pub(super) fn skin_attrs(&self, geom: &Arc<BufferGeometry>) -> Option<Arc<wgpu::Buffer>> {
        self.shelves().skin_attrs.find(&vertex_key(geom))
    }

    pub(super) fn publish_skin_attrs(
        &self,
        geom: &Arc<BufferGeometry>,
        b: Arc<wgpu::Buffer>,
    ) -> Arc<wgpu::Buffer> {
        self.shelves().skin_attrs.publish(vertex_key(geom), b)
    }

    /// Bytes in the vertex and index buffers of every mesh the store holds,
    /// each once however many renderers draw it.
    pub(super) fn geometry_bytes(&self) -> u64 {
        let mut seen = std::collections::HashSet::new();
        self.shelves()
            .meshes
            .live()
            .flat_map(|m| {
                [Some(m.vertex_buffer.clone()), m.index_buffer.clone()]
                    .into_iter()
                    .flatten()
            })
            .filter(|b| seen.insert(Arc::as_ptr(b)))
            .map(|b| b.size())
            .sum()
    }

    /// `(bytes kept, uploads served)` by the pool.
    pub(super) fn pool_stats(&self) -> (u64, u64) {
        let pool = lock(&self.pool);
        (pool.bytes(), pool.reused)
    }
}

/// Every device's store, by the address of its `Arc`. Per thread on the web,
/// where each thread has a device of its own.
fn devices<R>(f: impl FnOnce(&mut HashMap<usize, Weak<SharedGeometry>>) -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        type Devices = Mutex<HashMap<usize, Weak<SharedGeometry>>>;
        static DEVICES: std::sync::OnceLock<Devices> = std::sync::OnceLock::new();
        let mut d = DEVICES
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        f(&mut d)
    }
    #[cfg(target_arch = "wasm32")]
    {
        thread_local! {
            static DEVICES: std::cell::RefCell<HashMap<usize, Weak<SharedGeometry>>> =
                Default::default();
        }
        DEVICES.with_borrow_mut(f)
    }
}
