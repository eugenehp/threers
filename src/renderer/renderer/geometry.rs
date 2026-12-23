use super::*;

impl Renderer {
    /// Upload `geom` to the GPU now, instead of waiting for the first draw.
    ///
    /// Only needed when something outside the renderer wants the buffer up
    /// front — a compute pass that writes it, typically. See
    /// [`vertex_buffer`](Self::vertex_buffer).
    pub fn upload_geometry(&mut self, geom: &std::sync::Arc<BufferGeometry>) {
        self.ensure_geometry(geom);
    }

    /// The GPU vertex buffer backing `geom`, if it has been uploaded.
    ///
    /// Interleaved, `GpuMesh::VERTEX_STRIDE` bytes per vertex, laid out
    /// position(3), normal(3), uv(2), colour(4), tangent(4) as `f32`.
    /// (A geometry with [`compact_vertices`](BufferGeometry::compact_vertices)
    /// is in `GpuMesh::COMPACT_STRIDE`'s layout instead, unless it is
    /// `gpu_writable`, which always gets this one.)
    ///
    /// Writing it from a compute pass requires
    /// [`BufferGeometry::gpu_writable`], and the handle is only valid until the
    /// geometry is re-uploaded — which happens whenever
    /// [`geometry_version`](BufferGeometry::geometry_version) changes. Drive a
    /// mesh one way or the other, not both.
    pub fn vertex_buffer(&self, geom: &std::sync::Arc<BufferGeometry>) -> Option<&wgpu::Buffer> {
        self.geom_cache
            .get(&geom_cache_key(geom))
            .map(|e| &*e.mesh.vertex_buffer)
    }

    /// Cap the bytes of *new* geometry one render uploads. A mesh drawn for
    /// the first time past the cap is left out of that render and uploaded by
    /// a later one, so a burst of meshes added together (streamed map tiles, a
    /// level's rooms) is spread over several frames instead of stalling one.
    /// The first new mesh of a render always goes, however large, so nothing
    /// waits for ever; a mesh already on the GPU is never held back, re-upload
    /// or not. `None` (the default) uploads everything on first draw.
    ///
    /// [`deferred_uploads`](Self::deferred_uploads) says how many meshes the
    /// last render left out: keep rendering while it is above zero.
    pub fn set_upload_budget(&mut self, bytes: Option<u64>) {
        self.upload_budget = bytes.unwrap_or(u64::MAX);
    }

    /// The cap [`set_upload_budget`](Self::set_upload_budget) set.
    pub fn upload_budget(&self) -> Option<u64> {
        (self.upload_budget != u64::MAX).then_some(self.upload_budget)
    }

    /// How many new meshes the last render left out under the upload budget.
    pub fn deferred_uploads(&self) -> u32 {
        self.uploads_deferred
    }

    /// How many times a geometry's index was uploaded without its vertices
    /// ([`BufferGeometry::swap_index`]), since the renderer was made.
    pub fn index_swaps(&self) -> u64 {
        self.index_swaps
    }

    /// How many times a geometry's vertices were uploaded without its index
    /// (an attribute replaced, the index not), since the renderer was made.
    pub fn vertex_swaps(&self) -> u64 {
        self.vertex_swaps
    }

    /// Hand `geom`'s GPU buffers to the buffer pool: it has been replaced (a
    /// three.js layer rebuilding a geometry whose arrays changed), and the next
    /// upload of about its size will write into them instead of allocating.
    /// Drawn again, it is uploaded again.
    pub fn recycle_geometry(&mut self, geom: &std::sync::Arc<BufferGeometry>) {
        let key = geom_cache_key(geom);
        self.uv_cache.remove(&key);
        if let Some(old) = self.geom_cache.remove(&key) {
            recycle_mesh(old.mesh, &self.shared.pool);
        }
    }

    /// Bytes the buffer pool may keep (default 64 MiB); 0 turns it off. The
    /// pool is the device's, shared by its renderers (unless
    /// [`set_share_geometry`](Self::set_share_geometry) is off), so this sets
    /// it for all of them.
    pub fn set_buffer_pool_bytes(&mut self, bytes: u64) {
        super::super::gpu_mesh::lock(&self.shared.pool).set_cap(bytes);
    }

    /// `(bytes kept, uploads served)` by the buffer pool: the device's, as
    /// [`set_buffer_pool_bytes`](Self::set_buffer_pool_bytes) says.
    pub fn buffer_pool_stats(&self) -> (u64, u64) {
        self.shared.pool_stats()
    }

    /// Share geometry uploads with the device's other renderers (on by
    /// default): a mesh's buffers, its uv sets, morph targets and skinning
    /// attributes, and the buffer pool. Each geometry is then uploaded once
    /// for all of them rather than once each. Off, this renderer uploads and
    /// pools for itself, as it would alone on the device; what it already
    /// has stays until next drawn at a new version.
    pub fn set_share_geometry(&mut self, on: bool) {
        if on != self.share_geometry {
            self.share_geometry = on;
            self.shared = if on {
                SharedGeometry::for_device(&self.device)
            } else {
                SharedGeometry::private()
            };
        }
    }

    /// Whether [`set_share_geometry`](Self::set_share_geometry) is on.
    pub fn share_geometry(&self) -> bool {
        self.share_geometry
    }

    /// Drop `geom`'s GPU buffers now rather than after
    /// [`cache_retention`](Self::set_cache_retention) renders: three.js's
    /// `geometry.dispose()`. Drawn again, it is uploaded again.
    pub fn release_geometry(&mut self, geom: &std::sync::Arc<BufferGeometry>) {
        let key = geom_cache_key(geom);
        self.geom_cache.remove(&key);
        self.uv_cache.remove(&key);
    }

    /// Start a render's upload budget.
    pub(super) fn begin_upload_budget(&mut self) {
        self.uploads_deferred = 0;
        self.upload_queue.clear();
    }

    /// [`ensure_geometry`](Self::ensure_geometry) under the upload budget:
    /// false when `geom` is new to the GPU and a budget is set, in which case
    /// the caller leaves `obj` out of this render. The geometry joins the
    /// queue [`flush_upload_queue`](Self::flush_upload_queue) uploads, by
    /// `obj`'s [`upload_priority`](crate::Object3D::upload_priority), then
    /// whether its bounds meet `frustum`, then scene order.
    pub(super) fn ensure_geometry_budgeted(
        &mut self,
        geom: &std::sync::Arc<BufferGeometry>,
        obj: &crate::Object3D,
        frustum: &Frustum,
    ) -> bool {
        let key = geom_cache_key(geom);
        // Not held back either when another renderer on the device has it up:
        // nothing is sent.
        if self.upload_budget == u64::MAX
            || self.geom_cache.contains_key(&key)
            || self.shared.mesh(geom).is_some()
        {
            self.ensure_geometry(geom);
            return true;
        }
        let sphere = *self
            .upload_spheres
            .entry(key)
            .or_insert_with(|| local_bounding_sphere(geom));
        let in_view =
            sphere.is_none_or(|s| frustum.intersects_sphere(&s.apply_matrix4(&obj.matrix_world)));
        let order = self.upload_queue.len() as u32;
        self.upload_queue.push(UploadCandidate {
            geom: geom.clone(),
            priority: obj.upload_priority,
            in_view,
            order,
        });
        false
    }

    /// Upload what [`ensure_geometry_budgeted`](Self::ensure_geometry_budgeted)
    /// queued, best first, up to the budget: the first always goes, however
    /// large, so nothing waits for ever. The rest count as deferred. What is
    /// uploaded here draws from the next render.
    pub(super) fn flush_upload_queue(&mut self) {
        let mut queue = std::mem::take(&mut self.upload_queue);
        if queue.is_empty() {
            self.upload_spheres.clear();
            return;
        }
        queue.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(b.in_view.cmp(&a.in_view))
                .then(a.order.cmp(&b.order))
        });
        let mut spent = 0u64;
        let mut seen = std::collections::HashSet::new();
        let mut waiting = std::collections::HashSet::new();
        for c in &queue {
            let key = geom_cache_key(&c.geom);
            // one geometry drawn by several objects is queued once per object
            if !seen.insert(key as usize) {
                continue;
            }
            let verts = c.geom.get_attribute("position").map_or(0, |p| p.count()) as u64;
            let indices = c.geom.index.as_ref().map_or(0, |i| i.len()) as u64;
            let bytes = verts * GpuMesh::VERTEX_STRIDE + indices * 4;
            if spent > 0 && spent + bytes > self.upload_budget {
                self.uploads_deferred += 1;
                waiting.insert(key as usize);
                continue;
            }
            spent += bytes.max(1);
            self.ensure_geometry(&c.geom);
        }
        // Spheres only for what still waits: an address freed and reused by
        // another geometry must not inherit one.
        self.upload_spheres
            .retain(|k, _| waiting.contains(&(*k as usize)));
        queue.clear();
        self.upload_queue = queue;
    }

    pub(super) fn ensure_geometry(&mut self, geom: &std::sync::Arc<BufferGeometry>) {
        let key = geom_cache_key(geom);
        let ver = geom.geometry_version;
        let now = self.instance_frame;
        let stale = match self.geom_cache.get_mut(&key) {
            Some(e) => {
                e.last_frame = now;
                e.version != ver
            }
            None => true,
        };
        // Another renderer on the device has this version up already.
        let shared = if stale { self.shared.mesh(geom) } else { None };
        if let Some(mesh) = shared {
            let old = self.geom_cache.insert(
                key,
                CachedGpuMesh {
                    version: ver,
                    vertex_version: geom.vertex_version,
                    index_version: geom.index_version,
                    last_frame: now,
                    mesh,
                    sphere: local_bounding_sphere(geom),
                    bounds: local_bounding_box(geom),
                    #[cfg(feature = "occlusion")]
                    occlusion: None,
                },
            );
            if let Some(old) = old {
                recycle_mesh(old.mesh, &self.shared.pool);
            }
        } else if stale {
            // Only the vertices are new: they go up alone, beside the index
            // buffer the mesh has (`BufferGeometry::index_version`).
            let vertices_only = self
                .geom_cache
                .get(&key)
                .filter(|e| {
                    e.index_version == geom.index_version
                        && e.vertex_version != geom.vertex_version
                        && e.mesh.index_buffer.is_some()
                })
                .and_then(|e| {
                    e.mesh
                        .with_vertices(&self.device, &self.queue, &self.shared.pool, geom)
                });
            if let Some(mesh) = vertices_only {
                let mesh = self.shared.publish_mesh(geom, std::sync::Arc::new(mesh));
                let sphere = local_bounding_sphere(geom);
                let bounds = local_bounding_box(geom);
                if let Some(e) = self.geom_cache.get_mut(&key) {
                    let old = std::mem::replace(&mut e.mesh, mesh);
                    e.version = ver;
                    e.vertex_version = geom.vertex_version;
                    e.sphere = sphere;
                    e.bounds = bounds;
                    #[cfg(feature = "occlusion")]
                    {
                        e.occlusion = None;
                    }
                    // Its vertex buffer to the pool; the index stays with
                    // the new mesh.
                    recycle_mesh(old, &self.shared.pool);
                }
                self.vertex_swaps += 1;
            } else
            // Only the index is new: the vertices on the GPU are still right.
            if let Some(e) = self.geom_cache.get_mut(&key)
                && e.vertex_version == geom.vertex_version
                && e.mesh.compact == (geom.compact_vertices && !geom.gpu_writable)
                && e.mesh.index_buffer.is_some()
            {
                // In place unless shared; a copy then, which keeps the old
                // index out of the pool while another renderer draws with it.
                let mesh = std::sync::Arc::make_mut(&mut e.mesh);
                mesh.replace_index(&self.device, &self.queue, &self.shared.pool, geom);
                e.mesh = self.shared.publish_mesh(geom, e.mesh.clone());
                e.version = ver;
                e.index_version = geom.index_version;
                #[cfg(feature = "occlusion")]
                {
                    e.occlusion = None;
                }
                self.index_swaps += 1;
            } else {
                // A changed geometry's old buffers are the likeliest fit for its new ones.
                if let Some(old) = self.geom_cache.remove(&key) {
                    recycle_mesh(old.mesh, &self.shared.pool);
                }
                let mesh = self.shared.publish_mesh(
                    geom,
                    std::sync::Arc::new(GpuMesh::upload_pooled(
                        &self.device,
                        Some(&self.queue),
                        &self.shared.pool,
                        geom,
                    )),
                );
                let sphere = local_bounding_sphere(geom);
                self.geom_cache.insert(
                    key,
                    CachedGpuMesh {
                        version: ver,
                        vertex_version: geom.vertex_version,
                        index_version: geom.index_version,
                        last_frame: now,
                        mesh,
                        sphere,
                        bounds: local_bounding_box(geom),
                        #[cfg(feature = "occlusion")]
                        occlusion: None,
                    },
                );
            }
        }
        #[cfg(feature = "occlusion")]
        if self.occlusion.is_some()
            && let Some(e) = self.geom_cache.get_mut(&key)
            && e.occlusion.is_none()
        {
            e.occlusion = Some(std::sync::Arc::new(super::occlusion::OcclusionShape::of(
                geom,
            )));
        }
        self.ensure_uv_sets(geom);
    }

    /// Upload `geom`'s `uv1`/`uv2`/`uv3` as its [`UvSetTexture`], once per
    /// geometry version; drop it when the geometry no longer has any.
    pub(super) fn ensure_uv_sets(&mut self, geom: &std::sync::Arc<BufferGeometry>) {
        let key = geom_cache_key(geom);
        let ver = geom.geometry_version;
        if self.uv_cache.get(&key).is_some_and(|u| u.version == ver) {
            return;
        }
        if let Some(t) = self.shared.uv_sets(geom) {
            self.set_uv_sets(key, t);
            return;
        }
        let sets = UV_SET_NAMES.map(|n| geom.get_attribute(n).filter(|a| a.item_size >= 2));
        let count = geom.get_attribute("position").map_or(0, |p| p.count());
        if sets.iter().all(Option::is_none) || count == 0 {
            self.uv_cache.remove(&key);
            return;
        }
        let texels = (count * 2) as u32;
        let max = self.device.limits().max_texture_dimension_2d.max(1);
        let width = texels.min(max);
        let height = texels.div_ceil(width);
        let mut data = vec![0.0f32; (width * height * 4) as usize];
        for (set, attr) in sets.iter().enumerate() {
            let Some(a) = attr else { continue };
            for v in 0..count.min(a.count()) {
                let at = (v * 2 + set / 2) * 4 + (set % 2) * 2;
                data[at] = a.array[v * a.item_size];
                data[at + 1] = a.array[v * a.item_size + 1];
            }
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("threers uv sets"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&data),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 16),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let t = self.shared.publish_uv_sets(
            geom,
            std::sync::Arc::new(UvSetTexture {
                version: ver,
                _texture: texture,
                view,
            }),
        );
        self.set_uv_sets(key, t);
    }

    /// Bind `t` as geometry `key`'s uv sets from now on.
    fn set_uv_sets(&mut self, key: *const BufferGeometry, t: std::sync::Arc<UvSetTexture>) {
        self.uv_cache.insert(key, t);
        self.tex_bg_cache.retain(|k, _| k.3 .0 != key as usize);
        self.variant_bg_cache.retain(|k, _| k.1 .0 != key as usize);
    }

    /// The identity of the uv-set texture a draw of geometry `key` binds —
    /// part of its bind group's cache key; `(0, 0)` for none.
    pub(super) fn uv_key(&self, key: *const BufferGeometry) -> (usize, u32) {
        self.uv_cache
            .get(&key)
            .map_or((0, 0), |u| (key as usize, u.version))
    }

    /// Upload `geom`'s morph targets as three.js's morph texture, once per
    /// geometry version. Returns the cache key and version to bind, or `None`
    /// when the geometry has no morph targets.
    pub(super) fn ensure_morph(
        &mut self,
        geom: &std::sync::Arc<BufferGeometry>,
    ) -> Option<(usize, u32)> {
        let key = geom_cache_key(geom);
        let ver = geom.geometry_version;
        if self.morph_cache.get(&key).is_some_and(|m| m.version == ver) {
            return Some((key as usize, ver));
        }
        if let Some(m) = self.shared.morph(geom) {
            self.morph_cache.insert(key, m);
            return Some((key as usize, ver));
        }
        let texels = crate::core::MorphTexels::build(geom)?;
        if texels.targets == 0 || texels.vertex_count == 0 {
            return None;
        }
        // three.js: one row of `vertexCount · stride` texels, wrapped onto
        // more rows when that passes the maximum texture width.
        let per_layer = texels.vertex_count * texels.stride;
        let max = self.device.limits().max_texture_dimension_2d.max(1);
        let width = per_layer.min(max);
        let height = per_layer.div_ceil(width);
        // At least two layers: WebGL2 (wgpu's GL backend) makes a
        // one-layer texture a plain `TEXTURE_2D`, and the shader's
        // `sampler2DArray` then reads zeros from it — a single morph target
        // collapsed every vertex to the origin there. The spare layer is
        // never read.
        let layers = texels.targets.max(2);
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("threers morph texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Each layer padded out to whole rows.
        let row = (width * 4) as usize;
        let mut padded = vec![0.0f32; row * height as usize * layers as usize];
        let layer_len = (per_layer * 4) as usize;
        for t in 0..texels.targets as usize {
            let src = &texels.data[t * layer_len..(t + 1) * layer_len];
            let dst = t * row * height as usize;
            padded[dst..dst + layer_len].copy_from_slice(src);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&padded),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 16),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let m = self.shared.publish_morph(
            geom,
            std::sync::Arc::new(MorphTexture {
                version: ver,
                _texture: texture,
                view,
                instance_layer: None,
            }),
        );
        self.morph_cache.insert(key, m);
        Some((key as usize, ver))
    }

    /// An `InstancedMesh`'s morph texture: `geom`'s targets as in
    /// [`ensure_morph`](Self::ensure_morph), plus one more layer holding
    /// three.js's `InstancedMesh.morphTexture` — `instances` rows of
    /// `row_len` floats (base influence, then the influences), one float a
    /// texel in `.x`, row-major over the layer's width. Cached under `owner`
    /// (the object), rebuilt when the geometry or the row layout changes and
    /// otherwise only the rows are rewritten.
    ///
    /// One texture rather than a second binding because the mesh layout is
    /// already at WebGL2's sixteen texture units.
    /// The GPU buffer for `obj`'s instance data `slot`, holding `data`: last
    /// frame's buffer when it is big enough, rewritten only if `data`
    /// changed, else a new one with room to grow.
    pub(super) fn instance_buffer(
        &mut self,
        obj: crate::core::ObjectId,
        slot: u8,
        data: Vec<f32>,
        version: Option<(u64, usize)>,
    ) -> wgpu::Buffer {
        let frame = self.instance_frame;
        let bytes = (data.len() * 4) as u64;
        if let Some(c) = self.instance_cache.get_mut(&(obj, slot))
            && c.buffer.size() >= bytes.max(4)
        {
            // A versioned mesh got here because its version moved: write.
            if version.is_some() || c.data != data {
                // Only the span that changed, when the old contents are known
                // and the length is the same: an animation that moves a few
                // instances of many uploads those, not the whole buffer.
                let span = (version.is_none() && c.data.len() == data.len())
                    .then(|| {
                        let first = c
                            .data
                            .iter()
                            .zip(&data)
                            .position(|(a, b)| a.to_bits() != b.to_bits())?;
                        let last = c
                            .data
                            .iter()
                            .zip(&data)
                            .rposition(|(a, b)| a.to_bits() != b.to_bits())?;
                        Some((first, last + 1))
                    })
                    .flatten();
                match span {
                    Some((lo, hi)) => self.queue.write_buffer(
                        &c.buffer,
                        (lo * 4) as u64,
                        bytemuck::cast_slice(&data[lo..hi]),
                    ),
                    None => self
                        .queue
                        .write_buffer(&c.buffer, 0, bytemuck::cast_slice(&data)),
                }
                c.data = if version.is_some() { Vec::new() } else { data };
                self.instance_stamps += 1;
                c.stamp = self.instance_stamps;
            }
            c.frame = frame;
            c.version = version;
            return c.buffer.clone();
        }
        // Half again, so a mesh that grows a little each frame is not
        // reallocated every frame.
        let size = ((bytes + bytes / 2).max(16)).div_ceil(4) * 4;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("threers instance buffer"),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&buffer, 0, bytemuck::cast_slice(&data));
        self.instance_stamps += 1;
        self.instance_cache.insert(
            (obj, slot),
            InstanceBuffer {
                buffer: buffer.clone(),
                // A versioned mesh is never compared, so keep no copy.
                data: if version.is_some() { Vec::new() } else { data },
                frame,
                version,
                stamp: self.instance_stamps,
            },
        );
        buffer
    }

    /// The instance buffer of an automatic batch holding `data`: the one a
    /// recent frame made for the same content, or a new one.
    pub(super) fn batch_buffer(&mut self, data: &[f32]) -> wgpu::Buffer {
        let key = hash_words(data.iter().map(|v| v.to_bits() as u64)) ^ data.len() as u64;
        let frame = self.instance_frame;
        let device = &self.device;
        let (buffer, used) = self.batch_buffers.entry(key).or_insert_with(|| {
            let buffer = crate::gpu::create_buffer_init(
                &**device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("threers batch instances"),
                    contents: bytemuck::cast_slice(data),
                    usage: wgpu::BufferUsages::VERTEX,
                },
            );
            (buffer, frame)
        });
        *used = frame;
        buffer.clone()
    }

    /// The content stamp of `obj`'s instance slot, 0 when it has none.
    pub(super) fn instance_stamp(&self, obj: crate::core::ObjectId, slot: u8) -> u64 {
        self.instance_cache.get(&(obj, slot)).map_or(0, |c| c.stamp)
    }

    /// Last frame's buffer for `obj`'s slot when its `instance_version` (and
    /// count) say nothing changed — without reading the instance data.
    pub(super) fn cached_instances(
        &mut self,
        obj: crate::core::ObjectId,
        slot: u8,
        version: Option<(u64, usize)>,
    ) -> Option<wgpu::Buffer> {
        let v = version?;
        let c = self.instance_cache.get_mut(&(obj, slot))?;
        if c.version != Some(v) {
            return None;
        }
        c.frame = self.instance_frame;
        Some(c.buffer.clone())
    }

    pub(super) fn ensure_instance_morph(
        &mut self,
        owner: usize,
        geom: &std::sync::Arc<BufferGeometry>,
        rows: &[f32],
        instances: u32,
        row_len: u32,
    ) -> Option<(usize, u32)> {
        let key = owner as *const BufferGeometry;
        // High bit set, so it can never equal a plain geometry version.
        let ver = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (
                geom_cache_key(geom),
                geom.geometry_version,
                instances,
                row_len,
            )
                .hash(&mut h);
            (h.finish() as u32) | 0x8000_0000
        };
        let texel_rows = |width: u32| -> Vec<f32> {
            let n = (instances * row_len) as usize;
            let rows_needed = (n as u32).div_ceil(width).max(1);
            let mut out = vec![0.0f32; (width * rows_needed * 4) as usize];
            for (i, v) in rows.iter().take(n).enumerate() {
                out[i * 4] = *v;
            }
            out
        };
        if let Some(m) = self.morph_cache.get(&key).filter(|m| m.version == ver) {
            let (layer, width) = m.instance_layer?;
            let data = texel_rows(width);
            let rows_needed = (data.len() / 4) as u32 / width;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &m._texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&data),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 16),
                    rows_per_image: Some(rows_needed),
                },
                wgpu::Extent3d {
                    width,
                    height: rows_needed,
                    depth_or_array_layers: 1,
                },
            );
            return Some((owner, ver));
        }
        let texels = crate::core::MorphTexels::build(geom)?;
        if texels.targets == 0 || texels.vertex_count == 0 || instances == 0 {
            return None;
        }
        let per_layer = texels.vertex_count * texels.stride;
        let max = self.device.limits().max_texture_dimension_2d.max(1);
        let width = per_layer.min(max);
        let height = per_layer
            .div_ceil(width)
            .max((instances * row_len).div_ceil(width));
        if height > max {
            return None;
        }
        let layers = (texels.targets + 1).max(2);
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("threers instanced morph texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let row = (width * 4) as usize;
        let layer_size = row * height as usize;
        let mut padded = vec![0.0f32; layer_size * layers as usize];
        let layer_len = (per_layer * 4) as usize;
        for t in 0..texels.targets as usize {
            let src = &texels.data[t * layer_len..(t + 1) * layer_len];
            padded[t * layer_size..t * layer_size + layer_len].copy_from_slice(src);
        }
        let inst = texel_rows(width);
        let at = texels.targets as usize * layer_size;
        padded[at..at + inst.len()].copy_from_slice(&inst);
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&padded),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 16),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // Not shared: the rows are this renderer's.
        self.morph_cache.insert(
            key,
            std::sync::Arc::new(MorphTexture {
                version: ver,
                _texture: texture,
                view,
                instance_layer: Some((texels.targets, width)),
            }),
        );
        Some((owner, ver))
    }

    /// The wireframe line list of one partial span of `geom` — a group or a
    /// draw range — cached by geometry version and span.
    pub(super) fn ensure_wire_span(
        &mut self,
        geom: &std::sync::Arc<BufferGeometry>,
        start: u32,
        end: u32,
    ) {
        let k = (geom_cache_key(geom), geom.geometry_version, start, end);
        if self.wire_span_cache.contains_key(&k) {
            return;
        }
        // A runaway guard: spans are few and stable per geometry, and a
        // stale version's entries are simply never asked for again.
        if self.wire_span_cache.len() > 1024 {
            self.wire_span_cache.clear();
        }
        let flat = geom.wireframe_indices_in(start, end);
        let buf = crate::gpu::create_buffer_init(
            &*self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("threers wireframe span index buffer"),
                // An empty buffer cannot be bound; one dummy index, drawn zero
                // times, stands in.
                contents: bytemuck::cast_slice(if flat.is_empty() { &[0u32] } else { &flat }),
                usage: wgpu::BufferUsages::INDEX,
            },
        );
        self.wire_span_cache.insert(k, (buf, flat.len() as u32));
    }

    /// Give `geom`'s cached upload its wireframe line list. Call after
    /// [`ensure_geometry`](Self::ensure_geometry) for a `wireframe: true`
    /// material; a re-upload drops the list, so it follows `geometry_version`.
    pub(super) fn ensure_wire_indices(&mut self, geom: &std::sync::Arc<BufferGeometry>) {
        if let Some(e) = self.geom_cache.get_mut(&geom_cache_key(geom)) {
            // Once for every renderer sharing the mesh.
            e.mesh.ensure_wire_indices(&self.device, geom);
        }
    }

    /// Drop every cached GPU mesh, freeing their buffers.
    ///
    /// The cache is keyed by the address of the geometry's `Arc`, which is
    /// stable only while that `Arc` is alive. Code that feeds the renderer a
    /// *fresh* geometry every frame — a CAD model re-evaluated per frame, say —
    /// must call this between frames: without it the cache grows without bound,
    /// and an allocator that reuses a freed address could serve the old mesh
    /// for the new geometry.
    ///
    /// Scenes that keep their geometry alive (the usual case) never need this.
    pub fn clear_geometry_cache(&mut self) {
        self.geom_cache.clear();
        super::super::gpu_mesh::lock(&self.shared.pool).clear();
        self.skin_attr_cache.clear();
        self.morph_cache.clear();
        self.wire_span_cache.clear();
    }

    /// How many GPU meshes are currently cached.
    pub fn cached_geometry_count(&self) -> usize {
        self.geom_cache.len()
    }

    /// Bytes in the cached meshes' vertex and index buffers: the GPU memory
    /// the geometry this renderer draws takes (not counting the buffer pool).
    /// A mesh shared with the device's other renderers counts in each of
    /// theirs too; [`device_geometry_bytes`](Self::device_geometry_bytes)
    /// counts it once.
    pub fn cached_geometry_bytes(&self) -> u64 {
        self.geom_cache
            .values()
            .map(|e| {
                e.mesh.vertex_buffer.size() + e.mesh.index_buffer.as_ref().map_or(0, |b| b.size())
            })
            .sum()
    }

    /// Bytes in the vertex and index buffers of every mesh the device's
    /// renderers share, each counted once: with
    /// [`set_share_geometry`](Self::set_share_geometry) on everywhere, the GPU
    /// memory the device's geometry takes (not counting the buffer pool).
    pub fn device_geometry_bytes(&self) -> u64 {
        self.shared.geometry_bytes()
    }

    /// Drop the GPU meshes (and UV sets) no render has drawn for
    /// `cache_retention` renders — see
    /// [`set_cache_retention`](Self::set_cache_retention). Run at the end of
    /// each render, with the texture cache's own eviction.
    ///
    /// What this frees is, in practice, removed meshes' geometry: an app that
    /// streams content in and out (map tiles, a level's rooms) no longer has
    /// its GPU memory only ever grow.
    pub(super) fn evict_unused_geometry(&mut self, now: u64) {
        if self.cache_retention == u64::MAX {
            return;
        }
        let cutoff = now.saturating_sub(self.cache_retention);
        let mut gone = Vec::new();
        self.geom_cache.retain(|k, e| {
            let keep = e.last_frame >= cutoff;
            if !keep {
                gone.push(*k);
            }
            keep
        });
        for k in gone {
            self.uv_cache.remove(&k);
        }
    }
}

/// Hand a mesh dropped from the cache to `pool`, unless another renderer on the
/// device still draws with it.
fn recycle_mesh(
    mesh: std::sync::Arc<GpuMesh>,
    pool: &std::sync::Mutex<super::super::gpu_mesh::BufferPool>,
) {
    if let Ok(mesh) = std::sync::Arc::try_unwrap(mesh) {
        mesh.recycle(pool);
    }
}
