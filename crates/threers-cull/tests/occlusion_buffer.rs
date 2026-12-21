//! [`OcclusionBuffer`] against ground truth: the same scene drawn at eight times
//! the resolution. Nothing with a pixel there may be called hidden.

use threers_cull::{DepthBuffer, Faces, OcclusionBuffer, RasterError};
use threers_math::{Box3, Matrix4, Quaternion, Rng, Vector3};

const W: u32 = 64;
const H: u32 = 36;

const CORNERS: [u32; 36] = [
    0, 2, 6, 0, 6, 4, 1, 5, 7, 1, 7, 3, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 1, 3, 0, 3, 2, 4, 6,
    7, 4, 7, 5,
];

fn corners(b: &Box3) -> Vec<Vector3> {
    (0..8)
        .map(|i| {
            Vector3::new(
                if i & 1 != 0 { b.max.x } else { b.min.x },
                if i & 2 != 0 { b.max.y } else { b.min.y },
                if i & 4 != 0 { b.max.z } else { b.min.z },
            )
        })
        .collect()
}

fn cube(center: Vector3, half: Vector3) -> Box3 {
    Box3::new(center - half, center + half)
}

fn camera() -> Matrix4 {
    Matrix4::perspective(1.0, W as f32 / H as f32, 0.1, 200.0).multiply(&Matrix4::look_at(
        Vector3::new(0.0, 0.0, 10.0),
        Vector3::ZERO,
        Vector3::UP,
    ))
}

#[test]
fn nothing_with_a_pixel_is_called_hidden() {
    let view_proj = camera();
    let mut rng = Rng::new(7);
    let mut hidden = 0;
    for _ in 0..40 {
        let walls: Vec<Box3> = (0..6)
            .map(|_| {
                let at = Vector3::new(
                    rng.range(-9.0, 9.0),
                    rng.range(-5.0, 5.0),
                    rng.range(-2.0, 5.0),
                );
                cube(
                    at,
                    Vector3::new(
                        rng.range(0.3, 5.0),
                        rng.range(0.3, 4.0),
                        rng.range(0.05, 0.5),
                    ),
                )
            })
            .collect();
        let mut small = OcclusionBuffer::new(W, H).unwrap();
        small.begin(&view_proj);
        let mut large = DepthBuffer::new(W * 8, H * 8).unwrap();
        for wall in &walls {
            small
                .add(&Matrix4::identity(), &corners(wall), &CORNERS, Faces::Both)
                .unwrap();
            large.rasterize_box(&view_proj, wall);
        }
        small.finish();
        for _ in 0..60 {
            let at = Vector3::new(
                rng.range(-14.0, 14.0),
                rng.range(-9.0, 9.0),
                rng.range(-20.0, 4.0),
            );
            let size = rng.range(0.05, 1.2);
            let thing = cube(at, Vector3::new(size, size, size));
            let mut with = large.clone();
            with.rasterize_box(&view_proj, &thing);
            let seen = with != large;
            let called = small.box_visible(&Matrix4::identity(), &thing);
            assert!(called || !seen, "{thing:?} has a pixel behind {walls:?}");
            hidden += usize::from(!called && view_holds(&view_proj, &thing));
        }
    }
    assert!(
        hidden > 100,
        "only {hidden} things hidden: the test is too shy to be of use"
    );
}

/// Whether the box's middle is on the screen: hidden by a wall, then, and not
/// by being out of view.
fn view_holds(m: &Matrix4, b: &Box3) -> bool {
    let p = b.center().apply_matrix4(m);
    p.x.abs() < 1.0 && p.y.abs() < 1.0
}

/// A wall wider than the view hides what runs past the edge of the screen.
#[test]
fn a_wall_across_the_view_hides_everything_behind_it() {
    let mut buffer = OcclusionBuffer::new(W, H).unwrap();
    let wall = cube(Vector3::ZERO, Vector3::new(100.0, 100.0, 0.1));
    let wide = cube(Vector3::new(0.0, 0.0, -8.0), Vector3::new(60.0, 1.0, 1.0));
    buffer.begin(&camera());
    buffer
        .add(&Matrix4::identity(), &corners(&wall), &CORNERS, Faces::Both)
        .unwrap();
    assert!(
        buffer.box_visible(&Matrix4::identity(), &wide),
        "not finished yet"
    );
    buffer.finish();
    assert!(!buffer.box_visible(&Matrix4::identity(), &wide));
    assert!(
        buffer.box_visible(&Matrix4::identity(), &wall),
        "it does not hide itself"
    );
    let near = cube(Vector3::new(0.0, 0.0, 3.0), Vector3::new(0.1, 0.1, 0.1));
    assert!(buffer.box_visible(&Matrix4::identity(), &near));
}

/// Two walls that do not quite meet: a gap far narrower than a pixel.
#[test]
fn a_crack_between_two_walls_stays_open() {
    let mut buffer = OcclusionBuffer::new(W, H).unwrap();
    buffer.begin(&camera());
    for side in [-1.0, 1.0] {
        let wall = cube(
            Vector3::new(side * 50.001, 0.0, 0.0),
            Vector3::new(50.0, 100.0, 0.1),
        );
        buffer
            .add(&Matrix4::identity(), &corners(&wall), &CORNERS, Faces::Both)
            .unwrap();
    }
    buffer.finish();
    let half = Vector3::new(0.5, 0.5, 0.5);
    let behind = |x: f32| cube(Vector3::new(x, 0.0, -5.0), half);
    assert!(buffer.box_visible(&Matrix4::identity(), &behind(0.0)));
    assert!(!buffer.box_visible(&Matrix4::identity(), &behind(6.0)));
}

/// A one-sided plane hides only from the side it is drawn from.
#[test]
fn a_face_that_is_not_drawn_hides_nothing() {
    let quad = [(-50.0, -50.0), (50.0, -50.0), (50.0, 50.0), (-50.0, 50.0)]
        .map(|(x, y)| Vector3::new(x, y, 0.0));
    let thing = cube(Vector3::new(0.0, 0.0, -5.0), Vector3::new(1.0, 1.0, 1.0));
    let turned = Matrix4::from_quaternion(Quaternion::from_axis_angle(
        Vector3::UP,
        std::f32::consts::PI,
    ));
    for (model, faces, visible) in [
        (Matrix4::identity(), Faces::Front, false),
        (Matrix4::identity(), Faces::Back, true),
        (turned, Faces::Front, true),
        (turned, Faces::Back, false),
        (turned, Faces::Both, false),
    ] {
        let mut buffer = OcclusionBuffer::new(W, H).unwrap();
        buffer.begin(&camera());
        buffer
            .add(&model, &quad, &[0, 1, 2, 0, 2, 3], faces)
            .unwrap();
        buffer.finish();
        let seen = buffer.box_visible(&Matrix4::identity(), &thing);
        assert_eq!(seen, visible, "{faces:?} of {model:?}");
    }
}

#[test]
fn bad_input_is_an_error() {
    assert!(matches!(
        OcclusionBuffer::new(0, 4),
        Err(RasterError::BadSize { .. })
    ));
    assert!(matches!(
        OcclusionBuffer::new(u32::MAX, 4),
        Err(RasterError::BadSize { .. })
    ));
    let mut buffer = OcclusionBuffer::new(4, 4).unwrap();
    for faces in [Faces::Front, Faces::Both] {
        let one = [Vector3::ZERO];
        let out = buffer.add(&Matrix4::identity(), &one, &[0, 0, 1], faces);
        assert!(matches!(
            out,
            Err(RasterError::IndexOutOfRange { index: 1, .. })
        ));
        let cut = buffer.add(&Matrix4::identity(), &one, &[0, 0], faces);
        assert!(matches!(cut, Err(RasterError::IndexCount { len: 2 })));
    }
}
