# threers-meshlet

Meshlets and a cluster LOD hierarchy for threers: virtual geometry built on
the CPU, and the cut of it a view needs.

A mesh is cut into meshlets of at most 64 vertices and 124 triangles, each
with a bounding sphere and a cone of normals. Neighbouring meshlets are then
grouped, each group simplified with its rim held still, and the result cut
into meshlets again, level after level, until one is left. Every meshlet
records how far it is from the source surface and how far its coarser
replacement is, so that a view can pick, meshlet by meshlet and with no
traversal, a set that covers the surface exactly once with no cracks.

```rust
use threers_math::Vector3;
use threers_meshlet::{BuildConfig, MeshInput, MeshletMesh, View};

// A bumpy 48 × 48 grid: 4608 triangles.
let n = 48u32;
let mut positions = Vec::new();
let mut indices = Vec::new();
for j in 0..=n {
    for i in 0..=n {
        let (x, z) = (i as f32 / n as f32, j as f32 / n as f32);
        positions.push([x, 0.05 * (9.0 * x).sin() * (7.0 * z).cos(), z]);
    }
}
for j in 0..n {
    for i in 0..n {
        let a = j * (n + 1) + i;
        indices.extend_from_slice(&[a, a + n + 1, a + 1, a + 1, a + n + 1, a + n + 2]);
    }
}

let mesh = MeshletMesh::build(&MeshInput::new(&positions, &indices), &BuildConfig::default())?;
assert!(mesh.meshlets.iter().all(|m| m.vertex_count <= 64 && m.triangle_count <= 124));

// From a metre away, tolerating one pixel of error on a 1080-pixel-high
// viewport with a 60° field of view; then from a hundred metres.
let near = View::perspective(Vector3::new(0.5, 1.0, 0.5), 60f32.to_radians(), 1080.0, 0.1, 1.0);
let far = View::perspective(Vector3::new(0.5, 100.0, 0.5), 60f32.to_radians(), 1080.0, 0.1, 1.0);
let triangles = |view: &View| mesh.indices(&mesh.select(view)).len() / 3;
assert!(triangles(&far) < triangles(&near));
assert!(triangles(&near) <= indices.len() / 3);

// The same test, one meshlet at a time — what a compute shader would run
// over `mesh.meshlet_words()`.
let drawn: Vec<u32> = (0..mesh.meshlets.len() as u32).filter(|&i| near.draws(&mesh.meshlets[i as usize])).collect();
assert_eq!(drawn, mesh.select(&near));
# Ok::<(), threers_meshlet::BuildError>(())
```

The errors are distances between surfaces in world units, measured against
the source mesh by sampling both ways (not the simplifier's quadric
estimate), and never decrease from a meshlet to its replacement.
`MeshletMesh` holds flat arrays ready for upload: 112-byte `Meshlet` records
of `f32` and `u32`, per-meshlet vertex positions and attributes, and one byte
per micro-index.

## Example

`cargo run --release -p threers-meshlet --example terrain_lod` shows how much of a terrain is drawn as the camera climbs, and with `-- cut.obj` writes the result out.
