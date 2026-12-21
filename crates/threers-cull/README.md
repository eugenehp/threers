# threers-cull

Visibility for threers: a scene BVH, frustum and software occlusion culling, level-of-detail selection and automatic instancing batches. These are the CPU reference implementations of what a GPU-driven renderer does to decide what to draw; the culling test also ships as a WGSL compute shader (`CULL_SHADER`) that writes indirect draw arguments.

Depth is WebGPU's: 0 at the near plane, 1 at the far plane. The shader is validated with naga but has not been run on a GPU here; `cull_reference` is the same computation on the CPU, and `HzbPyramid::texture_level` gives the pyramid as the mips of the texture the shader reads.

```rust
use threers_cull::{
    build_batches, Blend, DepthBuffer, DrawItem, HzbPyramid, LodCamera, LodChoice, LodTable, SceneBvh,
};
use threers_math::{Box3, Frustum, Matrix4, Sphere, Vector3};

// A camera at the origin looking down -z.
let eye = Vector3::ZERO;
let view = Matrix4::look_at(eye, Vector3::new(0.0, 0.0, -1.0), Vector3::UP);
let projection = Matrix4::perspective(1.0, 16.0 / 9.0, 0.1, 500.0);
let view_proj = projection.multiply(&view);

// Three crates: one in the open, one behind a wall, one behind the camera.
let cube = |x: f32, z: f32| Box3::from_center_and_size(Vector3::new(x, 0.0, z), Vector3::ONE);
let crates = [cube(-12.0, -30.0), cube(3.0, -30.0), cube(0.0, 30.0)];
let bvh = SceneBvh::build(&crates)?;

// 1. The frustum drops the one behind the camera.
let mut in_view = Vec::new();
bvh.query_frustum(&Frustum::from_projection_matrix(&view_proj), &mut in_view);
in_view.sort();
assert_eq!(in_view.iter().map(|id| id.index()).collect::<Vec<_>>(), [0, 1]);

// 2. The wall is drawn into a depth buffer at the screen's resolution, the
//    buffer is reduced to a pyramid that starts at a quarter of it, and the
//    pyramid hides the crate behind the wall.
let wall = Box3::new(Vector3::new(0.0, -5.0, -11.0), Vector3::new(8.0, 5.0, -10.0));
let mut depth = DepthBuffer::new(640, 360)?;
depth.rasterize_box(&view_proj, &wall);
let pyramid = HzbPyramid::build(&depth, 2);
let visible: Vec<_> = in_view
    .into_iter()
    .filter(|id| pyramid.box_visible(&view_proj, &crates[id.index()]))
    .collect();
assert_eq!(visible.iter().map(|id| id.index()).collect::<Vec<_>>(), [0]);

// 3. Thirty-two units away the crate's bounding sphere is some 18 pixels
//    across: level 1 of a table that switches at 200 and 10 pixels and
//    gives up below 2.
let lods = LodTable::new(&[200.0, 10.0], 0.1)?.with_cull_below(2.0)?;
let camera = LodCamera::from_projection(&projection, eye, 360.0);
let size = camera.screen_diameter(&Sphere::from_box3(&crates[0]));
assert!((size - 17.7).abs() < 0.1);
assert_eq!(lods.select(size, None), LodChoice::Level(1));

// 4. Whatever survives is grouped into instanced draws.
let items: Vec<DrawItem> = visible
    .iter()
    .map(|id| DrawItem {
        geometry: 1,
        material: 0,
        pipeline: 0,
        transform: Matrix4::translation(crates[id.index()].center()),
        blend: Blend::Opaque,
    })
    .collect();
let draws = build_batches(&items, &view)?;
assert_eq!(draws.opaque.len(), 1);
assert_eq!(draws.opaque[0].instance_count, 1);
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Example

`cargo run --release -p threers-cull --example city` takes 10,000 buildings down to nine instanced draws.
