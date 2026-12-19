//! The two culling bounds a meshlet carries, against what they claim:
//! a meshlet reported as facing away must have no triangle facing the eye,
//! and a meshlet reported as outside the frustum must have no vertex in it.

mod common;

use common::{standard_meshes, to64, TestMesh};
use std::sync::OnceLock;
use threers_math::{Frustum, Matrix4, Rng, Vector3};
use threers_meshlet::{BuildConfig, MeshInput, MeshletMesh, View};

fn built() -> &'static Vec<(TestMesh, MeshletMesh)> {
    static BUILT: OnceLock<Vec<(TestMesh, MeshletMesh)>> = OnceLock::new();
    BUILT.get_or_init(|| {
        standard_meshes()
            .into_iter()
            .map(|mesh| {
                let input = MeshInput::new(&mesh.positions, &mesh.indices);
                let built = MeshletMesh::build(&input, &BuildConfig::default())
                    .expect("a valid mesh builds");
                (mesh, built)
            })
            .collect()
    })
}

/// `n · (eye − a)` for a triangle: positive when the eye is on the side
/// its counter-clockwise face is turned to.
fn facing(t: [[f64; 3]; 3], eye: [f64; 3]) -> f64 {
    let u = [0, 1, 2].map(|k| t[1][k] - t[0][k]);
    let v = [0, 1, 2].map(|k| t[2][k] - t[0][k]);
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    (0..3).map(|k| n[k] * (eye[k] - t[0][k])).sum::<f64>() / l.max(1e-300)
}

#[test]
fn bounding_spheres_contain_their_meshlets() {
    for (mesh, built) in built() {
        for (i, m) in built.meshlets.iter().enumerate() {
            let sphere = m.bounding_sphere();
            for &v in built.meshlet_vertices(i) {
                let p = mesh.positions[v as usize];
                let d: f64 = (0..3)
                    .map(|k| (p[k] as f64 - m.center[k] as f64).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!(
                    d <= sphere.radius as f64,
                    "{}: a vertex outside its meshlet's sphere",
                    mesh.name
                );
            }
            // And the sphere is a tight one: no bigger than the meshlet's
            // own extent could need (half the diagonal of its bounding box
            // is always enough, times the 2/√3 a regular tetrahedron costs).
            let mut min = [f32::MAX; 3];
            let mut max = [f32::MIN; 3];
            for &v in built.meshlet_vertices(i) {
                for k in 0..3 {
                    min[k] = min[k].min(mesh.positions[v as usize][k]);
                    max[k] = max[k].max(mesh.positions[v as usize][k]);
                }
            }
            let diagonal: f32 = (0..3)
                .map(|k| (max[k] - min[k]).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!(
                sphere.radius <= 0.5 * diagonal * 1.0001 + 1e-6,
                "{}: a loose sphere",
                mesh.name
            );
        }
    }
}

#[test]
fn meshlets_reported_as_facing_away_have_no_triangle_facing_the_eye() {
    let mut rng = Rng::new(41);
    for (mesh, built) in built() {
        let mut culled = 0;
        let mut tested = 0;
        for _ in 0..80 {
            let eye = rng.on_sphere() * (0.2 * 100f32.powf(rng.f32()));
            let eye64 = to64([eye.x, eye.y, eye.z]);
            for (i, m) in built.meshlets.iter().enumerate() {
                tested += 1;
                if !m.faces_away(eye) {
                    continue;
                }
                culled += 1;
                for t in built.meshlet_triangles(i) {
                    let f = facing(t.map(|v| to64(mesh.positions[v as usize])), eye64);
                    // A hair of slack: the cone is stored in f32.
                    assert!(
                        f <= 1e-5,
                        "{}: culled a level-{} meshlet with a triangle facing the eye by {f}",
                        mesh.name,
                        m.lod
                    );
                }
            }
        }
        // The cones must be worth having. From outside a smooth closed
        // shape about half of it faces away; cones cannot catch the
        // meshlets near the silhouette, nor the coarse ones that wrap a
        // large part of the shape, but should catch a fair share. A rough
        // surface has wide cones and gets less out of them.
        eprintln!(
            "{}: {culled} of {tested} meshlet tests culled by cone",
            mesh.name
        );
        let fair = if mesh.closed { tested / 8 } else { 1 };
        assert!(
            culled >= fair,
            "{}: only {culled} of {tested} culled",
            mesh.name
        );
    }
}

/// The same along a direction, for orthographic views.
#[test]
fn facing_away_along_a_direction_is_sound() {
    let mut rng = Rng::new(43);
    let (mesh, built) = &built()[0];
    let mut culled = 0;
    for _ in 0..40 {
        let direction = rng.on_sphere();
        // An eye very far back along the direction sees the same facing.
        for (i, m) in built.meshlets.iter().enumerate() {
            if m.faces_away_along(direction) {
                culled += 1;
                for t in built.meshlet_triangles(i) {
                    let c = t.map(|v| to64(mesh.positions[v as usize]));
                    let towards_eye = [
                        -direction.x as f64,
                        -direction.y as f64,
                        -direction.z as f64,
                    ];
                    let eye = [0, 1, 2].map(|k| c[0][k] + towards_eye[k]);
                    assert!(facing(c, eye) <= 1e-5);
                }
            }
        }
    }
    assert!(culled > 0);
}

#[test]
fn frustum_culling_only_drops_what_is_outside() {
    let mut rng = Rng::new(47);
    for (mesh, built) in built() {
        let mut dropped = 0;
        let mut kept = 0;
        for _ in 0..25 {
            let eye = rng.on_sphere() * rng.range(1.5, 4.0);
            let target = rng.in_sphere() * 0.8;
            let view_matrix = Matrix4::look_at(eye, target, Vector3::UP);
            let projection = Matrix4::perspective(0.6, 1.5, 0.05, 100.0);
            let frustum = Frustum::from_projection_matrix(&projection.multiply(&view_matrix));
            let view = View::perspective(eye, 0.6, 1080.0, 0.05, 2.0);
            let all = built.select(&view);
            let visible = built.select_visible(&view, &frustum, false);
            let both = built.select_visible(&view, &frustum, true);
            // Each stage only ever removes meshlets.
            assert!(visible.iter().all(|m| all.contains(m)));
            assert!(both.iter().all(|m| visible.contains(m)));
            for &m in &all {
                if visible.contains(&m) {
                    kept += 1;
                    if !both.contains(&m) {
                        assert!(built.meshlets[m as usize].faces_away(eye));
                    }
                    continue;
                }
                dropped += 1;
                for &v in built.meshlet_vertices(m as usize) {
                    let p = mesh.positions[v as usize];
                    assert!(
                        !frustum.contains_point(Vector3::new(p[0], p[1], p[2])),
                        "{}: dropped a meshlet with a vertex inside the frustum",
                        mesh.name
                    );
                }
            }
        }
        assert!(
            dropped > 0 && kept > 0,
            "{}: {dropped} dropped, {kept} kept",
            mesh.name
        );
    }
}
