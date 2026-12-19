//! The rasteriser against geometry: for every pixel, whether its centre is
//! inside the triangle and at what depth, solved directly in homogeneous
//! coordinates in double precision — no clipping, no snapping, no edge walk.

mod common;

use common::{apply, m64, random_camera};
use threers_cull::{DepthBuffer, RasterError, MAX_DIMENSION};
use threers_math::{Box3, Matrix4, Rng, Vector3};

/// The depth of the triangle (corners in clip space) at a point of the
/// screen in normalised device coordinates, or `None` where it does not
/// cover the point or is cut away by the near plane.
///
/// A point of the triangle is `Σ λᵢ cᵢ` with every λ ≥ 0. It lands on
/// (nx, ny) when `Σ λᵢ (xᵢ − nx wᵢ) = 0` and `Σ λᵢ (yᵢ − ny wᵢ) = 0`: λ is
/// perpendicular to both coefficient vectors, so it is their cross product,
/// up to a scale whose sign is fixed by requiring w > 0.
fn depth_at(c: &[[f64; 4]; 3], nx: f64, ny: f64) -> Option<f64> {
    let u: [f64; 3] = std::array::from_fn(|i| c[i][0] - nx * c[i][3]);
    let v: [f64; 3] = std::array::from_fn(|i| c[i][1] - ny * c[i][3]);
    let mut l = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let mut w: f64 = (0..3).map(|i| l[i] * c[i][3]).sum();
    if w == 0.0 {
        return None;
    }
    if w < 0.0 {
        l = l.map(|x| -x);
        w = -w;
    }
    if l.iter().any(|&x| x < 0.0) {
        return None;
    }
    let z: f64 = (0..3).map(|i| l[i] * c[i][2]).sum();
    (z >= 0.0).then_some(z / w)
}

#[test]
fn triangles_land_where_geometry_says() {
    let mut rng = Rng::new(21);
    let (w, h) = (48u32, 36u32);
    let (mut inside, mut outside, mut cut_by_near) = (0, 0, 0);
    for _ in 0..1500 {
        let reach = 10.0;
        let (_, view_proj) = random_camera(&mut rng, reach, w as f32 / h as f32);
        let m = m64(&view_proj);
        // Corners anywhere, the far side of the camera included, so that
        // many triangles cross the near plane and the screen's edges.
        let corners: [Vector3; 3] = std::array::from_fn(|_| {
            Vector3::new(
                rng.range(-reach, reach),
                rng.range(-reach, reach),
                rng.range(-reach, reach),
            )
        });
        let clip = corners.map(|p| apply(&m, [p.x as f64, p.y as f64, p.z as f64, 1.0]));
        if clip.iter().any(|c| c[2] < 0.0) && clip.iter().any(|c| c[2] > 0.0) {
            cut_by_near += 1;
        }
        let mut target = DepthBuffer::new(w, h).unwrap();
        target.rasterize_triangle(&view_proj, corners[0], corners[1], corners[2]);

        for y in 0..h {
            for x in 0..w {
                // The pixel's centre and four points a 64th of a pixel
                // around it. Where all five agree the answer does not hang
                // on the 256th of a pixel that corners are snapped by.
                let samples: Vec<Option<f64>> = [
                    (0.0, 0.0),
                    (-1.0, -1.0),
                    (1.0, -1.0),
                    (-1.0, 1.0),
                    (1.0, 1.0),
                ]
                .iter()
                .map(|(dx, dy)| {
                    let px = x as f64 + 0.5 + dx / 64.0;
                    let py = y as f64 + 0.5 + dy / 64.0;
                    depth_at(&clip, px / w as f64 * 2.0 - 1.0, 1.0 - py / h as f64 * 2.0)
                })
                .collect();
                let got = target.get(x, y).unwrap() as f64;
                if samples.iter().all(|s| s.is_some()) {
                    let depths: Vec<f64> = samples.iter().map(|s| s.unwrap().min(1.0)).collect();
                    let spread = depths
                        .iter()
                        .map(|d| (d - depths[0]).abs())
                        .fold(0.0, f64::max);
                    assert!(
                        (got - depths[0]).abs() <= spread + 1e-6,
                        "depth {got}, expected {} at ({x}, {y})",
                        depths[0]
                    );
                    inside += 1;
                } else if samples.iter().all(|s| s.is_none()) {
                    assert_eq!(got, 1.0, "({x}, {y}) is not in the triangle");
                    outside += 1;
                }
            }
        }
    }
    assert!(
        inside > 100_000 && outside > 1_000_000,
        "{inside} inside, {outside} outside"
    );
    assert!(
        cut_by_near > 300,
        "{cut_by_near} triangles crossed the near plane"
    );
}

#[test]
fn a_box_is_drawn_as_its_surface() {
    // Seen head on by an orthographic camera, a box is a rectangle of
    // pixels at the depth of its front face.
    let view = Matrix4::look_at(Vector3::new(0.0, 0.0, 10.0), Vector3::ZERO, Vector3::UP);
    let projection = Matrix4::orthographic(-8.0, 8.0, 6.0, -6.0, 1.0, 21.0);
    let view_proj = projection.multiply(&view);
    let mut target = DepthBuffer::new(160, 120).unwrap();
    // x -2..3 is pixels 60..110; y -1..4 is rows 20..70; the front face at
    // z = 2 is 8 from the eye, (8 - 1) / 20 into the depth range.
    let b = Box3::new(Vector3::new(-2.0, -1.0, -5.0), Vector3::new(3.0, 4.0, 2.0));
    target.rasterize_box(&view_proj, &b);
    for y in 0..120 {
        for x in 0..160 {
            let expected = if (60..110).contains(&x) && (20..70).contains(&y) {
                0.35
            } else {
                1.0
            };
            let got = target.get(x, y).unwrap();
            assert!((got - expected).abs() < 1e-5, "{got} at ({x}, {y})");
        }
    }
    target.clear();
    assert!(target.as_slice().iter().all(|&d| d == 1.0));
    target.rasterize_box(&view_proj, &Box3::empty());
    assert!(target.as_slice().iter().all(|&d| d == 1.0));
}

#[test]
fn indexed_meshes_are_checked_before_anything_is_drawn() {
    let m = Matrix4::orthographic(-1.0, 1.0, 1.0, -1.0, -1.0, 1.0);
    let positions = [
        Vector3::new(-1.0, -1.0, 0.0),
        Vector3::new(1.0, -1.0, 0.0),
        Vector3::new(1.0, 1.0, 0.0),
        Vector3::new(-1.0, 1.0, 0.0),
    ];
    let mut target = DepthBuffer::new(8, 8).unwrap();
    assert_eq!(
        target.rasterize_triangles(&m, &positions, &[0, 1]),
        Err(RasterError::IndexCount { len: 2 })
    );
    assert_eq!(
        target.rasterize_triangles(&m, &positions, &[0, 1, 2, 0, 2, 4]),
        Err(RasterError::IndexOutOfRange {
            index: 4,
            positions: 4
        })
    );
    assert!(
        target.as_slice().iter().all(|&d| d == 1.0),
        "a refused mesh drew"
    );

    // Two triangles that share the diagonal fill the screen, every pixel.
    target
        .rasterize_triangles(&m, &positions, &[0, 1, 2, 0, 2, 3])
        .unwrap();
    assert!(target.as_slice().iter().all(|&d| (d - 0.5).abs() < 1e-6));

    // A corner that is not a number drops its triangle and nothing else.
    let mut target = DepthBuffer::new(8, 8).unwrap();
    target.rasterize_triangle(
        &m,
        positions[0],
        positions[1],
        Vector3::new(f32::NAN, 0.0, 0.0),
    );
    assert!(target.as_slice().iter().all(|&d| d == 1.0));

    for (w, h) in [(0, 4), (4, 0), (MAX_DIMENSION + 1, 4)] {
        assert_eq!(
            DepthBuffer::new(w, h),
            Err(RasterError::BadSize {
                width: w,
                height: h
            })
        );
    }
    assert_eq!(target.get(8, 0), None);
}
