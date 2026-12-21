//! A terrain as a hierarchy of meshlets, and what of it is drawn as the camera
//! climbs away. With a file name, the cut seen from 100 units up is written
//! there as an OBJ, to look at in any viewer.
//!
//! cargo run --release -p threers-meshlet --example terrain_lod
//! cargo run --release -p threers-meshlet --example terrain_lod -- cut.obj

use std::fmt::Write;
use std::time::Instant;
use threers_math::{Frustum, Matrix4, Vector3};
use threers_meshlet::{BuildConfig, MeshInput, MeshletMesh, View};

/// Squares along each side, each one unit across.
const N: u32 = 160;

fn height(x: f32, z: f32) -> f32 {
    6.0 * (x * 0.05).sin() * (z * 0.04).cos() + 0.6 * (x * 0.31 + z * 0.17).sin()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut positions, mut indices) = (Vec::new(), Vec::new());
    for j in 0..=N {
        for i in 0..=N {
            let (x, z) = (i as f32, j as f32);
            positions.push([x, height(x, z), z]);
        }
    }
    for j in 0..N {
        for i in 0..N {
            let a = j * (N + 1) + i;
            let b = a + N + 1;
            indices.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }

    let start = Instant::now();
    let mesh = MeshletMesh::build(
        &MeshInput::new(&positions, &indices),
        &BuildConfig::default(),
    )?;
    println!(
        "{} triangles in {} meshlets, {} with {} coarser levels above them, built in {:.1?}\n",
        mesh.stats.source_triangles,
        mesh.stats.leaf_meshlets,
        mesh.meshlets.len(),
        mesh.stats.levels - 1,
        start.elapsed()
    );

    // One pixel of error allowed on a screen 1080 pixels high.
    let fov = 60f32.to_radians();
    let middle = N as f32 / 2.0;
    let ground = Vector3::new(middle, 0.0, middle);
    let view_from = |up: f32| {
        let eye = ground + Vector3::new(0.0, up, up);
        (eye, View::perspective(eye, fov, 1080.0, 0.1, 1.0))
    };
    println!(
        "{:>8} {:>10} {:>10} {:>12}",
        "height", "triangles", "in view", "levels used"
    );
    for up in [10.0, 30.0, 100.0, 300.0, 1000.0, 3000.0] {
        let (eye, view) = view_from(up);
        let cut = mesh.select(&view);
        let look = Matrix4::look_at(eye, ground, Vector3::UP);
        let projection = Matrix4::perspective(fov, 16.0 / 9.0, 0.1, 10_000.0);
        let frustum = Frustum::from_projection_matrix(&projection.multiply(&look));
        let seen = mesh.select_visible(&view, &frustum, true);
        let levels = cut.iter().map(|&i| mesh.meshlets[i as usize].lod);
        let (finest, coarsest) = levels.fold((u32::MAX, 0), |(a, b), l| (a.min(l), b.max(l)));
        println!(
            "{up:>8} {:>10} {:>10} {:>12}",
            mesh.indices(&cut).len() / 3,
            mesh.indices(&seen).len() / 3,
            format!("{finest} to {coarsest}")
        );
    }

    if let Some(path) = std::env::args().nth(1) {
        let cut = mesh.select(&view_from(100.0).1);
        let mut obj = String::new();
        for [x, y, z] in &positions {
            writeln!(obj, "v {x} {y} {z}")?;
        }
        for t in mesh.indices(&cut).chunks(3) {
            writeln!(obj, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1)?;
        }
        std::fs::write(&path, obj)?;
        println!("\nwrote {path}");
    }
    Ok(())
}
