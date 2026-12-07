//! Removing a mesh frees it: the arena drops the object, and the renderer drops
//! the GPU buffers of a geometry nothing draws any more.
//!
//! Before this, `WebScene::remove` only detached the node, so the object and its
//! `Arc<BufferGeometry>` lived for the life of the page, and the renderer's
//! geometry cache — keyed by the `Arc`'s address — never let go of a vertex
//! buffer. An app streaming map tiles in and out grew GPU memory without bound.

use std::sync::Arc;

use threers::{BoxGeometry, Material, Mesh, Object3D, PerspectiveCamera, Renderer, Scene, Vector3};

const W: u32 = 32;

struct Rig {
    renderer: Renderer,
    view: wgpu::TextureView,
    _target: wgpu::Texture,
}

impl Rig {
    fn new() -> Option<Rig> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("eviction test device"),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .ok()?;
        let (device, queue) = (Arc::new(device), Arc::new(queue));
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut renderer = Renderer::new(device.clone(), queue, format, W, W);
        // Retention 0: what the last render did not draw is dropped at once, so
        // these can check the very next frame. The default keeps an undrawn
        // geometry for `DEFAULT_CACHE_RETENTION` renders first.
        renderer.set_cache_retention(0);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("target"),
            size: wgpu::Extent3d {
                width: W,
                height: W,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        Some(Rig {
            renderer,
            view,
            _target: target,
        })
    }

    fn render(&mut self, scene: &mut Scene) {
        let mut cam = PerspectiveCamera::new(60.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 8.0);
        cam.look_at(Vector3::ZERO);
        self.renderer.render(scene, &cam, &self.view, false);
    }
}

fn cube(x: f32) -> Object3D {
    let mut o = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Basic(Default::default()),
    ));
    o.position = Vector3::new(x, 0.0, 0.0);
    o
}

#[test]
fn removed_meshes_release_their_gpu_geometry() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut scene = Scene::new();
    let a = scene.add(cube(-1.5));
    let _b = scene.add(cube(1.5));
    rig.render(&mut scene);
    assert_eq!(rig.renderer.cached_geometry_count(), 2);
    let objects = scene.arena.nodes.len();

    assert_eq!(scene.arena.remove_subtree(a), 1);
    assert_eq!(
        scene.arena.nodes.len(),
        objects - 1,
        "the object stayed in the arena"
    );
    assert!(scene.arena.get(a).is_none());
    rig.render(&mut scene);
    assert_eq!(
        rig.renderer.cached_geometry_count(),
        1,
        "the removed mesh's GPU geometry was kept"
    );

    // Streaming: add and remove many times; the cache stays at what is live.
    for i in 0..50 {
        let id = scene.add(cube(i as f32 * 0.01));
        rig.render(&mut scene);
        scene.arena.remove_subtree(id);
    }
    rig.render(&mut scene);
    assert_eq!(rig.renderer.cached_geometry_count(), 1);
}

#[test]
fn geometry_still_held_elsewhere_is_kept() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut scene = Scene::new();
    let geom = Arc::new(BoxGeometry::new(1.0, 1.0, 1.0));
    let mut a = Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Basic(Default::default()),
    );
    a.geometry = geom.clone();
    let mut b = Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Basic(Default::default()),
    );
    b.geometry = geom.clone();
    let ia = scene.add(Object3D::mesh(a));
    let _ib = scene.add(Object3D::mesh(b));
    rig.render(&mut scene);
    assert_eq!(
        rig.renderer.cached_geometry_count(),
        1,
        "one shared geometry, one upload"
    );
    scene.arena.remove_subtree(ia);
    rig.render(&mut scene);
    assert_eq!(
        rig.renderer.cached_geometry_count(),
        1,
        "a geometry another mesh draws was dropped"
    );
    drop(geom);
}

#[test]
fn remove_subtree_takes_the_descendants() {
    let mut scene = Scene::new();
    let parent = scene.add(Object3D::group());
    let child = scene.add_to(parent, cube(0.0));
    let grandchild = scene.add_to(child, cube(1.0));
    let before = scene.arena.nodes.len();
    assert_eq!(scene.arena.remove_subtree(parent), 3);
    assert_eq!(scene.arena.nodes.len(), before - 3);
    assert!(scene.arena.get(child).is_none() && scene.arena.get(grandchild).is_none());
    // the root lost the child id
    let root = scene.root;
    assert!(!scene.arena.get(root).unwrap().children.contains(&parent));
}

/// The upload budget spreads new meshes over renders: past it, a new mesh waits
/// for a later render, the first new one of a render always goes, and meshes
/// already uploaded are never held back.
#[test]
fn upload_budget_spreads_new_meshes_over_renders() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    rig.renderer.set_cache_retention(u64::MAX);
    let mut scene = Scene::new();
    scene.add(cube(0.0));
    rig.render(&mut scene);
    assert_eq!(rig.renderer.cached_geometry_count(), 1);

    // One byte: every render uploads exactly its first new mesh.
    rig.renderer.set_upload_budget(Some(1));
    assert_eq!(rig.renderer.upload_budget(), Some(1));
    for i in 0..4 {
        scene.add(cube(i as f32 * 0.1));
    }
    rig.render(&mut scene);
    assert_eq!(rig.renderer.cached_geometry_count(), 2);
    assert_eq!(rig.renderer.deferred_uploads(), 3);
    let mut renders = 1;
    while rig.renderer.deferred_uploads() > 0 {
        rig.render(&mut scene);
        renders += 1;
        assert!(renders < 10, "uploads never finished");
    }
    assert_eq!(rig.renderer.cached_geometry_count(), 5);
    assert_eq!(renders, 4);

    rig.renderer.set_upload_budget(None);
    assert_eq!(rig.renderer.upload_budget(), None);
}

/// `compile` uploads a scene's geometry, in view or not, without a budget.
#[test]
fn compile_uploads_what_is_out_of_view() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    rig.renderer.set_cache_retention(u64::MAX);
    rig.renderer.set_upload_budget(Some(1));
    let mut scene = Scene::new();
    scene.add(cube(0.0));
    scene.add(cube(500.0)); // far outside the frustum
    let mut cam = PerspectiveCamera::new(60.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 0.0, 8.0);
    cam.look_at(Vector3::ZERO);
    rig.renderer.compile(&mut scene, &cam);
    assert_eq!(rig.renderer.cached_geometry_count(), 2);
    assert_eq!(
        rig.renderer.upload_budget(),
        Some(1),
        "compile left the budget lifted"
    );
}

/// `release_geometry` drops the GPU buffers at once; drawn again, it re-uploads.
#[test]
fn released_geometry_is_uploaded_again_when_drawn() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    rig.renderer.set_cache_retention(u64::MAX);
    let mut scene = Scene::new();
    let geom = Arc::new(BoxGeometry::new(1.0, 1.0, 1.0));
    let mut m = Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Basic(Default::default()),
    );
    m.geometry = geom.clone();
    scene.add(Object3D::mesh(m));
    rig.render(&mut scene);
    assert_eq!(rig.renderer.cached_geometry_count(), 1);
    rig.renderer.release_geometry(&geom);
    assert_eq!(rig.renderer.cached_geometry_count(), 0);
    rig.render(&mut scene);
    assert_eq!(rig.renderer.cached_geometry_count(), 1);
}

/// Under a budget, a higher `upload_priority` goes first, then what is in
/// view, then scene order.
#[test]
fn budgeted_uploads_go_by_priority_then_view() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    rig.renderer.set_cache_retention(u64::MAX);
    rig.renderer.set_upload_budget(Some(1));
    let mut scene = Scene::new();
    // scene order: out of view, in view, out of view with priority
    let behind = scene.add(cube(500.0));
    let front = scene.add(cube(0.0));
    let mut urgent = cube(-500.0);
    urgent.upload_priority = 5;
    let urgent = scene.add(urgent);
    let geom = |scene: &Scene, id| match &scene.arena.get(id).unwrap().kind {
        threers::ObjectKind::Mesh(m) => m.geometry.clone(),
        _ => unreachable!(),
    };
    let (g_behind, g_front, g_urgent) = (
        geom(&scene, behind),
        geom(&scene, front),
        geom(&scene, urgent),
    );

    rig.render(&mut scene);
    assert!(
        rig.renderer.vertex_buffer(&g_urgent).is_some(),
        "priority first"
    );
    assert!(rig.renderer.vertex_buffer(&g_front).is_none());
    rig.render(&mut scene);
    assert!(
        rig.renderer.vertex_buffer(&g_front).is_some(),
        "then what is in view"
    );
    assert!(rig.renderer.vertex_buffer(&g_behind).is_none());
    rig.render(&mut scene);
    assert!(rig.renderer.vertex_buffer(&g_behind).is_some());
    assert_eq!(rig.renderer.deferred_uploads(), 0);
}

/// A replaced geometry's buffers serve the next upload of about their size,
/// and a pool of 0 bytes keeps nothing.
#[test]
fn recycled_buffers_serve_the_next_upload() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    rig.renderer.set_cache_retention(u64::MAX);
    let mut scene = Scene::new();
    let first = scene.add(cube(0.0));
    rig.render(&mut scene);
    let old = match &scene.arena.get(first).unwrap().kind {
        threers::ObjectKind::Mesh(m) => m.geometry.clone(),
        _ => unreachable!(),
    };
    scene.arena.remove_subtree(first);
    rig.renderer.recycle_geometry(&old);
    assert!(rig.renderer.buffer_pool_stats().0 > 0, "nothing pooled");
    // the same size again: served from the pool
    scene.add(cube(0.0));
    rig.render(&mut scene);
    let (bytes, reused) = rig.renderer.buffer_pool_stats();
    assert_eq!(reused, 2, "vertex and index buffers reused");
    assert_eq!(bytes, 0);
    assert_eq!(rig.renderer.cached_geometry_count(), 1);

    rig.renderer.set_buffer_pool_bytes(0);
    let g = scene.add(cube(0.0));
    rig.render(&mut scene);
    let gg = match &scene.arena.get(g).unwrap().kind {
        threers::ObjectKind::Mesh(m) => m.geometry.clone(),
        _ => unreachable!(),
    };
    rig.renderer.recycle_geometry(&gg);
    assert_eq!(rig.renderer.buffer_pool_stats().0, 0);
}
