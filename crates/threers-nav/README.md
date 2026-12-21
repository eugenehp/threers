# threers-nav

Navigation meshes for [threers](https://github.com/eugenehp/threers): built
from level geometry in the manner of Recast, queried in the manner of Detour,
written from scratch with no dependencies beyond `threers-math`.

```rust
use threers_math::Vector3;
use threers_nav::{AgentParams, AgentState, Crowd, NavMesh, NavMeshConfig};

// A 20 x 20 floor with a wall across the middle and a gap at one end.
// Triangles are wound counter-clockwise seen from their front, as in three.js.
let v = Vector3::new;
let mut vertices = vec![v(0.0, 0.0, 0.0), v(0.0, 0.0, 20.0), v(20.0, 0.0, 20.0), v(20.0, 0.0, 0.0)];
let mut indices = vec![0, 1, 2, 0, 2, 3];
// The wall: its two long faces are enough to block the way.
for z in [9.8, 10.2] {
    let base = vertices.len() as u32;
    vertices.extend([v(0.0, 0.0, z), v(16.0, 0.0, z), v(16.0, 2.0, z), v(0.0, 2.0, z)]);
    indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
}

let config = NavMeshConfig { agent_radius: 0.4, ..NavMeshConfig::default() };
let mesh = NavMesh::build(&vertices, &indices, &config)?;

// The shortest path from one side of the wall to the other goes round its end.
let path = mesh.path_between(v(4.0, 0.0, 4.0), v(4.0, 0.0, 16.0), 0.5)?;
assert!(path.corners.iter().any(|c| c.position.x > 16.0));
// Ideally 28.25: past the corners (16.4, 9.4) and (16.4, 10.6). The grid adds a little.
assert!(path.length() > 28.2 && path.length() < 29.5);

// An agent walks it.
let mut crowd = Crowd::new();
let walker = crowd.add_agent(&mesh, v(4.0, 0.0, 4.0), AgentParams::default())?;
crowd.set_target(&mesh, walker, v(4.0, 0.0, 16.0))?;
for _ in 0..600 {
    crowd.update(&mesh, 1.0 / 30.0);
}
assert_eq!(crowd.agent(walker).unwrap().state(), AgentState::Arrived);
# Ok::<(), Box<dyn std::error::Error>>(())
```

The build rasterizes the triangles into a voxel heightfield, keeps the span
tops an agent can stand on (slope, head room, ledges, low obstacles), pulls
that ground back from walls by the agent's radius, cuts it into regions,
outlines and straightens them, and triangulates the outlines into convex
polygons that know their neighbours. On the mesh there are nearest-point,
A*, funnel string pulling, surface raycasts and random points; off-mesh links
add jumps and ladders to the graph; and `Crowd` steers many agents along
their paths with reciprocal collision avoidance.

## Example

`cargo run -p threers-nav --example guards` sends three guards across a walled yard and draws their tracks in the terminal.
