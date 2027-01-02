//! Field layers: every shape, layer, blend and modifier against values
//! worked out by hand.

use super::field::PointContext;
use super::field_layers::*;
use super::geometry::{Column, Domain, Geometry, PointCloud};
use super::{nodes, Change, Field, NodeTree};
use crate::math::{Matrix4, Vector3};

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn cloud(at: &[Vector3]) -> Geometry {
    Geometry::from_points(PointCloud {
        positions: at.to_vec().into(),
        ..Default::default()
    })
}

/// A list's values at places.
fn at(list: &FieldList, places: &[Vector3]) -> Vec<f32> {
    let g = cloud(places);
    list.sample(&PointContext(g.points.as_ref().unwrap())).value
}

fn one(layer: FieldLayer, places: &[Vector3]) -> Vec<f32> {
    at(&FieldList::new().with(layer), places)
}

fn near(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len(), "{a:?} vs {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() < 1e-4, "{a:?} vs {b:?}");
    }
}

fn attr(g: &Geometry, name: &str) -> Vec<f32> {
    match g.points.as_ref().unwrap().attributes.get(name) {
        Some(Column::Float(f)) => f.to_vec(),
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn shapes_fall_from_their_core_to_their_surface() {
    let o = v(0.0, 0.0, 0.0);
    near(
        &one(
            Shape::Sphere { radius: 2.0 }.into(),
            &[o, v(1.0, 0.0, 0.0), v(0.0, 2.0, 0.0), v(0.0, 0.0, 5.0)],
        ),
        &[1.0, 0.5, 0.0, 0.0],
    );
    near(
        &one(
            Shape::Linear { length: 4.0 }.into(),
            &[
                v(-3.0, 9.0, 0.0),
                v(-2.0, 0.0, 0.0),
                v(-1.0, 0.0, 7.0),
                o,
                v(2.0, 0.0, 0.0),
                v(5.0, 0.0, 0.0),
            ],
        ),
        &[0.0, 0.0, 0.25, 0.5, 1.0, 1.0],
    );
    near(
        &one(
            Shape::Box {
                size: v(2.0, 4.0, 8.0),
            }
            .into(),
            &[
                o,
                v(0.5, 0.0, 0.0),
                v(0.0, 1.0, 0.0),
                v(0.0, 0.0, 3.0),
                v(0.5, 1.0, 3.0),
                v(1.5, 0.0, 0.0),
            ],
        ),
        &[1.0, 0.5, 0.5, 0.25, 0.25, 0.0],
    );
    near(
        &one(
            Shape::Cylinder {
                radius: 2.0,
                height: 4.0,
            }
            .into(),
            &[
                o,
                v(1.0, 0.0, 0.0),
                v(0.0, 1.0, 0.0),
                v(0.0, 1.0, 1.5),
                v(0.0, 3.0, 0.0),
            ],
        ),
        &[1.0, 0.5, 0.5, 0.25, 0.0],
    );
    // A cone narrows upward: halfway up its radius is half.
    near(
        &one(
            Shape::Cone {
                radius: 2.0,
                height: 4.0,
            }
            .into(),
            &[
                o,
                v(0.5, 0.0, 0.0),
                v(1.0, 0.0, 0.0),
                v(1.0, -2.0, 0.0),
                v(0.0, 2.5, 0.0),
                v(0.0, -1.0, 0.75),
            ],
        ),
        &[1.0, 0.5, 0.0, 0.0, 0.0, 0.5],
    );
    near(
        &one(
            Shape::Torus {
                radius: 3.0,
                tube: 1.0,
            }
            .into(),
            &[
                v(3.0, 0.0, 0.0),
                v(0.0, 0.0, -3.0),
                v(3.5, 0.0, 0.0),
                v(0.0, 0.5, 3.0),
                o,
            ],
        ),
        &[1.0, 1.0, 0.5, 0.5, 0.0],
    );
    // A capsule is full along its whole core, not at one point.
    near(
        &one(
            Shape::Capsule {
                radius: 1.0,
                height: 6.0,
            }
            .into(),
            &[
                o,
                v(0.0, 2.0, 0.0),
                v(0.5, -2.0, 0.0),
                v(0.0, 2.5, 0.0),
                v(0.0, 3.0, 0.0),
            ],
        ),
        &[1.0, 1.0, 0.5, 0.5, 0.0],
    );
}

#[test]
fn a_pinwheel_repeats_its_wedge() {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let wheel = |iterations, offset| Shape::Pinwheel {
        start: 0.0,
        end: PI,
        start_transition: 0.0,
        end_transition: 0.0,
        iterations,
        offset,
    };
    let ring = |n: usize| -> Vec<Vector3> {
        (0..n)
            .map(|k| {
                let a = (k as f32 + 0.5) / n as f32 * TAU;
                v(a.cos() * 2.0, 0.3, a.sin() * 2.0)
            })
            .collect()
    };
    // One wedge of half a turn: the first half of the ring is in it.
    let half = one(wheel(1, 0.0).into(), &ring(8));
    near(&half, &[1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    // Four wedges: on and off eight times round.
    let four = one(wheel(4, 0.0).into(), &ring(8));
    near(&four, &[1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
    // Turned a quarter, the half moves a quarter on.
    let turned = one(wheel(1, FRAC_PI_2).into(), &ring(8));
    near(&turned, &[0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
    // A transition eases out past the end, and in before the start across
    // the seam.
    let soft = Shape::Pinwheel {
        start: 0.0,
        end: FRAC_PI_2,
        start_transition: FRAC_PI_2,
        end_transition: FRAC_PI_2,
        iterations: 1,
        offset: 0.0,
    };
    let dir = |a: f32| v(a.cos(), 0.0, a.sin());
    near(
        &one(
            soft.into(),
            &[dir(0.25 * PI), dir(0.75 * PI), dir(PI), dir(1.75 * PI)],
        ),
        &[1.0, 0.5, 0.0, 0.5],
    );
}

#[test]
fn a_layer_sits_in_its_own_frame() {
    let moved = FieldLayer::shape(Shape::Sphere { radius: 1.0 }).at(v(5.0, 0.0, 0.0));
    near(
        &one(
            moved,
            &[v(5.0, 0.0, 0.0), v(5.5, 0.0, 0.0), v(0.0, 0.0, 0.0)],
        ),
        &[1.0, 0.5, 0.0],
    );
    // Scaled thrice on Y, a unit sphere is an egg three high.
    let egg = FieldLayer::shape(Shape::Sphere { radius: 1.0 })
        .transformed(Matrix4::scale(v(1.0, 3.0, 1.0)));
    near(
        &one(egg, &[v(0.0, 1.5, 0.0), v(0.5, 0.0, 0.0), v(0.0, 3.5, 0.0)]),
        &[0.5, 0.5, 0.0],
    );
}

#[test]
fn remapping_reshapes_a_value() {
    let r = Remap::default();
    assert_eq!(r.apply(0.3), 0.3);
    assert_eq!((r.apply(-2.0), r.apply(7.0)), (0.0, 1.0));
    let open = Remap {
        clamp: false,
        ..Default::default()
    };
    assert_eq!(open.apply(7.0), 7.0);
    let inner = Remap {
        inner_offset: 0.5,
        ..Default::default()
    };
    near(
        &[inner.apply(0.25), inner.apply(0.5), inner.apply(0.9)],
        &[0.5, 1.0, 1.0],
    );
    let inv = Remap {
        invert: true,
        ..Default::default()
    };
    near(&[inv.apply(0.25)], &[0.75]);
    let range = Remap {
        min: 2.0,
        max: 4.0,
        strength: 0.5,
        ..Default::default()
    };
    near(
        &[range.apply(0.0), range.apply(0.5), range.apply(1.0)],
        &[1.0, 1.5, 2.0],
    );
    let with = |contour| Remap {
        contour,
        ..Default::default()
    };
    near(&[with(Contour::Quadratic).apply(0.5)], &[0.25]);
    near(
        &[
            with(Contour::Step(0.4)).apply(0.39),
            with(Contour::Step(0.4)).apply(0.4),
        ],
        &[0.0, 1.0],
    );
    let q = with(Contour::Quantize(3));
    near(
        &[
            q.apply(0.0),
            q.apply(0.3),
            q.apply(0.4),
            q.apply(0.6),
            q.apply(0.7),
            q.apply(1.0),
        ],
        &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0],
    );
    let c = with(Contour::Curve(vec![(0.0, 1.0), (0.5, 0.0), (1.0, 1.0)]));
    near(
        &[c.apply(0.0), c.apply(0.25), c.apply(0.5), c.apply(1.0)],
        &[1.0, 0.5, 0.0, 1.0],
    );
    assert_eq!(r.apply(f32::NAN), 0.0);
}

#[test]
fn layers_blend_onto_what_is_below() {
    let p = [v(0.0, 0.0, 0.0)];
    let over = |blend, a: f32, b: f32| {
        let mut top = FieldLayer::solid(b).blend(blend);
        top.remap.clamp = false;
        at(&FieldList::new().with(FieldLayer::solid(a)).with(top), &p)[0]
    };
    let cases = [
        (LayerBlend::Normal, 0.75),
        (LayerBlend::Add, 1.0),
        (LayerBlend::Subtract, -0.5),
        (LayerBlend::Multiply, 0.1875),
        (LayerBlend::Min, 0.25),
        (LayerBlend::Max, 0.75),
        (LayerBlend::Screen, 0.8125),
        (LayerBlend::Overlay, 0.375),
        (LayerBlend::Average, 0.5),
        (LayerBlend::Difference, 0.5),
    ];
    for (blend, want) in cases {
        let got = over(blend, 0.25, 0.75);
        assert!((got - want).abs() < 1e-6, "{blend:?}: {got} not {want}");
    }
    // Overlay's other half.
    assert!((over(LayerBlend::Overlay, 0.75, 0.75) - 0.875).abs() < 1e-6);
    // Opacity shows that share of the blend.
    let faint = FieldList::new()
        .with(FieldLayer::solid(0.2))
        .with(FieldLayer::solid(1.0).blend(LayerBlend::Add).opacity(0.5));
    near(&at(&faint, &p), &[0.7]);
    // Off, or at no opacity, a layer is not there.
    let mut off = FieldLayer::solid(1.0);
    off.enabled = false;
    near(
        &at(&FieldList::new().with(FieldLayer::solid(0.2)).with(off), &p),
        &[0.2],
    );
}

#[test]
fn a_mask_shows_a_layer_where_it_has_value() {
    let mask = FieldList::new().with(FieldLayer::shape(Shape::Linear { length: 2.0 }));
    let list = FieldList::new()
        .with(FieldLayer::solid(0.2))
        .with(FieldLayer::solid(1.0).mask(mask));
    near(
        &at(
            &list,
            &[v(-1.0, 0.0, 0.0), v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0)],
        ),
        &[0.2, 0.6, 1.0],
    );
}

#[test]
fn modifiers_change_what_is_below_them() {
    let ramp = || FieldLayer::shape(Shape::Linear { length: 1.0 });
    let xs: Vec<Vector3> = (0..=10)
        .map(|k| v(k as f32 / 10.0 - 0.5, 0.0, 0.0))
        .collect();
    let under = |m: FieldLayer| at(&FieldList::new().with(ramp()).with(m), &xs);
    near(
        &under(FieldLayer::clamp(0.2, 0.7)),
        &[0.2, 0.2, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.7, 0.7, 0.7],
    );
    near(&under(FieldLayer::inverted())[..3], &[1.0, 0.9, 0.8]);
    // Five levels and no others.
    let stepped = under(FieldLayer::quantize(5));
    let mut levels: Vec<i32> = stepped
        .iter()
        .map(|x| (x * 1000.0).round() as i32)
        .collect();
    levels.dedup();
    assert_eq!(levels, vec![0, 250, 500, 750, 1000]);
    near(
        &under(FieldLayer::curve(vec![(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]))[3..8],
        &[0.6, 0.8, 1.0, 0.8, 0.6],
    );
    near(
        &under(FieldLayer::range_map(0.0, 1.0, 10.0, 30.0))[4..7],
        &[18.0, 20.0, 22.0],
    );
    // A formula reads the value below, and anything else a formula can.
    near(
        &under(FieldLayer::formula("value * 2 + x").unwrap())[..3],
        &[-0.5, -0.2, 0.1],
    );
    assert!(FieldLayer::formula("value +").is_err());
    // A modifier's opacity mixes it with what it changed.
    near(&under(FieldLayer::inverted().opacity(0.5)), &[0.5; 11]);
}

#[test]
fn random_fields_are_noise_or_a_draw_each() {
    let places: Vec<Vector3> = (0..200)
        .map(|k| {
            v(
                k as f32 * 0.37,
                (k % 7) as f32 * 0.51,
                (k % 13) as f32 * 0.23,
            )
        })
        .collect();
    let a = one(FieldLayer::noise(1.0, 1, 0.0), &places);
    assert!(a.iter().all(|x| (0.0..=1.0).contains(x)));
    let (lo, hi) = a
        .iter()
        .fold((1.0f32, 0.0f32), |(l, h), x| (l.min(*x), h.max(*x)));
    assert!(hi - lo > 0.3, "{lo}..{hi}");
    // Noise is smooth: a place a hair away reads nearly the same.
    let nudged: Vec<Vector3> = places.iter().map(|p| *p + v(1e-3, 0.0, 0.0)).collect();
    let b = one(FieldLayer::noise(1.0, 1, 0.0), &nudged);
    assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.02));
    // Another seed, another time: another noise.
    let differs = |l: FieldLayer| {
        one(l, &places)
            .iter()
            .zip(&a)
            .filter(|(x, y)| (**x - **y).abs() > 0.02)
            .count()
            > 100
    };
    assert!(differs(FieldLayer::noise(1.0, 2, 0.0)));
    assert!(differs(FieldLayer::noise(1.0, 1, 5.0)));
    // A draw each does not care where the element is.
    let r = one(FieldLayer::random(3), &places);
    assert_eq!(r, one(FieldLayer::random(3), &nudged));
    assert!(r.iter().all(|x| (0.0..1.0).contains(x)));
    let mean = r.iter().sum::<f32>() / r.len() as f32;
    assert!((mean - 0.5).abs() < 0.1, "{mean}");
}

#[test]
fn a_sound_field_reads_bands() {
    let bands = [0.1, 0.8, 0.4, 0.2, 0.6];
    let p = [
        v(-1.0, 0.0, 0.0),
        v(0.0, 0.0, 0.0),
        v(0.5, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
    ];
    near(
        &one(FieldLayer::sound(&bands, 0.0, 1.0, SoundMode::Peak), &p),
        &[0.8; 4],
    );
    near(
        &one(FieldLayer::sound(&bands, 0.5, 1.0, SoundMode::Peak), &p),
        &[0.6; 4],
    );
    near(
        &one(FieldLayer::sound(&bands, 0.0, 1.0, SoundMode::Average), &p),
        &[0.42; 4],
    );
    // Laid along x: the lowest band at one end, the highest at the other.
    near(
        &one(
            FieldLayer::sound(&bands, 0.0, 1.0, SoundMode::Along { length: 2.0 }),
            &p,
        ),
        &[0.1, 0.4, 0.2, 0.6],
    );
    near(
        &one(FieldLayer::sound(&[], 0.0, 1.0, SoundMode::Peak), &p),
        &[0.0; 4],
    );
    near(
        &one(
            FieldLayer::sound(&[0.3], 0.0, 1.0, SoundMode::Along { length: 2.0 }),
            &p,
        ),
        &[0.3; 4],
    );
}

#[test]
fn a_spline_field_measures_to_and_along_and_inside() {
    let line = nodes::curve_line(v(0.0, 0.0, 0.0), v(4.0, 0.0, 0.0));
    let p = [
        v(0.0, 0.0, 0.0),
        v(1.0, 0.5, 0.0),
        v(3.0, 0.0, 1.0),
        v(5.0, 0.0, 0.0),
        v(2.0, 3.0, 0.0),
    ];
    near(
        &one(FieldLayer::spline(&line, SplineMode::Near, 1.0), &p),
        &[1.0, 0.5, 0.0, 0.0, 0.0],
    );
    near(
        &one(FieldLayer::spline(&line, SplineMode::Along, 1.0), &p),
        &[0.0, 0.25, 0.75, 1.0, 0.0],
    );
    // With no radius, along reaches everywhere.
    near(
        &one(FieldLayer::spline(&line, SplineMode::Along, 0.0), &p)[4..],
        &[0.5],
    );
    // A circle in the ground: inside it at any height, outside it beyond.
    let ring = nodes::curve_circle(32, 2.0);
    let q = [
        v(0.0, 0.0, 0.0),
        v(1.0, 9.0, 1.0),
        v(2.5, 0.0, 0.0),
        v(-1.9, 0.0, 0.0),
    ];
    near(
        &one(FieldLayer::spline(&ring, SplineMode::Inside, 0.0), &q),
        &[1.0, 1.0, 0.0, 1.0],
    );
    near(
        &one(FieldLayer::spline(&ring, SplineMode::Outside, 0.0), &q),
        &[0.0, 0.0, 1.0, 0.0],
    );
    // On the circle, near is full.
    let on = one(
        FieldLayer::spline(&ring, SplineMode::Near, 0.5),
        &[v(2.0, 0.0, 0.0), v(0.0, 0.0, 0.0)],
    );
    assert!(on[0] > 0.98 && on[1] == 0.0, "{on:?}");
    // Nothing to measure to gives nothing.
    near(
        &one(
            FieldLayer::spline(&Geometry::default(), SplineMode::Near, 1.0),
            &q,
        ),
        &[0.0; 4],
    );
}

#[test]
fn an_object_field_measures_to_points_surface_and_volume() {
    let cube = nodes::mesh_cube(v(2.0, 2.0, 2.0));
    let p = [
        v(1.0, 1.0, 1.0),
        v(1.5, 1.0, 1.0),
        v(1.0, 0.0, 0.0),
        v(0.0, 0.0, 0.0),
        v(2.0, 0.0, 0.0),
        v(0.0, 1.25, 0.0),
    ];
    // Its corners.
    let points = one(FieldLayer::object(&cube, ObjectMode::Points, 1.0), &p);
    near(&points[..2], &[1.0, 0.5]);
    assert!(points[2] == 0.0 && points[3] == 0.0);
    // Its faces: the middle of a face is on it, the centre a unit away.
    near(
        &one(FieldLayer::object(&cube, ObjectMode::Surface, 1.0), &p),
        &[1.0, 0.5, 1.0, 0.0, 0.0, 0.75],
    );
    // Its volume: full inside, falling away outside.
    near(
        &one(FieldLayer::object(&cube, ObjectMode::Volume, 0.5), &p)[3..],
        &[1.0, 0.0, 0.5],
    );
    near(
        &one(FieldLayer::object(&cube, ObjectMode::Volume, 0.0), &p)[3..],
        &[1.0, 0.0, 0.0],
    );
    // Clones count by where they are.
    let clones = nodes::instance_on_points(
        &cloud(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)]),
        &true.into(),
        &cube,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::from(1.0),
    );
    near(
        &one(
            FieldLayer::object(&clones, ObjectMode::Points, 2.0),
            &[v(0.0, 0.0, 0.0), v(9.0, 0.0, 0.0), v(5.0, 0.0, 0.0)],
        ),
        &[1.0, 0.5, 0.0],
    );
    // The layer's frame moves the object.
    near(
        &one(
            FieldLayer::object(&cube, ObjectMode::Volume, 0.0).at(v(10.0, 0.0, 0.0)),
            &[v(10.0, 0.0, 0.0), v(0.0, 0.0, 0.0)],
        ),
        &[1.0, 0.0],
    );
}

#[test]
fn other_fields_and_other_lists_are_layers() {
    let mut g = cloud(&[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(2.0, 0.0, 0.0)]);
    g.points
        .as_mut()
        .unwrap()
        .attributes
        .insert("weight".into(), Column::Float(vec![0.1, 0.5, 0.9].into()));
    let ctx = PointContext(g.points.as_ref().unwrap());
    let list = FieldList::new().with(FieldLayer::vertex_map("weight"));
    near(&list.sample(&ctx).value, &[0.1, 0.5, 0.9]);
    // Another geometry's vertex map, read at the nearest of its points.
    let far = cloud(&[v(0.2, 1.0, 0.0), v(1.9, -1.0, 0.0), v(0.9, 0.0, 3.0)]);
    let of = FieldList::new().with(FieldLayer::vertex_map_of(&g, Domain::Point, "weight"));
    near(
        &of.sample(&PointContext(far.points.as_ref().unwrap())).value,
        &[0.1, 0.9, 0.5],
    );
    // A formula, a step over the elements, a time.
    let f = FieldList::new().with(FieldLayer::field(Field::formula("x * 0.25").unwrap()));
    near(&f.sample(&ctx).value, &[0.0, 0.25, 0.5]);
    near(
        &FieldList::new().with(FieldLayer::step()).sample(&ctx).value,
        &[0.0, 0.5, 1.0],
    );
    let t = |time, ping| {
        at(
            &FieldList::new().with(FieldLayer::time(time, 2.0, ping)),
            &[v(0.0, 0.0, 0.0)],
        )[0]
    };
    near(
        &[t(0.5, false), t(3.0, false), t(3.0, true), t(-0.5, false)],
        &[0.25, 0.5, 0.5, 0.75],
    );
    // A group is a list of its own: it starts from nothing, whatever is
    // under it, and comes in as one layer.
    let group = FieldList::new()
        .with(FieldLayer::solid(0.5))
        .with(FieldLayer::solid(0.25).blend(LayerBlend::Add));
    let outer = FieldList::new()
        .with(FieldLayer::solid(0.1))
        .with(FieldLayer::group(group).blend(LayerBlend::Multiply));
    near(&outer.sample(&ctx).value, &[0.075; 3]);
    // The list is a field like any other.
    let stored = nodes::store_named_attribute(&g, Domain::Point, "out", &list.value().mul(2.0));
    near(&attr(&stored, "out"), &[0.2, 1.0, 1.8]);
}

#[test]
fn layers_carry_colour() {
    let p = [v(0.0, 0.0, 0.0), v(0.5, 0.0, 0.0), v(3.0, 0.0, 0.0)];
    let g = cloud(&p);
    let ctx = PointContext(g.points.as_ref().unwrap());
    let red = FieldLayer::shape(Shape::Sphere { radius: 1.0 }).color([1.0, 0.0, 0.0]);
    let list = FieldList::new()
        .with(FieldLayer::solid(1.0).color([0.0, 0.0, 1.0]))
        .with(red);
    // Red where the sphere is, as far as it is; blue left elsewhere.
    let c = list.sample(&ctx).color;
    assert_eq!(c[0], [1.0, 0.0, 0.0]);
    assert_eq!(c[1], [0.5, 0.0, 0.5]);
    assert_eq!(c[2], [0.0, 0.0, 1.0]);
    // A gradient by the layer's own value.
    let heat = FieldLayer::shape(Shape::Sphere { radius: 1.0 }).gradient(vec![
        (0.0, [0.0, 0.0, 0.0, 1.0]),
        (1.0, [1.0, 0.5, 0.0, 1.0]),
    ]);
    let c = FieldList::new().with(heat).sample(&ctx).color;
    assert_eq!((c[0], c[2]), ([1.0, 0.5, 0.0], [0.0; 3]));
    assert!((c[1][0] - 0.25).abs() < 1e-6 && (c[1][1] - 0.125).abs() < 1e-6);
    // Colorize paints by the value below, whatever made it.
    let paint = FieldList::new()
        .with(FieldLayer::shape(Shape::Sphere { radius: 1.0 }))
        .with(FieldLayer::colorize(vec![
            (0.0, [0.0, 0.0, 1.0, 1.0]),
            (1.0, [1.0, 0.0, 0.0, 1.0]),
        ]));
    let c = paint.sample(&ctx).color;
    assert_eq!(
        (c[0], c[1], c[2]),
        ([1.0, 0.0, 0.0], [0.5, 0.0, 0.5], [0.0, 0.0, 1.0])
    );
    // As a field it is a colour.
    let stored = nodes::store_named_attribute(&g, Domain::Point, "tint", &paint.color());
    match stored.points.unwrap().attributes.get("tint") {
        Some(Column::Color(c)) => assert_eq!(c[1], [0.5, 0.0, 0.5, 1.0]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn direction_points_up_the_value() {
    let list = FieldList::new()
        .with(FieldLayer::shape(Shape::Sphere { radius: 4.0 }).at(v(1.0, 2.0, 3.0)));
    let p = [
        v(2.0, 2.0, 3.0),
        v(1.0, 0.0, 3.0),
        v(2.0, 3.0, 4.0),
        v(50.0, 0.0, 0.0),
    ];
    let g = cloud(&p);
    let d = list
        .direction()
        .evaluate(&PointContext(g.points.as_ref().unwrap()));
    let want = [
        v(-1.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
        v(-1.0, -1.0, -1.0).normalize(),
        Vector3::ZERO,
    ];
    for (got, want) in d.iter().zip(want) {
        assert!(
            got.as_vector().distance_to(want) < 2e-2,
            "{got:?} not {want:?}"
        );
    }
}

/// A sphere of influence at `x` over a row of eleven points a unit apart.
fn sweep(x: f32, top: FieldLayer) -> FieldList {
    FieldList::new()
        .with(FieldLayer::shape(Shape::Sphere { radius: 1.0 }).at(v(x, 0.0, 0.0)))
        .with(top)
}

fn row() -> Geometry {
    cloud(&(0..11).map(|k| v(k as f32, 0.0, 0.0)).collect::<Vec<_>>())
}

fn read(list: &FieldList, g: &Geometry) -> Vec<f32> {
    list.sample(&PointContext(g.points.as_ref().unwrap())).value
}

#[test]
fn decay_falls_slowly_or_never() {
    // Never: everywhere the sphere has been stays lit.
    let mut g = row();
    for x in 0..=4 {
        g = sweep(x as f32, FieldLayer::decay(0.0, 0.5, "lit")).advance(&g, Domain::Point);
    }
    near(
        &attr(&g, "lit"),
        &[1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    );
    // Three quarters lost a second, half-second frames: half each frame.
    let mut g = row();
    for x in 0..=4 {
        g = sweep(x as f32, FieldLayer::decay(0.75, 0.5, "lit")).advance(&g, Domain::Point);
    }
    near(&attr(&g, "lit")[..6], &[0.0625, 0.125, 0.25, 0.5, 1.0, 0.0]);
    // Read as a field before advancing, it gives what it is about to keep.
    let next = sweep(5.0, FieldLayer::decay(0.75, 0.5, "lit"));
    near(
        &read(&next, &g)[..7],
        &[0.03125, 0.0625, 0.125, 0.25, 0.5, 1.0, 0.0],
    );
    // Reading does not advance.
    near(&read(&next, &g)[..2], &[0.03125, 0.0625]);
    // Everything lost: no memory at all.
    let mut g = row();
    for x in 0..=4 {
        g = sweep(x as f32, FieldLayer::decay(1.0, 0.5, "lit")).advance(&g, Domain::Point);
    }
    near(&attr(&g, "lit")[..6], &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
}

#[test]
fn delay_closes_half_the_gap_each_amount() {
    let list = sweep(3.0, FieldLayer::delay(0.5, 0.5, "slow"));
    // Nothing kept yet: it starts where the value is.
    let g = sweep(0.0, FieldLayer::delay(0.5, 0.5, "slow")).advance(&row(), Domain::Point);
    near(&attr(&g, "slow")[..4], &[1.0, 0.0, 0.0, 0.0]);
    let g = list.advance(&g, Domain::Point);
    near(&attr(&g, "slow")[..4], &[0.5, 0.0, 0.0, 0.5]);
    let g = list.advance(&g, Domain::Point);
    near(&attr(&g, "slow")[..4], &[0.25, 0.0, 0.0, 0.75]);
    // No amount is no delay.
    let g = sweep(3.0, FieldLayer::delay(0.0, 0.5, "slow")).advance(&g, Domain::Point);
    near(&attr(&g, "slow")[..4], &[0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn freeze_holds_and_grows() {
    // Caught at the first advance, held though the sphere moves on.
    let hold = |x| sweep(x, FieldLayer::freeze(FreezeMode::Hold, 0.0, "ice"));
    // Before anything is caught, it passes the value through.
    near(&read(&hold(2.0), &row())[..4], &[0.0, 0.0, 1.0, 0.0]);
    let g = hold(2.0).advance(&row(), Domain::Point);
    let g = hold(7.0).advance(&g, Domain::Point);
    near(
        &read(&hold(9.0), &g),
        &[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    );
    // Removing the state lets it catch again.
    let thawed = nodes::remove_named_attribute(&g, "ice");
    near(&read(&hold(9.0), &thawed)[8..], &[0.0, 1.0, 0.0]);
    // Growing: a neighbour further each advance.
    let grow = sweep(5.0, FieldLayer::freeze(FreezeMode::Grow, 1.5, "ice"));
    let mut g = grow.advance(&row(), Domain::Point);
    near(
        &attr(&g, "ice"),
        &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    );
    for reach in 1..=3 {
        g = grow.advance(&g, Domain::Point);
        let lit: Vec<usize> = attr(&g, "ice")
            .iter()
            .enumerate()
            .filter(|(_, x)| **x == 1.0)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(lit, (5 - reach..=5 + reach).collect::<Vec<_>>());
    }
    // Shrinking eats it back; blurring spreads it thin but keeps its sum
    // (away from the ends of the row).
    let shrink = sweep(5.0, FieldLayer::freeze(FreezeMode::Shrink, 1.5, "ice"));
    let s = attr(&shrink.advance(&g, Domain::Point), "ice");
    assert_eq!(s.iter().filter(|x| **x == 1.0).count(), 5);
    let blur = sweep(5.0, FieldLayer::freeze(FreezeMode::Blur, 1.5, "soft"));
    let b0 = blur.advance(&row(), Domain::Point);
    let b1 = attr(&blur.advance(&b0, Domain::Point), "soft");
    near(&b1[3..8], &[0.0, 1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 0.0]);
}

#[test]
fn every_layer_that_remembers_advances_from_the_old_states() {
    // A delay inside a group under a decay: two states, each advanced
    // once a frame, the outer one from the inner one's old state.
    let build = |x: f32| {
        let inner = sweep(x, FieldLayer::delay(0.5, 0.5, "inner"));
        FieldList::new()
            .with(FieldLayer::group(inner))
            .with(FieldLayer::decay(0.0, 0.5, "outer"))
    };
    assert!(build(0.0).is_stateful());
    assert!(!FieldList::new().with(FieldLayer::solid(1.0)).is_stateful());
    let g = build(0.0).advance(&row(), Domain::Point);
    near(&attr(&g, "inner")[..3], &[1.0, 0.0, 0.0]);
    near(&attr(&g, "outer")[..3], &[1.0, 0.0, 0.0]);
    let g = build(2.0).advance(&g, Domain::Point);
    near(&attr(&g, "inner")[..3], &[0.5, 0.0, 0.5]);
    // The outer saw the inner give a half at 2, once.
    near(&attr(&g, "outer")[..3], &[1.0, 0.0, 0.5]);
    let g = build(2.0).advance(&g, Domain::Point);
    near(&attr(&g, "inner")[..3], &[0.25, 0.0, 0.75]);
    near(&attr(&g, "outer")[..3], &[1.0, 0.0, 0.75]);
    // No temporary attribute is left behind.
    let names: Vec<&String> = g.points.as_ref().unwrap().attributes.keys().collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // A state that does not fit the elements is as none.
    let fewer = cloud(&[v(2.0, 0.0, 0.0)]);
    near(&read(&build(2.0), &fewer), &[1.0]);
}

#[test]
fn a_list_drives_effectors_and_deformers() {
    // Clones along x; a field lifts those inside a sphere, in two steps.
    let dot = nodes::mesh_line(1, Vector3::ZERO, Vector3::ZERO);
    let clones = nodes::instance_on_points(
        &cloud(&(0..5).map(|k| v(k as f32, 0.0, 0.0)).collect::<Vec<_>>()),
        &true.into(),
        &dot,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::from(1.0),
    );
    let list = FieldList::new()
        .with(FieldLayer::shape(Shape::Sphere { radius: 4.0 }))
        .with(FieldLayer::quantize(3));
    let lift = Change {
        position: v(0.0, 2.0, 0.0),
        ..Default::default()
    };
    let moved = nodes::plain_effector(&clones, &lift, &list.value());
    let ys: Vec<f32> = moved
        .instances
        .unwrap()
        .transforms
        .iter()
        .map(|m| m.elements[13])
        .collect();
    near(&ys, &[2.0, 2.0, 1.0, 0.0, 0.0]);
    // And a deformer's factor, on a mesh's points.
    let grid = nodes::mesh_grid(4.0, 4.0, 5, 5);
    let raised = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), list.value(), 0.0.into()),
    );
    let m = raised.mesh.unwrap();
    let top = m.positions.iter().fold(0.0f32, |a, p| a.max(p.y));
    let centre = m
        .positions
        .iter()
        .find(|p| p.x.abs() < 1e-6 && p.z.abs() < 1e-6)
        .unwrap();
    assert_eq!((top, centre.y), (1.0, 1.0));
}

#[test]
fn field_nodes_stack_by_below() {
    let src = r#"{
  "nodes": [
    {"id": "row", "type": "MeshLine", "inputs": {"Count": 5, "Offset": [1, 0, 0]}},
    {"id": "ball", "type": "ShapeField", "inputs": {"Shape": "Sphere", "Radius": 4, "Color": [1, 0, 0]}},
    {"id": "cut", "type": "ShapeField", "inputs": {"Below": {"node": "ball"}, "Shape": "Box", "Size": [2, 2, 2], "Position": [4, 0, 0], "Blend": "Subtract", "Strength": 10}},
    {"id": "floor", "type": "ClampField", "inputs": {"Below": {"node": "cut"}, "Min": 0, "Max": 1}},
    {"id": "steps", "type": "QuantizeField", "inputs": {"Below": {"node": "floor"}, "Steps": 3}},
    {"id": "keep", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "row"}, "Name": "w", "Value": {"node": "steps"}}},
    {"id": "tint", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "keep"}, "Name": "c", "Data Type": "Color", "Value": {"node": "steps", "socket": "Color"}}}
  ],
  "output": {"node": "tint"}
}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    let m = g.mesh.unwrap();
    let w = match m.point_attributes.get("w") {
        Some(Column::Float(f)) => f.to_vec(),
        other => panic!("{other:?}"),
    };
    // 1, .75, .5, .25, 0 less the box at 4 and stepped to thirds: the box
    // reaches from 3 to 5 and is full at 4.
    near(&w, &[1.0, 1.0, 0.5, 0.0, 0.0]);
    // The colour came up the chain from the first node.
    let c = m.point_attributes.get("c").unwrap().get(1).as_color();
    assert!(c[0] > 0.7 && c[1] == 0.0, "{c:?}");
    // A plain field below becomes the bottom layer; a mask hides a layer.
    let src = r#"{
  "nodes": [
    {"id": "row", "type": "MeshLine", "inputs": {"Count": 3, "Offset": [1, 0, 0]}},
    {"id": "half", "type": "Value", "inputs": {"Value": 0.5}},
    {"id": "ramp", "type": "ShapeField", "inputs": {"Shape": "Linear", "Length": 2, "Position": [1, 0, 0]}},
    {"id": "top", "type": "SolidField", "inputs": {"Below": {"node": "half"}, "Value": 1, "Blend": "Add", "Mask": {"node": "ramp"}, "Clamp": false}},
    {"id": "keep", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "row"}, "Name": "w", "Value": {"node": "top"}}}
  ],
  "output": {"node": "keep"}
}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    let w = g.mesh.unwrap().point_attributes.get("w").unwrap().values();
    near(
        &w.iter().map(|x| x.as_float()).collect::<Vec<_>>(),
        &[0.5, 1.0, 1.5],
    );
    // A wrong name is an error, not a default.
    for bad in [
        r#"{"id": "f", "type": "ShapeField", "inputs": {"Shape": "Blob"}}"#,
        r#"{"id": "f", "type": "SolidField", "inputs": {"Blend": "Smear"}}"#,
        r#"{"id": "f", "type": "SolidField", "inputs": {"Contour": "Wavy"}}"#,
        r#"{"id": "f", "type": "FormulaField", "inputs": {"Formula": "value +"}}"#,
        r#"{"id": "f", "type": "FreezeField", "inputs": {"Mode": "Melt"}}"#,
    ] {
        let src = format!(r#"{{"nodes": [{bad}], "output": {{"node": "f"}}}}"#);
        let tree = NodeTree::from_json(&src).unwrap();
        assert!(tree.evaluate().is_err(), "{bad}");
    }
}

#[test]
fn a_simulation_zone_advances_fields() {
    // A sphere that moves a unit a frame over a row of points, leaving a
    // trail that never fades.
    let src = r#"{
  "groups": {"Trail": {"nodes": [
    {"id": "ball", "type": "ShapeField", "inputs": {"Radius": 1, "Position": {"node": "where"}}},
    {"id": "x", "type": "Math", "inputs": {"Operation": "Subtract", "A": {"group": "Frame"}, "B": 1}},
    {"id": "where", "type": "CombineXYZ", "inputs": {"X": {"node": "x"}}},
    {"id": "mark", "type": "DecayField", "inputs": {"Below": {"node": "ball"}, "Fade": 0, "State": "lit", "Delta Time": {"group": "Delta Time"}}},
    {"id": "go", "type": "AdvanceFields", "inputs": {"Geometry": {"group": "Geometry"}, "Value": {"node": "mark"}}}
  ], "outputs": [{"name": "Geometry", "node": "go"}]}},
  "nodes": [
    {"id": "row", "type": "MeshLine", "inputs": {"Count": 8, "Offset": [1, 0, 0]}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Trail", "Geometry": {"node": "row"}}}
  ],
  "output": {"node": "sim"}
}"#;
    let mut sim = NodeTree::from_json(src).unwrap().simulator();
    let mut last = Geometry::default();
    for _ in 0..4 {
        last = sim.step(0.1).unwrap();
    }
    let lit = match last.mesh.unwrap().point_attributes.get("lit") {
        Some(Column::Float(f)) => f.to_vec(),
        other => panic!("{other:?}"),
    };
    let frame = sim.frame() as usize;
    let want: Vec<f32> = (0..8).map(|k| (k < frame) as u8 as f32).collect();
    near(&lit, &want);
    assert!(frame >= 3);
}
