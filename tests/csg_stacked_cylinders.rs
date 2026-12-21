//! Three coaxial cylinders, each overlapping the next (a stool: base disc,
//! column, seat pan). Every pair unions watertight; all three must too.
//! They did not: where the column crossed the disc, Manifold left edges a
//! micrometre long, which `f32` positions could not keep apart, and every
//! kernel's result failed the watertightness gate
//! (`manifold_backend::settle`).

use threers::exact_csg::is_watertight;
use threers::{frustum, Solid};

/// Facets as fine as the radius needs, 32 to 64.
fn segs(r: f32) -> usize {
    ((r.abs() * 1.2) as usize).clamp(32, 64)
}

fn cyl_y(h: f32, r: f32, y0: f32) -> Solid {
    frustum(h, r, r, segs(r)).translate([0.0, y0 + h / 2.0, 0.0])
}

#[test]
fn stacked_cylinders_union_watertight() {
    let mut bad = Vec::new();
    for r in [222.0f32, 225.0, 230.0] {
        let pan = cyl_y(20.0, r, 627.0);
        let col = cyl_y(590.0, 26.0, 45.0);
        let base = cyl_y(30.0, 260.0, 20.0);
        for (name, s) in [
            (
                "(pan+col)+base",
                pan.clone().union(col.clone()).union(base.clone()),
            ),
            (
                "pan+(col+base)",
                pan.clone().union(col.clone().union(base.clone())),
            ),
        ] {
            if !is_watertight(&s.to_geometry()) {
                bad.push(format!("r {r}: {name}"));
            }
        }
    }
    assert!(bad.is_empty(), "not watertight: {bad:?}");
}

fn capsule(a: [f32; 3], b: [f32; 3], r: f32) -> Solid {
    threers::hull(vec![
        threers::sphere_fn(r, segs(r)).translate(a),
        threers::sphere_fn(r, segs(r)).translate(b),
    ])
}

/// The whole stool, base, legs, column and pan, away from the origin: the
/// booleans then work on larger coordinates.
#[test]
fn stool_union_watertight_off_origin() {
    let legs = threers::union_all(
        (0..5)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 5.0;
                capsule(
                    [40.0 * a.cos(), 30.0, 40.0 * a.sin()],
                    [300.0 * a.cos(), 25.0, 300.0 * a.sin()],
                    18.0,
                )
            })
            .collect(),
    );
    let stool = cyl_y(20.0, 222.0, 627.0)
        .union(cyl_y(590.0, 26.0, 45.0))
        .union(cyl_y(30.0, 260.0, 20.0))
        .union(legs);
    assert!(is_watertight(&stool.clone().to_geometry()), "at the origin");
    assert!(
        is_watertight(&stool.translate([0.0, 0.0, 640.0]).to_geometry()),
        "640 mm off"
    );
}
