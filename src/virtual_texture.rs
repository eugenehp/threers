//! Virtual textures: one texture far larger than GPU memory, of which only the
//! tiles the camera needs are on the GPU.
//!
//! A [`VirtualTexture`] keeps an atlas of pages and a page table on the
//! renderer's GPU, and a [`TileSource`] gives it texels. Its
//! [`material`](VirtualTexture::material) draws with it; each frame,
//! [`update`](VirtualTexture::update) draws the scene small to see which
//! pages the view uses and loads those that are missing, coarsest first, so
//! something always shows while finer pages stream. The bookkeeping is
//! [`threers_vt`]; see its docs for how pages, the atlas and the table fit.
//!
//! ```no_run
//! use threers::prelude::*;
//! use threers::virtual_texture::{FnSource, Layout, VirtualTexture};
//!
//! # fn demo(hr: &mut HeadlessRenderer, scene: &mut Scene, camera: &PerspectiveCamera) {
//! // 65536 texels square, made on the fly: 16 GiB as one texture.
//! let layout = Layout::new(65536, 128, 4).unwrap();
//! let source = FnSource(|mip: u32, x: u32, y: u32| {
//!     let c = (((x >> 6) ^ (y >> 6)) & 1) as u8 * 200 + mip as u8 * 4;
//!     [c, c, c, 255]
//! });
//! let mut vt = VirtualTexture::new(hr.renderer(), layout, (16, 16), source);
//! let plane = std::sync::Arc::new(PlaneGeometry::new(100.0, 100.0));
//! scene.add(Object3D::mesh(Mesh::from_arc(plane, vt.material())));
//! loop {
//!     vt.update(hr.renderer(), scene, camera);
//!     hr.render(scene, camera);
//! #   break;
//! }
//! # }
//! ```

use crate::cameras::Camera;
use crate::core::ObjectKind;
use crate::materials::{Material, ShaderMaterial};
use crate::renderer::{RenderTarget, Renderer};
use crate::scene::Scene;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

pub use threers_vt::{
    FnSource, ImageSource, Layout, LayoutError, Load, PageCache, PageId, PageTable, TileSource,
};

/// What the feedback readback is doing.
const IDLE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

/// A virtual texture on a renderer's GPU. See the [module docs](self).
pub struct VirtualTexture {
    layout: Layout,
    cache: PageCache,
    table: PageTable,
    source: Box<dyn TileSource + Send + Sync>,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    atlas: wgpu::Texture,
    table_texture: wgpu::Texture,
    atlas_view: Arc<wgpu::TextureView>,
    table_view: Arc<wgpu::TextureView>,
    material: Arc<Material>,
    feedback: Arc<Material>,
    blank: Arc<Material>,
    /// The feedback image: its target, the buffer it is copied to, its row
    /// pitch, and where the copy is.
    target: Option<RenderTarget>,
    readback: Option<(wgpu::Buffer, u32)>,
    state: Arc<AtomicU8>,
    /// The feedback image is this many times smaller than the view, each way.
    pub feedback_scale: u32,
    /// Most pages loaded in one [`update`](Self::update).
    pub budget: usize,
    bias: f32,
    loaded: usize,
    /// The renderer's colour format, which the feedback image must share:
    /// custom materials are built for it alone.
    format: wgpu::TextureFormat,
}

impl VirtualTexture {
    /// A virtual texture of `layout`, with an atlas of `atlas.0` by
    /// `atlas.1` pages (each at most 255) on `renderer`'s GPU, its texels
    /// from `source` as sRGB colour.
    ///
    /// # Panics
    ///
    /// If the atlas is larger than 255 pages either way, or than the GPU's
    /// largest texture.
    pub fn new(
        renderer: &Renderer,
        layout: Layout,
        atlas: (u32, u32),
        source: impl TileSource + Send + Sync + 'static,
    ) -> Self {
        assert!(
            atlas.0 <= 255 && atlas.1 <= 255,
            "at most 255 atlas pages each way"
        );
        let (device, queue) = (renderer.device_arc(), renderer.queue_arc());
        let slot = layout.slot();
        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("threers virtual texture atlas"),
            size: wgpu::Extent3d {
                width: atlas.0 * slot,
                height: atlas.1 * slot,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let pages = layout.pages(0);
        let table_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("threers virtual texture page table"),
            size: wgpu::Extent3d {
                width: pages,
                height: pages,
                depth_or_array_layers: 1,
            },
            mip_level_count: layout.mips(),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let atlas_view = Arc::new(atlas_texture.create_view(&Default::default()));
        let table_view = Arc::new(table_texture.create_view(&Default::default()));
        let mut vt = Self {
            layout,
            cache: PageCache::new(layout, atlas.0, atlas.1),
            table: PageTable::new(layout),
            source: Box::new(source),
            device,
            queue,
            atlas: atlas_texture,
            table_texture,
            atlas_view,
            table_view,
            material: Arc::new(Material::Basic(Default::default())),
            feedback: Arc::new(Material::Basic(Default::default())),
            blank: Arc::new(Material::Shader(blank())),
            target: None,
            readback: None,
            state: Arc::new(AtomicU8::new(IDLE)),
            feedback_scale: 8,
            budget: 32,
            bias: 0.0,
            loaded: 0,
            format: renderer.color_format(),
        };
        vt.material = Arc::new(Material::Shader(vt.shader_material(
            "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    \
             return vt_color(in.uv);\n}\n",
        )));
        vt.feedback = Arc::new(Material::Shader(vt.feedback_material()));
        // The coarsest page, so there is something to draw from the start.
        vt.request(std::iter::empty());
        vt
    }

    /// The material that draws the texture, unlit, at the mesh's UVs (which
    /// wrap). Meshes drawn with it are what [`update`](Self::update) asks
    /// pages for.
    pub fn material(&self) -> Arc<Material> {
        self.material.clone()
    }

    /// A material of your own reading this texture: `fragment` is a
    /// [`ShaderMaterial`] fragment, which can call `vt_color(uv)` (the
    /// texture's colour, linear) and the [`threers_vt::WGSL`] functions. Meshes
    /// drawn with it are not seen by [`update`](Self::update) unless their
    /// material is also what [`material`](Self::material) returns, so to
    /// light the texture, use this one for drawing and ask for pages with
    /// [`request`](Self::request) or [`update_with`](Self::update_with).
    pub fn shader_material(&self, fragment: &str) -> ShaderMaterial {
        let mut m = ShaderMaterial::new(format!("{}{}{}", threers_vt::WGSL, VT_COLOR, fragment));
        m.textures = vec![
            crate::marks::gpu::TextureView::from(self.table_view.clone()),
            crate::marks::gpu::TextureView::from(self.atlas_view.clone()),
        ];
        m.data = self.params(0.0).to_vec();
        m.tone_mapped = false;
        m
    }

    fn feedback_material(&self) -> ShaderMaterial {
        let mut m = ShaderMaterial::new(format!(
            "{}\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {{\n    \
             let p0 = u_data.data[0];\n    \
             let f = vt_feedback(in.uv, vt_lod(in.uv, p0, u_data.data[1]), p0);\n    \
             if (u_data.data[1].w > 0.5) {{\n        \
             return vec4<f32>(vt_unencode(f.rgb), f.a);\n    \
             }}\n    \
             return f;\n}}\n",
            threers_vt::WGSL
        ));
        // At a smaller size, each pixel spans more texels: take that back
        // out, so the mip asked for is the one the full view samples.
        let mut data = self.params(-(self.feedback_scale.max(1) as f32).log2());
        // An sRGB target encodes what is written; write its decoding, so
        // the bytes stored are the page's.
        data[1][3] = if self.format.is_srgb() { 1.0 } else { 0.0 };
        m.data = data.to_vec();
        m.tone_mapped = false;
        m
    }

    /// The shader's `p0` and `p1` (see [`threers_vt::WGSL`]).
    fn params(&self, extra_bias: f32) -> [[f32; 4]; 2] {
        let (a, d) = self.cache.size();
        let l = self.layout;
        [
            [
                l.size() as f32,
                l.tile() as f32,
                l.border() as f32,
                l.mips() as f32,
            ],
            [
                (a * l.slot()) as f32,
                (d * l.slot()) as f32,
                self.bias + extra_bias,
                0.0,
            ],
        ]
    }

    /// The layout.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// The atlas's contents.
    pub fn cache(&self) -> &PageCache {
        &self.cache
    }

    /// The page table.
    pub fn table(&self) -> &PageTable {
        &self.table
    }

    /// Pages loaded by the last [`update`](Self::update) or
    /// [`request`](Self::request).
    pub fn loaded(&self) -> usize {
        self.loaded
    }

    /// Asks for `pages` (and their ancestors), loads up to
    /// [`budget`](Self::budget) of those missing, and brings the page table
    /// up to date. Returns how many loaded.
    pub fn request(&mut self, pages: impl IntoIterator<Item = PageId>) -> usize {
        let loads = self.cache.request(pages, self.budget);
        let slot = self.layout.slot();
        for load in &loads {
            let texels = self.source.tile(&self.layout, load.page);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: load.slot.0 * slot,
                        y: load.slot.1 * slot,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(slot * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: slot,
                    height: slot,
                    depth_or_array_layers: 1,
                },
            );
        }
        for (mip, rows) in self.table.update(&self.cache).into_iter().enumerate() {
            if rows.is_empty() {
                continue;
            }
            let n = self.layout.pages(mip as u32);
            let texels = self.table.texels(mip as u32);
            let from = (rows.start * n * 4) as usize;
            let to = (rows.end * n * 4) as usize;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.table_texture,
                    mip_level: mip as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: rows.start,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &texels[from..to],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(n * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: n,
                    height: rows.end - rows.start,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.loaded = loads.len();
        self.loaded
    }

    /// One frame's streaming: reads the pages the last feedback image asked
    /// for, if it has come back, and loads them; then, if no readback is
    /// waiting, draws the scene from `camera` into a new one, `1 /
    /// feedback_scale` the size of the renderer's view. Never waits for the
    /// GPU, so the pages a view needs arrive a frame or two after it first
    /// shows. Returns how many pages loaded.
    pub fn update(
        &mut self,
        renderer: &mut Renderer,
        scene: &mut Scene,
        camera: &dyn Camera,
    ) -> usize {
        let size = renderer.drawing_buffer_size();
        self.update_with(renderer, scene, camera, size)
    }

    /// [`update`](Self::update) for a view of `size` pixels, rather than the
    /// renderer's own: for a render target.
    pub fn update_with(
        &mut self,
        renderer: &mut Renderer,
        scene: &mut Scene,
        camera: &dyn Camera,
        size: (u32, u32),
    ) -> usize {
        let _ = self.device.poll(wgpu::PollType::Poll);
        let mut loaded = 0;
        match self.state.load(Ordering::Acquire) {
            READY => {
                let (buffer, _) = self.readback.as_ref().expect("a readback is ready");
                let wanted = {
                    let bytes = buffer.slice(..).get_mapped_range().expect("mapped");
                    if matches!(
                        self.format,
                        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                    ) {
                        let mut rgba = bytes.to_vec();
                        for t in rgba.as_chunks_mut::<4>().0 {
                            t.swap(0, 2);
                        }
                        threers_vt::decode(&rgba)
                    } else {
                        threers_vt::decode(&bytes)
                    }
                };
                buffer.unmap();
                self.state.store(IDLE, Ordering::Release);
                loaded = self.request(wanted.into_keys());
            }
            FAILED => self.state.store(IDLE, Ordering::Release),
            _ => self.loaded = 0,
        }
        if self.state.load(Ordering::Acquire) == IDLE {
            self.draw_feedback(renderer, scene, camera, size);
        }
        loaded
    }

    /// Whether a feedback image is on its way back.
    pub fn waiting(&self) -> bool {
        self.state.load(Ordering::Acquire) == WAITING
    }

    fn draw_feedback(
        &mut self,
        renderer: &mut Renderer,
        scene: &mut Scene,
        camera: &dyn Camera,
        size: (u32, u32),
    ) {
        let scale = self.feedback_scale.max(1);
        let (w, h) = ((size.0 / scale).max(1), (size.1 / scale).max(1));
        if self
            .target
            .as_ref()
            .is_none_or(|t| (t.width, t.height) != (w, h))
        {
            self.target = Some(RenderTarget::new(&self.device, w, h, self.format));
            let pitch = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            self.readback = Some((
                self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("threers virtual texture feedback"),
                    size: u64::from(pitch * h),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                pitch,
            ));
        }
        let target = self.target.as_ref().expect("made above");

        // Every mesh drawing this texture writes the pages it wants; every
        // other one writes "nothing", hiding what is behind it as it should;
        // the background asks for nothing. Put back afterwards.
        let swapped = swap(scene, &self.material, &self.feedback, &self.blank);
        let background = (scene.background, scene.background_alpha, scene.fog);
        scene.background = crate::math::Color::new(0.0, 0.0, 0.0);
        scene.background_alpha = 0.0;
        scene.fog = Default::default();
        renderer.render_to(scene, camera, target);
        (scene.background, scene.background_alpha, scene.fog) = background;
        restore(scene, swapped);

        let (buffer, pitch) = self.readback.as_ref().expect("made with the target");
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            target.color_texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(*pitch),
                    rows_per_image: None,
                },
            },
            target.color_texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        self.state.store(WAITING, Ordering::Release);
        let state = self.state.clone();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            state.store(if r.is_ok() { READY } else { FAILED }, Ordering::Release);
        });
    }
}

/// `vt_color(uv)`: the material's texture at `uv`, from its bindings.
const VT_COLOR: &str = "
fn vt_color(uv: vec2<f32>) -> vec4<f32> {
    let p0 = u_data.data[0];
    let p1 = u_data.data[1];
    return vt_sample(u_tex0, u_tex1, uv, vt_lod(uv, p0, p1), p0);
}
";

fn blank() -> ShaderMaterial {
    let mut m = ShaderMaterial::new(
        "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    \
         return vec4<f32>(0.0);\n}\n",
    );
    m.tone_mapped = false;
    m
}

/// What a feedback draw changed, to put back.
enum Swapped {
    Material(crate::core::ObjectId, Arc<Material>, Vec<Arc<Material>>),
    Hidden(crate::core::ObjectId),
}

fn swap(
    scene: &mut Scene,
    ours: &Arc<Material>,
    feedback: &Arc<Material>,
    blank: &Arc<Material>,
) -> Vec<Swapped> {
    let mut ids = Vec::new();
    scene
        .arena
        .traverse_visible(scene.root, &mut |id, obj| match obj.kind {
            ObjectKind::Mesh(_) => ids.push((id, true)),
            // Instanced, skinned, lines, points and sprites draw nothing in the
            // feedback image: they hide no pages, which only means pages behind
            // them load too.
            ObjectKind::InstancedMesh(_)
            | ObjectKind::SkinnedMesh(_)
            | ObjectKind::Points(_)
            | ObjectKind::Sprite(_)
            | ObjectKind::LineSegments(_) => ids.push((id, false)),
            _ => {}
        });
    let pick = |m: &Arc<Material>| {
        if Arc::ptr_eq(m, ours) {
            feedback.clone()
        } else {
            blank.clone()
        }
    };
    let mut out = Vec::new();
    for (id, mesh) in ids {
        let obj = scene.arena.get_mut(id).expect("just found");
        match &mut obj.kind {
            ObjectKind::Mesh(m) if mesh => {
                let next = pick(&m.material);
                let material = std::mem::replace(&mut m.material, next);
                let materials = m.materials.clone();
                for slot in &mut m.materials {
                    *slot = pick(slot);
                }
                out.push(Swapped::Material(id, material, materials));
            }
            _ => {
                obj.visible = false;
                out.push(Swapped::Hidden(id));
            }
        }
    }
    out
}

fn restore(scene: &mut Scene, swapped: Vec<Swapped>) {
    for s in swapped {
        match s {
            Swapped::Material(id, material, materials) => {
                if let Some(obj) = scene.arena.get_mut(id)
                    && let ObjectKind::Mesh(m) = &mut obj.kind
                {
                    m.material = material;
                    m.materials = materials;
                }
            }
            Swapped::Hidden(id) => {
                if let Some(obj) = scene.arena.get_mut(id) {
                    obj.visible = true;
                }
            }
        }
    }
}
