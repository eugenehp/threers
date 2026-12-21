//! What is left to draw of a city of 10,000 buildings from a street corner: the
//! frustum, then occlusion by the nearest buildings, then levels of detail,
//! then instanced batches.
//!
//! cargo run --release -p threers-cull --example city

use std::time::Instant;
use threers_cull::{
    build_batches, Blend, DepthBuffer, DrawItem, HzbPyramid, LodCamera, LodChoice, LodTable,
    SceneBvh,
};
use threers_math::{Box3, Frustum, Matrix4, Rng, Sphere, Vector3};

const BLOCKS: i32 = 100;
const SPACING: f32 = 20.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Towers of 8 to 60 units on a grid of streets.
    let mut rng = Rng::new(1);
    let mut city = Vec::new();
    for i in 0..BLOCKS * BLOCKS {
        let at = |n: i32| (n - BLOCKS / 2) as f32 * SPACING + SPACING / 2.0;
        let (x, z) = (at(i % BLOCKS), at(i / BLOCKS));
        let height = rng.range(8.0, 60.0);
        city.push(Box3::new(
            Vector3::new(x - 7.0, 0.0, z - 7.0),
            Vector3::new(x + 7.0, height, z + 7.0),
        ));
    }

    let eye = Vector3::new(0.0, 1.8, 0.0);
    let view = Matrix4::look_at(eye, Vector3::new(60.0, 4.0, -45.0), Vector3::UP);
    let projection = Matrix4::perspective(1.0, 16.0 / 9.0, 0.1, 2000.0);
    let view_proj = projection.multiply(&view);
    let bvh = SceneBvh::build(&city)?;

    let start = Instant::now();
    let mut in_view = Vec::new();
    bvh.query_frustum(&Frustum::from_projection_matrix(&view_proj), &mut in_view);
    let frustum_time = start.elapsed();

    // The nearest buildings hide the most: draw those, small, and test the rest
    // against them. The depth buffer stands for a screen of 1920 by 1080.
    let start = Instant::now();
    let distance = |b: &Box3| b.center().distance_to(eye);
    in_view.sort_by(|a, b| distance(&city[a.index()]).total_cmp(&distance(&city[b.index()])));
    let mut depth = DepthBuffer::new(320, 180)?;
    for id in in_view.iter().take(60) {
        depth.rasterize_box(&view_proj, &city[id.index()]);
    }
    let pyramid = HzbPyramid::build(&depth, 0);
    let visible: Vec<usize> = in_view
        .iter()
        .map(|id| id.index())
        .filter(|&i| pyramid.box_visible(&view_proj, &city[i]))
        .collect();
    let occlusion_time = start.elapsed();

    let lods = LodTable::new(&[400.0, 120.0], 0.1)?.with_cull_below(4.0)?;
    let camera = LodCamera::from_projection(&projection, eye, 1080.0);
    let mut items = Vec::new();
    for &i in &visible {
        let size = camera.screen_diameter(&Sphere::from_box3(&city[i]));
        let LodChoice::Level(level) = lods.select(size, None) else {
            continue;
        };
        items.push(DrawItem {
            geometry: level,
            material: i as u32 % 3,
            pipeline: 0,
            transform: Matrix4::translation(city[i].center()),
            blend: Blend::Opaque,
        });
    }
    let draws = build_batches(&items, &view)?;

    println!("{:>6} buildings", city.len());
    println!(
        "{:>6} in the frustum        {frustum_time:?}",
        in_view.len()
    );
    println!(
        "{:>6} not behind others     {occlusion_time:?}",
        visible.len()
    );
    println!("{:>6} big enough to draw", items.len());
    println!("{:>6} draw calls:", draws.opaque.len());
    for batch in draws.batches() {
        println!(
            "         level {}, material {}: {} instances, nearest {:.0} units away",
            batch.key.geometry, batch.key.material, batch.instance_count, batch.depth
        );
    }
    Ok(())
}
