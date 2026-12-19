//! The recorded errors against the geometry: every simplified surface must
//! lie within its recorded error of the source, and the source within that
//! of it, measured here independently of how the build measured it.

mod common;

use common::{heightfield, open_tube, sphere, to64, torus, Surface};
use threers_math::{Rng, Vector3};
use threers_meshlet::{BuildConfig, MeshInput, MeshletMesh, View};

/// Slack for the recorded error being an `f32` and the positions too.
const ROUNDING: f64 = 1e-6;

/// Checks one cut both ways and returns the largest ratio of a measured
/// distance to the error recorded for it.
///
/// * Random points on every drawn meshlet must be within *that meshlet's*
///   error of the source surface.
/// * Random points on the source, and all of its vertices, must be within
///   the largest error drawn of the cut's surface. (Which meshlet stands
///   for a given source point is the build's private business, so the bound
///   that can be checked from outside is the cut's largest.)
fn check_cut(
    positions: &[[f32; 3]],
    source: &Surface,
    built: &MeshletMesh,
    cut: &[u32],
    rng: &mut Rng,
    context: &str,
) -> f64 {
    let mut worst_ratio = 0.0f64;
    let mut largest = 0.0f64;
    for &m in cut {
        let meshlet = &built.meshlets[m as usize];
        let error = meshlet.error as f64;
        largest = largest.max(error);
        if meshlet.lod == 0 {
            // Source triangles; nothing to measure.
            continue;
        }
        let surface = Surface::new(positions, &built.indices(&[m]));
        for t in 0..surface.triangles().len() {
            for _ in 0..2 {
                let d = source.distance(surface.sample(t, rng));
                assert!(
                    d <= error + ROUNDING,
                    "{context}: a level-{} meshlet is {d} from the source, recorded {error}",
                    meshlet.lod
                );
                worst_ratio = worst_ratio.max(d / error);
            }
        }
    }
    let surface = Surface::new(positions, &built.indices(cut));
    let count = source.triangles().len();
    let mut check = |p: [f64; 3]| {
        let d = surface.distance(p);
        assert!(
            d <= largest + ROUNDING,
            "{context}: the source is {d} from the cut, largest error drawn {largest}"
        );
        if largest > 0.0 {
            worst_ratio = worst_ratio.max(d / largest);
        }
    };
    for p in positions {
        check(to64(*p));
    }
    for _ in 0..800 {
        check(source.sample(rng.below(count), rng));
    }
    worst_ratio
}

#[test]
fn simplified_surfaces_stay_within_their_recorded_error() {
    let mut rng = Rng::new(2024);
    // About two thousand triangles each: every distance below is found by
    // going through all of them.
    for mesh in [
        sphere(24, 40),
        torus(40, 24, 1.0, 0.4),
        heightfield(32, 17),
        open_tube(40, 24),
    ] {
        let built = MeshletMesh::build(
            &MeshInput::new(&mesh.positions, &mesh.indices),
            &BuildConfig::default(),
        )
        .unwrap();
        let source = Surface::new(&mesh.positions, &mesh.indices);
        let mut worst = 0.0f64;
        // Every level on its own: the cut an orthographic view makes at a
        // threshold equal to each level's largest error.
        let mut errors: Vec<f32> = built.meshlets.iter().map(|m| m.error).collect();
        errors.sort_by(f32::total_cmp);
        errors.dedup();
        for (i, e) in errors
            .iter()
            .enumerate()
            .skip(1)
            .step_by(errors.len().div_ceil(5))
        {
            let cut = built.select(&View::orthographic(Vector3::ZERO, 1.0, 1.0, *e));
            worst = worst.max(check_cut(
                &mesh.positions,
                &source,
                &built,
                &cut,
                &mut rng,
                &format!("{} error step {i}", mesh.name),
            ));
        }
        // And cuts that mix levels, from eyes near the surface.
        for (i, threshold) in [2.0f32, 12.0, 60.0].into_iter().enumerate() {
            let eye = rng.on_sphere() * 1.6;
            let cut = built.select(&View::perspective(eye, 1.0, 1080.0, 0.01, threshold));
            worst = worst.max(check_cut(
                &mesh.positions,
                &source,
                &built,
                &cut,
                &mut rng,
                &format!("{} view {i}", mesh.name),
            ));
        }
        // The errors are bounds, but not idle ones: somewhere the surface
        // really is most of the way to what was recorded.
        assert!(
            worst > 0.5,
            "{}: the largest measured distance is only {worst} of its recorded error",
            mesh.name
        );
        eprintln!(
            "{}: largest measured distance is {worst:.3} of the error recorded for it",
            mesh.name
        );
    }
}

/// A flat plate costs nothing to simplify, and the build must find that
/// out: every level's error is zero (to rounding), so a view with no
/// tolerance at all still draws the plate with its fewest triangles.
#[test]
fn a_flat_plate_simplifies_at_no_error() {
    let n = 24;
    let mut positions = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            positions.push([i as f32, 0.0, j as f32]);
        }
    }
    let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
    let mut indices = Vec::new();
    for j in 0..n {
        for i in 0..n {
            indices.extend_from_slice(&[at(i, j), at(i, j + 1), at(i + 1, j)]);
            indices.extend_from_slice(&[at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }
    let built = MeshletMesh::build(
        &MeshInput::new(&positions, &indices),
        &BuildConfig::default(),
    )
    .unwrap();
    assert!(built.stats.levels >= 3);
    for m in &built.meshlets {
        assert!(
            m.error <= 1e-6,
            "a flat plate recorded an error of {}",
            m.error
        );
    }
    let cut = built.select(&View::perspective(
        Vector3::new(12.0, 3.0, 12.0),
        1.0,
        1080.0,
        0.01,
        1e-3,
    ));
    let drawn = built.indices(&cut).len() / 3;
    assert!(
        drawn < indices.len() / 3 / 8,
        "{drawn} triangles drawn of {}",
        indices.len() / 3
    );
    // Still the same plate: same area, all facing up.
    let mut area = 0.0f64;
    for t in built.indices(&cut).as_chunks::<3>().0 {
        let [a, b, c] = [
            to64(positions[t[0] as usize]),
            to64(positions[t[1] as usize]),
            to64(positions[t[2] as usize]),
        ];
        let up = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
        assert!(up > 0.0, "a triangle of the plate faces down");
        area += 0.5 * up;
    }
    assert!((area - (n * n) as f64).abs() < 1e-6, "area {area}");
}
