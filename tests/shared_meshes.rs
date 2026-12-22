//! Renderers on one device share a geometry's upload.
//!
//! Each `Renderer` kept a mesh cache of its own, so a scene drawn by several
//! renderers at once (the scene's, a bloom's glow and mask, a pipeline
//! warm-up) uploaded every new mesh once per renderer (issue #8). The first
//! upload now serves the rest, and what a renderer does to its mesh — an index
//! swap, a buffer handed back to its pool for reuse — leaves the others'
//! drawing as it was.

use std::sync::Arc;

use threers::{
    BufferAttribute, BufferGeometry, Color, Material, Mesh, Object3D, ObjectId, ObjectKind,
    PerspectiveCamera, Renderer, Scene, Vector3,
};

const W: u32 = 32;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Gpu {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
}

fn gpu() -> Option<Gpu> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::default(),
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("shared meshes test device"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(Gpu {
        device: Arc::new(device),
        queue: Arc::new(queue),
    })
}

/// A renderer and the target it draws into.
struct Rig {
    renderer: Renderer,
    target: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Rig {
    fn new(gpu: &Gpu) -> Rig {
        // Lazy: only the pipelines a frame uses are built. An eager renderer
        // compiles the whole catalogue, about a minute apiece on CI's software
        // Vulkan, and these tests make many: eager, the file took 9.5 minutes,
        // and the runner was lost partway through it twice.
        let renderer = Renderer::new_lazy(gpu.device.clone(), gpu.queue.clone(), FORMAT, W, W);
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("target"),
            size: wgpu::Extent3d {
                width: W,
                height: W,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        Rig {
            renderer,
            target,
            view,
        }
    }

    fn render(&mut self, scene: &mut Scene) {
        let mut cam = PerspectiveCamera::new(60.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 8.0);
        cam.look_at(Vector3::ZERO);
        scene.update_world();
        self.renderer.render(scene, &cam, &self.view, false);
    }

    /// Render `scene` and read back each pixel's red.
    fn red(&mut self, gpu: &Gpu, scene: &mut Scene) -> Vec<u8> {
        self.render(scene);
        let bpr = 256u32;
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (bpr * W) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(W),
                },
            },
            wgpu::Extent3d {
                width: W,
                height: W,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(enc.finish()));
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let bytes = buf.slice(..).get_mapped_range().expect("mapped").to_vec();
        (0..W * W)
            .map(|i| bytes[((i / W) * bpr + (i % W) * 4) as usize])
            .collect()
    }
}

/// A 6×6 square at `offset` along x, as two triangles: below the diagonal
/// (y < x) and above it.
fn square(offset: f32) -> BufferGeometry {
    let mut g = BufferGeometry::new();
    let p = [-3.0, -3.0, 3.0, -3.0, 3.0, 3.0, -3.0, 3.0];
    let pos: Vec<f32> = p
        .chunks(2)
        .flat_map(|c| [c[0] + offset, c[1], 0.0])
        .collect();
    g.set_attribute("position", BufferAttribute::new(pos, 3));
    g.set_attribute("normal", BufferAttribute::new([0.0, 0.0, 1.0].repeat(4), 3));
    g.set_index(vec![0, 1, 2, 0, 2, 3]);
    g
}

fn white(geometry: Arc<BufferGeometry>) -> Object3D {
    let mut m = Mesh::new(BufferGeometry::new(), Material::Basic(Default::default()));
    m.geometry = geometry;
    Object3D::mesh(m)
}

fn scene_of(geometry: Arc<BufferGeometry>) -> (Scene, ObjectId) {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x000000);
    let id = scene.add(white(geometry));
    (scene, id)
}

/// The pixels each half of `square(0.0)` covers, and one outside it.
const BELOW: usize = (23 * W + 23) as usize;
const ABOVE: usize = (9 * W + 9) as usize;
const OUTSIDE: usize = 0;

#[test]
fn renderers_on_one_device_share_a_geometry_upload() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let (mut a, mut b) = (Rig::new(&gpu), Rig::new(&gpu));
    let g = Arc::new(square(0.0));
    let other = Arc::new(square(0.0));
    let mut edited = (*g).clone();
    edited.set_attribute("position", BufferAttribute::new(vec![0.0; 12], 3));
    let edited = Arc::new(edited);
    let mut writable = square(0.0);
    writable.gpu_writable = true;
    let writable = Arc::new(writable);

    let mut scene = Scene::new();
    for geom in [&g, &other, &edited, &writable] {
        scene.add(white(geom.clone()));
    }
    a.render(&mut scene);
    b.render(&mut scene);

    let (ra, rb) = (&a.renderer, &b.renderer);
    assert!(ra.vertex_buffer(&g).is_some());
    assert_eq!(ra.vertex_buffer(&g), rb.vertex_buffer(&g), "uploaded twice");
    assert_ne!(
        ra.vertex_buffer(&g),
        rb.vertex_buffer(&other),
        "another geometry"
    );
    assert_ne!(
        ra.vertex_buffer(&g),
        rb.vertex_buffer(&edited),
        "an edited clone"
    );
    // A compute pass may write it, for one renderer.
    assert_ne!(
        ra.vertex_buffer(&writable),
        rb.vertex_buffer(&writable),
        "a gpu_writable geometry"
    );
}

/// One renderer gives a shared mesh back to its pool while another still
/// draws it: the next upload of its size must not write into it.
#[test]
fn recycling_a_shared_mesh_leaves_the_other_renderer_drawing_it() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let (mut a, mut b) = (Rig::new(&gpu), Rig::new(&gpu));
    let g = Arc::new(square(0.0));
    let (mut scene, _) = scene_of(g.clone());
    a.render(&mut scene);
    b.render(&mut scene);

    a.renderer.recycle_geometry(&g);
    // The same size, out of view: what the pool would serve.
    let (mut away, _) = scene_of(Arc::new(square(100.0)));
    a.render(&mut away);

    let px = b.red(&gpu, &mut scene);
    assert_eq!((px[BELOW], px[ABOVE], px[OUTSIDE]), (255, 255, 0));
}

/// An index swap on one renderer, where the mesh is shared, is the next
/// version for every renderer, and the old index and vertices stay out of
/// either pool while anything draws with them.
#[test]
fn an_index_swap_on_a_shared_mesh_draws_right_on_every_renderer() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let (mut a, mut b) = (Rig::new(&gpu), Rig::new(&gpu));
    let (mut scene, id) = scene_of(Arc::new(square(0.0)));
    assert_eq!(a.red(&gpu, &mut scene)[ABOVE], 255);
    assert_eq!(b.red(&gpu, &mut scene)[ABOVE], 255);

    // Only the triangle below the diagonal.
    let Some(ObjectKind::Mesh(m)) = scene.get_mut(id).map(|o| &mut o.kind) else {
        panic!("not a mesh");
    };
    Arc::get_mut(&mut m.geometry)
        .expect("held by the scene alone")
        .swap_index(vec![0, 1, 2]);
    let swapped = m.geometry.clone();

    let pa = a.red(&gpu, &mut scene);
    let pb = b.red(&gpu, &mut scene);
    assert_eq!(
        a.renderer.vertex_buffer(&swapped),
        b.renderer.vertex_buffer(&swapped)
    );
    for (who, px) in [("a", &pa), ("b", &pb)] {
        assert_eq!(
            (px[BELOW], px[ABOVE]),
            (255, 0),
            "renderer {who} after the swap"
        );
    }

    // Uploads of the same size on both, which a pooled buffer would serve:
    // one geometry each, or the second would find the first's.
    for rig in [&mut a, &mut b] {
        let (mut away, _) = scene_of(Arc::new(square(100.0)));
        rig.render(&mut away);
    }
    for (who, rig) in [("a", &mut a), ("b", &mut b)] {
        let px = rig.red(&gpu, &mut scene);
        assert_eq!(
            (px[BELOW], px[ABOVE], px[OUTSIDE]),
            (255, 0, 0),
            "renderer {who} after another upload"
        );
    }
}

/// A mesh rebuilt every frame and drawn by two renderers: the one that lets
/// each old version go last is not the one that uploads the next, so a pool of
/// each renderer's own never served an upload. The device's one does.
#[test]
fn a_mesh_rebuilt_every_frame_reuses_buffers_across_renderers() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let (mut a, mut b) = (Rig::new(&gpu), Rig::new(&gpu));
    let (_, served) = a.renderer.buffer_pool_stats();
    let (mut scene, id) = scene_of(Arc::new(square(0.0)));
    for frame in 0..6 {
        // Moving water: the same geometry, its vertices written anew.
        let Some(ObjectKind::Mesh(m)) = scene.get_mut(id).map(|o| &mut o.kind) else {
            panic!("not a mesh");
        };
        let moved = square(frame as f32 * 0.01);
        Arc::get_mut(&mut m.geometry)
            .expect("held by the scene alone")
            .set_attribute("position", moved.get_attribute("position").unwrap().clone());
        a.render(&mut scene);
        b.render(&mut scene);
    }
    let (_, now) = a.renderer.buffer_pool_stats();
    assert_eq!(
        b.renderer.buffer_pool_stats().1,
        now,
        "one pool for the device"
    );
    assert!(
        now - served >= 4,
        "only {} uploads served by the pool",
        now - served
    );
}

/// With sharing off a renderer uploads for itself; the device-wide byte count
/// counts a shared mesh once however many renderers draw it.
#[test]
fn sharing_can_be_turned_off_and_shared_bytes_count_once() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let (mut a, mut b, mut own) = (Rig::new(&gpu), Rig::new(&gpu), Rig::new(&gpu));
    own.renderer.set_share_geometry(false);
    assert!(a.renderer.share_geometry() && !own.renderer.share_geometry());
    let g = Arc::new(square(0.0));
    let (mut scene, _) = scene_of(g.clone());
    for rig in [&mut a, &mut b, &mut own] {
        rig.render(&mut scene);
    }
    assert_eq!(a.renderer.vertex_buffer(&g), b.renderer.vertex_buffer(&g));
    assert_ne!(a.renderer.vertex_buffer(&g), own.renderer.vertex_buffer(&g));

    let bytes = a.renderer.cached_geometry_bytes();
    assert!(bytes > 0);
    assert_eq!(b.renderer.cached_geometry_bytes(), bytes);
    assert_eq!(
        a.renderer.device_geometry_bytes(),
        bytes,
        "counted per renderer"
    );
}

/// Morph targets are shared too, and draw the same on every renderer as on
/// one that uploads its own.
#[test]
fn shared_morph_targets_draw_as_a_renderer_s_own() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut g = square(0.0);
    let moved: Vec<f32> = square(2.0).get_attribute("position").unwrap().array.clone();
    g.set_morph_attribute("position", vec![BufferAttribute::new(moved, 3)]);
    let (mut scene, id) = scene_of(Arc::new(g));
    let Some(ObjectKind::Mesh(m)) = scene.get_mut(id).map(|o| &mut o.kind) else {
        panic!("not a mesh");
    };
    m.morph_influences = vec![1.0];

    let (mut a, mut b, mut own) = (Rig::new(&gpu), Rig::new(&gpu), Rig::new(&gpu));
    own.renderer.set_share_geometry(false);
    let pa = a.red(&gpu, &mut scene);
    let pb = b.red(&gpu, &mut scene);
    let po = own.red(&gpu, &mut scene);
    assert_eq!(pa, po, "the first renderer");
    assert_eq!(pb, po, "the renderer that found it shared");

    let (mut still, _) = scene_of(Arc::new(square(0.0)));
    assert_ne!(own.red(&gpu, &mut still), po, "the morph moved nothing");
}

/// The store holds a device only while one of its renderers lives: with
/// them all gone, the device goes too. (wgpu keeps a lost-callback until the
/// device is freed, so its going says when.)
#[test]
fn a_device_goes_with_its_last_renderer() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let token = Arc::new(());
    let alive = Arc::downgrade(&token);
    gpu.device.set_device_lost_callback(move |_, _| {
        let _ = &token;
    });
    {
        let (mut a, mut b) = (Rig::new(&gpu), Rig::new(&gpu));
        let (mut scene, _) = scene_of(Arc::new(square(0.0)));
        a.render(&mut scene);
        b.render(&mut scene);
        // A geometry let go of, so the pool holds buffers on the device.
        a.renderer.set_cache_retention(0);
        b.renderer.set_cache_retention(0);
        let (mut empty, _) = scene_of(Arc::new(square(100.0)));
        a.render(&mut empty);
        b.render(&mut empty);
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    drop(gpu);
    assert!(
        alive.upgrade().is_none(),
        "the device outlived its renderers"
    );
}

/// Two threads upload the same geometry at once, both renderers alive
/// throughout: one upload is kept, and both draw with it.
#[test]
fn renderers_on_two_threads_keep_one_upload() {
    let Some(gpu) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    for _ in 0..8 {
        let g = Arc::new(square(0.0));
        let barrier = std::sync::Barrier::new(2);
        let buffers: Vec<wgpu::Buffer> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..2)
                .map(|_| {
                    let (g, gpu, barrier) = (g.clone(), &gpu, &barrier);
                    s.spawn(move || {
                        let mut rig = Rig::new(gpu);
                        let (mut scene, _) = scene_of(g.clone());
                        barrier.wait();
                        rig.render(&mut scene);
                        let buffer = rig.renderer.vertex_buffer(&g).expect("uploaded").clone();
                        // Both still hold their upload, or the second to finish
                        // rightly finds the first's gone and keeps its own.
                        barrier.wait();
                        buffer
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(buffers[0], buffers[1]);
    }
}

/// Devices of two `wgpu::Instance`s can compare equal (wgpu-core numbers each
/// instance's ids from one): each must still keep its own uploads.
#[test]
fn devices_of_two_instances_never_share() {
    let (Some(one), Some(two)) = (gpu(), gpu()) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let (mut a, mut b) = (Rig::new(&one), Rig::new(&two));
    let (mut scene, _) = scene_of(Arc::new(square(0.0)));
    let pa = a.red(&one, &mut scene);
    let pb = b.red(&two, &mut scene);
    assert_eq!((pa[BELOW], pa[ABOVE], pa[OUTSIDE]), (255, 255, 0));
    assert_eq!(pa, pb);
}
