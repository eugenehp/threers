//! Three guards cross a walled yard, round the walls and each other, drawn as a
//! map in the terminal.
//!
//! cargo run -p threers-nav --example guards

use threers_math::Vector3;
use threers_nav::{AgentParams, AgentState, Crowd, NavMesh, NavMeshConfig};

const SIZE: f32 = 24.0;

/// Walls, as (x, z, width, depth).
const WALLS: [(f32, f32, f32, f32); 4] = [
    (0.0, 7.0, 15.0, 1.0),
    (9.0, 16.0, 15.0, 1.0),
    (18.0, 3.0, 1.0, 6.0),
    (4.0, 11.0, 2.0, 2.0),
];

fn v(x: f32, z: f32) -> Vector3 {
    Vector3::new(x, 0.0, z)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The level as triangles: a floor, and the four sides of each wall.
    let mut vertices = vec![v(0.0, 0.0), v(0.0, SIZE), v(SIZE, SIZE), v(SIZE, 0.0)];
    let mut indices = vec![0, 1, 2, 0, 2, 3];
    for (x, z, w, d) in WALLS {
        let corners = [v(x, z), v(x + w, z), v(x + w, z + d), v(x, z + d)];
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            let up = Vector3::new(0.0, 2.5, 0.0);
            let base = vertices.len() as u32;
            vertices.extend([a, b, b + up, a + up]);
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    let mesh = NavMesh::build(&vertices, &indices, &NavMeshConfig::default())?;
    println!(
        "{} triangles became {} polygons, {:.0} square units to walk on\n",
        indices.len() / 3,
        mesh.polygon_count(),
        mesh.area()
    );

    let posts = [
        ('a', v(2.0, 2.0), v(22.0, 22.0)),
        ('b', v(22.0, 22.0), v(2.0, 2.0)),
        ('c', v(2.0, 22.0), v(22.0, 2.0)),
    ];
    let mut crowd = Crowd::new();
    let mut guards = Vec::new();
    for (name, from, to) in posts {
        let path = mesh.path_between(from, to, 0.5)?;
        println!(
            "{name}: {:.1} units by {} turns, {:.1} as the crow flies",
            path.length(),
            path.corners.len() - 2,
            from.distance_to(to)
        );
        let id = crowd.add_agent(&mesh, from, AgentParams::default())?;
        crowd.set_target(&mesh, id, to)?;
        guards.push((name, id, Vec::new()));
    }

    let dt = 1.0 / 30.0;
    let mut closest = f32::INFINITY;
    let mut seconds = 0.0;
    while seconds < 60.0
        && guards
            .iter()
            .any(|(_, id, _)| crowd.agent(*id).map(|a| a.state()) != Some(AgentState::Arrived))
    {
        crowd.update(&mesh, dt);
        seconds += dt;
        let at: Vec<Vector3> = crowd.agents().map(|(_, a)| a.position()).collect();
        for (i, a) in at.iter().enumerate() {
            for b in &at[i + 1..] {
                closest = closest.min(a.distance_to(*b));
            }
        }
        for ((_, _, trail), p) in guards.iter_mut().zip(at) {
            trail.push(p);
        }
    }

    // One character is half a unit across and a whole one down.
    let mut map = vec![vec![' '; SIZE as usize * 2]; SIZE as usize];
    for (row, line) in map.iter_mut().enumerate() {
        for (column, cell) in line.iter_mut().enumerate() {
            let (x, z) = ((column as f32 + 0.5) / 2.0, row as f32 + 0.5);
            let inside = |&(wx, wz, w, d): &(f32, f32, f32, f32)| {
                x > wx && x < wx + w && z > wz && z < wz + d
            };
            if WALLS.iter().any(inside) {
                *cell = '#';
            }
        }
    }
    for (name, _, trail) in &guards {
        for p in trail {
            let column = (p.x * 2.0).clamp(0.0, SIZE * 2.0 - 1.0) as usize;
            map[p.z.clamp(0.0, SIZE - 1.0) as usize][column] = *name;
        }
    }
    let edge = "-".repeat(SIZE as usize * 2);
    println!("\n+{edge}+");
    for line in map {
        println!("|{}|", line.into_iter().collect::<String>());
    }
    println!("+{edge}+");
    println!("\nall there after {seconds:.1} s; no two came nearer than {closest:.2} units");
    Ok(())
}
