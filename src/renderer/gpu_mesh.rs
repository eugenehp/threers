use crate::core::BufferGeometry;
use std::sync::{Arc, Mutex, OnceLock};

/// Vertex and index buffers given back by geometry that was replaced, kept for
/// the next upload of about the same size: it writes into one instead of
/// allocating. A mesh rebuilt every frame (moving water, traffic) or a tile
/// streamed in for one streamed out then makes no new buffers.
///
/// Capped in bytes; past the cap the oldest go. A buffer is taken when it is at
/// least the size needed and at most a quarter larger (plus a little), so
/// reuse never wastes much.
///
/// One per device, shared by its renderers like the meshes themselves
/// (`SharedGeometry`): whichever renderer lets a mesh go last gives its
/// buffers back where the next upload, by any of them, looks.
#[derive(Default)]
pub struct BufferPool {
    free: Vec<(wgpu::Buffer, wgpu::BufferUsages)>,
    bytes: u64,
    cap: u64,
    /// Uploads served from the pool, for tests and stats.
    pub reused: u64,
}

impl BufferPool {
    /// Default cap: 64 MiB.
    pub const DEFAULT_CAP: u64 = 64 << 20;

    pub fn new(cap: u64) -> Self {
        Self {
            cap,
            ..Default::default()
        }
    }

    pub fn set_cap(&mut self, cap: u64) {
        self.cap = cap;
        self.trim();
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn clear(&mut self) {
        self.free.clear();
        self.bytes = 0;
    }

    /// Keep `buffer` for reuse (or drop it, with no room).
    pub fn put(&mut self, buffer: wgpu::Buffer, usage: wgpu::BufferUsages) {
        // Not a compute-writable one: a compute pass may still hold it.
        if !usage.contains(wgpu::BufferUsages::COPY_DST)
            || usage.contains(wgpu::BufferUsages::STORAGE)
            || buffer.size() > self.cap
        {
            return;
        }
        self.bytes += buffer.size();
        self.free.push((buffer, usage));
        self.trim();
    }

    fn trim(&mut self) {
        while self.bytes > self.cap && !self.free.is_empty() {
            let (b, _) = self.free.remove(0);
            self.bytes -= b.size();
        }
    }

    /// A buffer of `usage` for `size` bytes, or none that fits.
    fn take(&mut self, size: u64, usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
        let most = size + size / 4 + 4096;
        let i = self
            .free
            .iter()
            .enumerate()
            .filter(|(_, (b, u))| *u == usage && b.size() >= size && b.size() <= most)
            .min_by_key(|(_, (b, _))| b.size())
            .map(|(i, _)| i)?;
        let (b, _) = self.free.swap_remove(i);
        self.bytes -= b.size();
        self.reused += 1;
        Some(b)
    }

    /// `contents` in a buffer of `usage`: a pooled one written over, or a new one.
    /// The pool is locked only to take the buffer.
    fn buffer(
        pool: &Mutex<Self>,
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        label: &str,
        contents: &[u8],
        usage: wgpu::BufferUsages,
    ) -> wgpu::Buffer {
        // `write_buffer` sizes are a multiple of four; vertex floats and u32
        // indices always are.
        if let Some(queue) = queue
            && contents.len().is_multiple_of(4)
            && let Some(b) = lock(pool).take(contents.len() as u64, usage)
        {
            queue.write_buffer(&b, 0, contents);
            return b;
        }
        crate::gpu::create_buffer_init(
            &device,
            &wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            },
        )
    }
}

/// The pool, whoever panicked holding it: it holds nothing a panic leaves half
/// done.
pub(crate) fn lock(pool: &Mutex<BufferPool>) -> std::sync::MutexGuard<'_, BufferPool> {
    pool.lock().unwrap_or_else(|e| e.into_inner())
}

/// GPU-side buffers for a single geometry, cached by `Arc<BufferGeometry>` pointer identity.
///
/// Shared by every renderer on the device that draws the geometry
/// (`SharedGeometry`). `Clone` for an index swap on a shared mesh, which a
/// renderer makes on a copy: the copy keeps the vertex buffer, and a buffer
/// goes back to a pool only from the last mesh holding it (the `Arc`s).
#[derive(Clone)]
pub struct GpuMesh {
    pub vertex_buffer: Arc<wgpu::Buffer>,
    /// In the compact layout ([`COMPACT_STRIDE`](Self::COMPACT_STRIDE)),
    /// drawn with the compact variant of each pipeline.
    pub compact: bool,
    /// What the vertex buffer was made for, to pool it with its kind.
    vertex_usage: wgpu::BufferUsages,
    pub index_buffer: Option<Arc<wgpu::Buffer>>,
    pub vertex_count: u32,
    pub index_count: u32,
    /// Line-list index buffer for `wireframe: true` materials, and its index
    /// count. Matches three.js WebGLGeometries: each triangle emits
    /// (a,b,b,c,c,a) without deduping — unless the geometry carries polygons;
    /// see [`BufferGeometry::wireframe_indices`]. Built on first wireframe use
    /// by [`ensure_wire_indices`](Self::ensure_wire_indices), not by `upload`;
    /// once, for every renderer sharing the mesh (`None` inside: no lines).
    wire_indices: OnceLock<Option<(wgpu::Buffer, u32)>>,
    /// Line segments' ends, each segment's two as their own vertices in
    /// order (an index followed), and one spare vertex after, for lines drawn
    /// wider than a pixel (`LineBasicMaterial::line_width`): `vs_wide_lines`
    /// reads a segment as two consecutive vertices of an instance, its end
    /// through a binding a vertex further on — which a fetch of a whole
    /// stride would take past the last vertex without the spare. With the
    /// vertices, the spare left out. Built on first use by
    /// [`ensure_segments`](Self::ensure_segments), once, as `wire_indices`.
    segments: OnceLock<Option<(wgpu::Buffer, u32)>>,
    #[allow(dead_code)]
    pub has_vertex_colors: bool,
}

impl GpuMesh {
    /// Vertex layout (64 bytes):
    /// position(3) + normal(3) + uv(2) + color(4) + tangent(4).
    ///
    /// `tangent.xyz` is the surface tangent and `tangent.w` the bitangent
    /// handedness (glTF's convention). An all-zero tangent means "not
    /// supplied", and the fragment shader falls back to a derivative-derived
    /// frame — so geometries without tangents behave exactly as before.
    pub const VERTEX_STRIDE: u64 = 16 * 4;

    /// The compact layout ([`BufferGeometry::compact_vertices`]), 36 bytes:
    /// position `f32×3` (0), normal `snorm16×4` (12), uv `f32×2` (20), colour
    /// `unorm8×4` (28), tangent `snorm8×4` (32). Same shader locations as the
    /// full layout; the GPU unpacks each to the `f32` vector the shader reads.
    pub const COMPACT_STRIDE: u64 = 36;

    /// The compact layout's attributes for the full layout's `attrs` (the same
    /// shader locations, those present only).
    pub fn compact_attributes(
        attrs: &[wgpu::VertexAttribute],
    ) -> Option<Vec<wgpu::VertexAttribute>> {
        use wgpu::VertexFormat as F;
        attrs
            .iter()
            .map(|a| {
                let (offset, format) = match a.shader_location {
                    0 => (0, F::Float32x3),
                    1 => (12, F::Snorm16x4),
                    2 => (20, F::Float32x2),
                    3 => (28, F::Unorm8x4),
                    8 => (32, F::Snorm8x4),
                    _ => return None,
                };
                Some(wgpu::VertexAttribute {
                    offset,
                    format,
                    shader_location: a.shader_location,
                })
            })
            .collect()
    }

    /// `geom` in the compact layout, as bytes.
    pub(crate) fn build_compact(geom: &BufferGeometry) -> Vec<u8> {
        let full = Self::build_interleaved(geom);
        let n = full.len() / 16;
        let mut out = Vec::with_capacity(n * Self::COMPACT_STRIDE as usize);
        let snorm16 = |v: f32| ((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes();
        let snorm8 = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8;
        let unorm8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        for v in full.as_chunks::<16>().0 {
            for f in &v[0..3] {
                out.extend_from_slice(&f.to_le_bytes());
            }
            for f in [v[3], v[4], v[5], 0.0] {
                out.extend_from_slice(&snorm16(f));
            }
            for f in &v[6..8] {
                out.extend_from_slice(&f.to_le_bytes());
            }
            out.extend(v[8..12].iter().map(|&f| unorm8(f)));
            out.extend(v[12..16].iter().map(|&f| snorm8(f)));
        }
        out
    }

    pub(crate) fn build_interleaved(geom: &BufferGeometry) -> Vec<f32> {
        let positions = geom
            .get_attribute("position")
            .expect("geometry needs position attribute");
        let normals = geom.get_attribute("normal");
        let uvs = geom.get_attribute("uv");
        let line_distances = geom.get_attribute("lineDistance");
        let colors = geom.get_attribute("color");
        let tangents = geom.get_attribute("tangent");

        let vert_count = positions.count();
        let mut interleaved = Vec::with_capacity(vert_count * 16);
        for i in 0..vert_count {
            interleaved.extend_from_slice(&positions.array[i * 3..i * 3 + 3]);
            if let Some(n) = normals {
                interleaved.extend_from_slice(&n.array[i * 3..i * 3 + 3]);
            } else {
                interleaved.extend_from_slice(&[0.0, 0.0, 1.0]);
            }
            if let Some(u) = uvs {
                interleaved.extend_from_slice(&u.array[i * 2..i * 2 + 2]);
            } else if let Some(ld) = line_distances {
                interleaved.extend_from_slice(&[ld.array[i], 0.0]);
            } else {
                interleaved.extend_from_slice(&[0.0, 0.0]);
            }
            if let Some(c) = colors {
                let s = c.item_size;
                if s == 3 {
                    interleaved.extend_from_slice(&c.array[i * 3..i * 3 + 3]);
                    interleaved.push(1.0);
                } else if s == 4 {
                    interleaved.extend_from_slice(&c.array[i * 4..i * 4 + 4]);
                } else {
                    interleaved.extend_from_slice(&[1.0, 1.0, 1.0, 1.0]);
                }
            } else {
                interleaved.extend_from_slice(&[1.0, 1.0, 1.0, 1.0]);
            }
            // Tangent (glTF TANGENT / `compute_tangents`). Zero = absent.
            match tangents {
                Some(t) if t.item_size == 4 => {
                    interleaved.extend_from_slice(&t.array[i * 4..i * 4 + 4]);
                }
                Some(t) if t.item_size == 3 => {
                    interleaved.extend_from_slice(&t.array[i * 3..i * 3 + 3]);
                    interleaved.push(1.0);
                }
                _ => interleaved.extend_from_slice(&[0.0, 0.0, 0.0, 0.0]),
            }
        }
        interleaved
    }

    /// Give this mesh's vertex and index buffers to `pool`, each unless a
    /// copy of the mesh still draws with it.
    pub fn recycle(self, pool: &Mutex<BufferPool>) {
        let usage = self.vertex_usage;
        if let Ok(v) = Arc::try_unwrap(self.vertex_buffer) {
            lock(pool).put(v, usage);
        }
        if let Some(Ok(i)) = self.index_buffer.map(Arc::try_unwrap) {
            lock(pool).put(i, Self::INDEX_USAGE);
        }
    }

    const INDEX_USAGE: wgpu::BufferUsages =
        wgpu::BufferUsages::INDEX.union(wgpu::BufferUsages::COPY_DST);

    pub fn upload(device: &wgpu::Device, geom: &BufferGeometry) -> Self {
        Self::upload_pooled(device, None, &Mutex::default(), geom)
    }

    /// [`upload`](Self::upload), into buffers from `pool` where one fits
    /// (written through `queue`), else new ones.
    pub fn upload_pooled(
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        pool: &Mutex<BufferPool>,
        geom: &BufferGeometry,
    ) -> Self {
        let compact = geom.compact_vertices && !geom.gpu_writable;
        let interleaved: Vec<u8> = if compact {
            Self::build_compact(geom)
        } else {
            bytemuck::cast_slice(&Self::build_interleaved(geom)).to_vec()
        };
        let vert_count = geom
            .get_attribute("position")
            .map(|p| p.count())
            .unwrap_or(0);
        let colors = geom.get_attribute("color").is_some();

        // COPY_DST so the buffer can be written over when it is reused.
        let mut vertex_usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        if geom.gpu_writable {
            // Opt-in: lets a user compute pass rewrite this mesh in place. See
            // `BufferGeometry::gpu_writable`.
            vertex_usage |= wgpu::BufferUsages::STORAGE;
        }
        let vertex_buffer = BufferPool::buffer(
            pool,
            device,
            queue,
            "threers vertex buffer",
            &interleaved,
            vertex_usage,
        );

        let (index_buffer, index_count) = if let Some(idx) = &geom.index {
            let buf = BufferPool::buffer(
                pool,
                device,
                queue,
                "threers index buffer",
                bytemuck::cast_slice(idx),
                Self::INDEX_USAGE,
            );
            (Some(Arc::new(buf)), idx.len() as u32)
        } else {
            (None, 0)
        };

        Self {
            vertex_usage,
            vertex_buffer: Arc::new(vertex_buffer),
            compact,
            index_buffer,
            vertex_count: vert_count as u32,
            index_count,
            wire_indices: OnceLock::new(),
            segments: OnceLock::new(),
            has_vertex_colors: colors,
        }
    }

    /// This mesh with `geom`'s vertices and its own index buffer, for a
    /// geometry whose vertices changed and whose index did not
    /// (`BufferGeometry::index_version`): only the vertices are uploaded.
    /// `None` when the layout or the vertex count changed, which a whole
    /// upload is for. A new mesh rather than this one written over, as a
    /// renderer that has not drawn the change yet still draws this one.
    pub fn with_vertices(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pool: &Mutex<BufferPool>,
        geom: &BufferGeometry,
    ) -> Option<Self> {
        let compact = geom.compact_vertices && !geom.gpu_writable;
        let count = geom.get_attribute("position")?.count();
        if compact != self.compact
            || count != self.vertex_count as usize
            || geom.gpu_writable != self.vertex_usage.contains(wgpu::BufferUsages::STORAGE)
        {
            return None;
        }
        let bytes: Vec<u8> = if compact {
            Self::build_compact(geom)
        } else {
            bytemuck::cast_slice(&Self::build_interleaved(geom)).to_vec()
        };
        let vertex_buffer = BufferPool::buffer(
            pool,
            device,
            Some(queue),
            "threers vertex buffer",
            &bytes,
            self.vertex_usage,
        );
        Some(Self {
            vertex_buffer: Arc::new(vertex_buffer),
            has_vertex_colors: geom.get_attribute("color").is_some(),
            // Wide lines' segments carry the vertices; the wire indices are
            // the index's.
            segments: OnceLock::new(),
            ..self.clone()
        })
    }

    /// Replace the index alone, for a geometry whose vertices are still the
    /// ones uploaded.
    pub fn replace_index(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pool: &Mutex<BufferPool>,
        geom: &BufferGeometry,
    ) {
        // Pooled unless a copy of this mesh still draws with it.
        if let Some(Ok(old)) = self.index_buffer.take().map(Arc::try_unwrap) {
            lock(pool).put(old, Self::INDEX_USAGE);
        }
        self.index_count = 0;
        if let Some(index) = &geom.index {
            self.index_buffer = Some(Arc::new(BufferPool::buffer(
                pool,
                device,
                Some(queue),
                "threers index buffer",
                bytemuck::cast_slice(index),
                Self::INDEX_USAGE,
            )));
            self.index_count = index.len() as u32;
        }
        // Both were made from the old index.
        self.wire_indices = OnceLock::new();
        self.segments = OnceLock::new();
    }

    /// The wireframe line list and its index count, once
    /// [`ensure_wire_indices`](Self::ensure_wire_indices) has built one.
    pub fn wire_indices(&self) -> Option<(&wgpu::Buffer, u32)> {
        self.wire_indices.get()?.as_ref().map(|(b, n)| (b, *n))
    }

    /// The wide-line segment buffer and its vertices, once
    /// [`ensure_segments`](Self::ensure_segments) has built one.
    pub fn segments(&self) -> Option<(&wgpu::Buffer, u32)> {
        self.segments.get()?.as_ref().map(|(b, n)| (b, *n))
    }

    /// Build the wireframe index buffer from `geom` — the geometry this mesh
    /// was uploaded from — if it is not built yet.
    ///
    /// Lazy, as on the Metal backend, because most meshes are never drawn as
    /// wireframes, and with a polygon table the line list costs a hash lookup
    /// per triangle edge. A deforming mesh re-uploads on every position write,
    /// so building it in `upload` would pay that every frame for nothing.
    pub fn ensure_wire_indices(&self, device: &wgpu::Device, geom: &BufferGeometry) {
        self.wire_indices.get_or_init(|| {
            let flat = geom.wireframe_indices();
            (!flat.is_empty()).then(|| {
                let buffer = crate::gpu::create_buffer_init(
                    &device,
                    &wgpu::util::BufferInitDescriptor {
                        label: Some("threers wireframe index buffer"),
                        contents: bytemuck::cast_slice(&flat),
                        usage: wgpu::BufferUsages::INDEX,
                    },
                );
                (buffer, flat.len() as u32)
            })
        });
    }
}

impl GpuMesh {
    /// Build the [`segments`](Self::segments) from `geom` (the geometry this
    /// mesh was uploaded from) if they are not built yet.
    pub fn ensure_segments(&self, device: &wgpu::Device, geom: &BufferGeometry) {
        self.segments
            .get_or_init(|| Self::build_segments(device, geom));
    }

    fn build_segments(device: &wgpu::Device, geom: &BufferGeometry) -> Option<(wgpu::Buffer, u32)> {
        let all = Self::build_interleaved(geom);
        let k = Self::VERTEX_STRIDE as usize / 4;
        let mut out = match &geom.index {
            Some(idx) => {
                let mut out = Vec::with_capacity((idx.len() + 1) * k);
                for &i in idx {
                    let i = i as usize;
                    match all.get(i * k..(i + 1) * k) {
                        Some(v) => out.extend_from_slice(v),
                        None => out.extend(std::iter::repeat_n(0.0, k)),
                    }
                }
                out
            }
            None => all,
        };
        if out.is_empty() {
            return None;
        }
        let vertices = (out.len() / k) as u32;
        out.extend(std::iter::repeat_n(0.0, k));
        let buffer = crate::gpu::create_buffer_init(
            &device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("threers wide line segments"),
                contents: bytemuck::cast_slice(&out),
                usage: wgpu::BufferUsages::VERTEX,
            },
        );
        Some((buffer, vertices))
    }
}

pub fn geom_cache_key(g: &Arc<BufferGeometry>) -> *const BufferGeometry {
    Arc::as_ptr(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{BufferAttribute, BufferGeometry};

    fn interleaved_uv_x(geom: &BufferGeometry, vert: usize) -> f32 {
        let interleaved = GpuMesh::build_interleaved(geom);
        // Derived from the stride rather than hardcoded, so adding a vertex
        // attribute can't silently invalidate this index.
        let floats_per_vert = (GpuMesh::VERTEX_STRIDE / 4) as usize;
        interleaved[vert * floats_per_vert + 6]
    }

    #[test]
    fn interleaved_carries_tangent_when_present() {
        let floats_per_vert = (GpuMesh::VERTEX_STRIDE / 4) as usize;
        let mut g = BufferGeometry::new();
        g.set_attribute(
            "position",
            BufferAttribute::new(vec![0., 0., 0., 1., 0., 0.], 3),
        );
        // Without a tangent attribute the slot must be all zeros — that is the
        // sentinel the shader reads as "fall back to derivative tangents".
        let no_tan = GpuMesh::build_interleaved(&g);
        assert_eq!(&no_tan[12..16], &[0.0, 0.0, 0.0, 0.0]);

        g.set_attribute(
            "tangent",
            BufferAttribute::new(vec![1., 0., 0., 1., 0., 1., 0., -1.], 4),
        );
        let with_tan = GpuMesh::build_interleaved(&g);
        assert_eq!(&with_tan[12..16], &[1.0, 0.0, 0.0, 1.0]);
        // Second vertex, including the negative handedness in w.
        let o = floats_per_vert + 12;
        assert_eq!(&with_tan[o..o + 4], &[0.0, 1.0, 0.0, -1.0]);
    }

    #[test]
    fn interleaved_includes_uv_line_distance() {
        let mut g = BufferGeometry::new();
        g.set_attribute(
            "position",
            BufferAttribute::new(vec![0., 0., 0., 1.8, 0., 0.], 3),
        );
        g.set_attribute("lineDistance", BufferAttribute::new(vec![0., 1.8], 1));
        g.set_attribute("uv", BufferAttribute::new(vec![0., 0., 1.8, 0.], 2));
        assert!((interleaved_uv_x(&g, 1) - 1.8).abs() < 1e-5);
    }
}
