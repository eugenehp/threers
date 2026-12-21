//! The Curve, Path, Shape and ShapePath logic the shim still runs in JS
//! (`getPoints` division, `CurvePath` bookkeeping, `ShapePath.toShapes` hole
//! assignment) on top of `crate::wasm::curves`.

#[cfg(test)]
mod tests {
    //! Values three.js r165 gives for the same calls in node. Outputs that
    //! sample the arc go through the platform's `sin` / `cos`, which on
    //! macOS differ from V8's in the last bit for some angles, so those
    //! compare to 1e-12; the rest are exact.
    use crate::curves::shapes::{Path, ShapePath, Vec2d};

    fn xy(points: &[Vec2d]) -> Vec<[f64; 2]> {
        points.iter().map(|p| [p.x, p.y]).collect()
    }

    fn assert_close(got: &[f64], want: &[f64]) {
        assert_eq!(got.len(), want.len(), "lengths");
        for (k, (a, b)) in got.iter().zip(want).enumerate() {
            assert!(
                (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0),
                "[{k}]: {a} != {b}"
            );
        }
    }

    fn assert_close_xy(got: &[Vec2d], want: &[[f64; 2]]) {
        assert_close(&xy(got).concat(), &want.concat());
    }

    /// `moveTo(1, 2).lineTo(4, 2)`, `absarc(4, 4, 2, -π/2, 0.7)`,
    /// `quadraticCurveTo(1, 7, -1, 3)`.
    fn path() -> Path {
        let mut p = Path::new();
        p.move_to(1.0, 2.0).line_to(4.0, 2.0);
        p.absarc(4.0, 4.0, 2.0, -std::f64::consts::PI / 2.0, 0.7, false);
        p.quadratic_curve_to(1.0, 7.0, -1.0, 3.0);
        p
    }

    #[test]
    fn path_bookkeeping_matches_three() {
        let p = path();
        assert_eq!([p.current_point.x, p.current_point.y], [-1.0, 3.0]);
        assert_eq!(
            p.curves.len(),
            3,
            "the arc starts at the pen: no joining line"
        );
        assert_close(
            &p.get_curve_lengths(),
            &[3.0, 7.5415682590509885, 15.306531452312097],
        );
        let at: Vec<Vec2d> = [0.13, 0.5, 0.91]
            .iter()
            .map(|&t| p.get_point(t).unwrap())
            .collect();
        assert_close_xy(
            &at,
            &[
                [2.9898490888005727, 2.0],
                [5.424965589271919, 5.327364341271958],
                [-0.27027058095190526, 4.165588557877866],
            ],
        );
    }

    #[test]
    fn path_division_matches_three() {
        let p = path();
        // getPoints: one point per line, 2 × divisions on the arc, divisions
        // on the Bézier, the shared ends once.
        assert_close_xy(
            &p.get_points(4),
            &[
                [1.0, 2.0],
                [4.0, 2.0],
                [4.560106427890385, 2.080031044668724],
                [5.0753869532310345, 2.313719210564127],
                [5.50460313728149, 2.682362189642882],
                [5.813404360443467, 3.1564570991795273],
                [5.977076938232337, 3.6980616282917205],
                [5.982521983264031, 4.2638306007173],
                [5.829303722896396, 4.808484934551897],
                [5.529684374568976, 5.288435374475382],
                [3.422947460695049, 5.7872448981424025],
                [1.632421093642244, 5.572108843618846],
                [0.15810527341056102, 4.6430272109047115],
                [-1.0, 3.0],
            ],
        );
        assert_close_xy(
            &p.get_spaced_points(7),
            &[
                [1.0, 2.0],
                [3.186647350330299, 2.0],
                [5.267901488700334, 2.453253150980588],
                [5.956401276912655, 4.415324022534856],
                [4.378255358741922, 5.6406947066100415],
                [2.208689692984715, 5.7259205960476205],
                [0.27979848356211023, 4.757654668729826],
                [-1.0, 3.0],
            ],
        );
    }

    /// An outer square, a hole inside it and a separate square. With
    /// `isCCW = false` three.js r165 takes the clockwise inner square as the
    /// outline and drops the separate one; the port keeps that.
    #[test]
    fn to_shapes_assigns_holes_like_three() {
        let mut sp = ShapePath::new();
        for (x0, y0, x1, y1, ccw) in [
            (0.0, 0.0, 10.0, 10.0, true),
            (2.0, 2.0, 8.0, 8.0, false),
            (20.0, 0.0, 25.0, 5.0, true),
        ] {
            sp.move_to(x0, y0);
            if ccw {
                sp.line_to(x1, y0).line_to(x1, y1).line_to(x0, y1);
            } else {
                sp.line_to(x0, y1).line_to(x1, y1).line_to(x1, y0);
            }
            sp.line_to(x0, y0);
        }
        let square = |x0: f64, y0: f64, x1: f64, y1: f64| {
            vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]
        };
        let inner = vec![[2.0, 2.0], [2.0, 8.0], [8.0, 8.0], [8.0, 2.0], [2.0, 2.0]];
        let shapes = |ccw: bool| -> Vec<(Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>)> {
            sp.to_shapes(ccw)
                .iter()
                .map(|s| {
                    let holes = s.holes.iter().map(|h| xy(&h.get_points(12))).collect();
                    (xy(&s.path.get_points(12)), holes)
                })
                .collect()
        };
        assert_eq!(
            shapes(false),
            [(inner.clone(), vec![square(0.0, 0.0, 10.0, 10.0)])]
        );
        assert_eq!(
            shapes(true),
            [
                (square(0.0, 0.0, 10.0, 10.0), vec![inner]),
                (square(20.0, 0.0, 25.0, 5.0), vec![]),
            ]
        );
    }

    /// `Path.add`'s guess, on fake curve objects: three.js curves by their
    /// `isX` flag or fields, ellipse defaults, and objects that are no curve.
    #[test]
    fn shape_curve_of_guesses_like_the_shim() {
        use super::{shape_curve_of, CurveFields};
        use crate::curves::shapes::ShapeCurve;
        use std::collections::HashMap;

        #[derive(Default)]
        struct Obj {
            nums: HashMap<&'static str, f64>,
            flags: Vec<&'static str>,
            vecs: HashMap<&'static str, Vec2d>,
            points: Option<Vec<Vec2d>>,
        }
        impl CurveFields for Obj {
            fn defined(&self, key: &str) -> bool {
                self.nums.contains_key(key)
                    || self.flags.contains(&key)
                    || self.vecs.contains_key(key)
            }
            fn truthy(&self, key: &str) -> bool {
                self.flags.contains(&key)
                    || self.vecs.contains_key(key)
                    || self.nums.get(key).is_some_and(|&n| n != 0.0)
            }
            fn number(&self, key: &str) -> Option<f64> {
                self.nums.get(key).copied()
            }
            fn vec2(&self, key: &str) -> Vec2d {
                self.vecs[key]
            }
            fn points_is_array(&self) -> bool {
                self.points.is_some()
            }
            fn points(&self) -> Vec<Vec2d> {
                self.points.clone().unwrap_or_default()
            }
        }
        let v = |x, y| Vec2d::new(x, y);
        let vecs = |keys: &[&'static str]| {
            keys.iter()
                .enumerate()
                .map(|(i, &k)| (k, v(i as f64, 1.0)))
                .collect()
        };

        // An ArcCurve: aRadius stands in for both radii; unset angles default.
        let arc = Obj {
            nums: [("aX", 2.0), ("aRadius", 3.0)].into(),
            ..Default::default()
        };
        assert_eq!(
            shape_curve_of(&arc),
            Some(ShapeCurve::Ellipse {
                x: 2.0,
                y: 0.0,
                x_radius: 3.0,
                y_radius: 3.0,
                start_angle: 0.0,
                end_angle: std::f64::consts::TAU,
                clockwise: false,
                rotation: 0.0
            })
        );
        let flagged = Obj {
            flags: vec!["isEllipseCurve", "aClockwise"],
            nums: [("xRadius", 4.0)].into(),
            ..Default::default()
        };
        assert!(matches!(shape_curve_of(&flagged),
            Some(ShapeCurve::Ellipse { x_radius, y_radius, clockwise: true, .. }) if x_radius == 4.0 && y_radius == 1.0));

        let spline = Obj {
            points: Some(vec![v(0.0, 0.0), v(1.0, 2.0)]),
            ..Default::default()
        };
        assert_eq!(
            shape_curve_of(&spline),
            Some(ShapeCurve::Spline {
                points: vec![v(0.0, 0.0), v(1.0, 2.0)]
            })
        );

        let cubic = Obj {
            vecs: vecs(&["v0", "v1", "v2", "v3"]),
            ..Default::default()
        };
        assert!(
            matches!(shape_curve_of(&cubic), Some(ShapeCurve::CubicBezier { v3, .. }) if v3 == v(3.0, 1.0))
        );
        let quadratic = Obj {
            vecs: vecs(&["v0", "v1", "v2"]),
            ..Default::default()
        };
        assert!(matches!(
            shape_curve_of(&quadratic),
            Some(ShapeCurve::QuadraticBezier { .. })
        ));
        // A LineCurve has v1 and v2 only.
        let line = Obj {
            vecs: vecs(&["v1", "v2"]),
            ..Default::default()
        };
        assert_eq!(
            shape_curve_of(&line),
            Some(ShapeCurve::Line {
                v1: v(0.0, 1.0),
                v2: v(1.0, 1.0)
            })
        );

        assert_eq!(
            shape_curve_of(&Obj {
                vecs: vecs(&["v0"]),
                ..Default::default()
            }),
            None
        );
        assert_eq!(shape_curve_of(&Obj::default()), None);
    }

    #[test]
    fn shape_curve_json_names_the_three_class() {
        use super::{shape_curve_json, CurveJsonValue};
        use crate::curves::shapes::ShapeCurve;
        let v = |x, y| Vec2d::new(x, y);
        let kind = |c: ShapeCurve| shape_curve_json(&c).0;
        assert_eq!(
            kind(ShapeCurve::Line {
                v1: v(0.0, 0.0),
                v2: v(1.0, 0.0)
            }),
            "LineCurve"
        );
        assert_eq!(
            kind(ShapeCurve::QuadraticBezier {
                v0: v(0.0, 0.0),
                v1: v(1.0, 1.0),
                v2: v(2.0, 0.0)
            }),
            "QuadraticBezierCurve"
        );
        assert_eq!(
            kind(ShapeCurve::CubicBezier {
                v0: v(0.0, 0.0),
                v1: v(1.0, 1.0),
                v2: v(2.0, 1.0),
                v3: v(3.0, 0.0)
            }),
            "CubicBezierCurve"
        );
        assert_eq!(
            kind(ShapeCurve::Spline {
                points: vec![v(0.0, 0.0)]
            }),
            "SplineCurve"
        );
        let (ty, fields) = shape_curve_json(&ShapeCurve::Ellipse {
            x: 1.0,
            y: 2.0,
            x_radius: 3.0,
            y_radius: 4.0,
            start_angle: 0.5,
            end_angle: 1.5,
            clockwise: true,
            rotation: 0.25,
        });
        assert_eq!(ty, "EllipseCurve");
        assert!(fields.contains(&("aClockwise", CurveJsonValue::Bool(true))));
        assert!(fields.contains(&("yRadius", CurveJsonValue::Number(4.0))));
        assert!(fields.contains(&("arcLengthDivisions", CurveJsonValue::Number(200.0))));
    }
}

/// A three.js curve object's fields, as `Path.add` reads them.
pub trait CurveFields {
    /// `c[key] !== undefined`.
    fn defined(&self, key: &str) -> bool;
    /// `!!c[key]`.
    fn truthy(&self, key: &str) -> bool;
    /// `c[key]` as a number; `None` for `undefined` and `null`.
    fn number(&self, key: &str) -> Option<f64>;
    /// `c[key].x`, `c[key].y`.
    fn vec2(&self, key: &str) -> Vec2d;
    /// `Array.isArray(c.points)`.
    fn points_is_array(&self) -> bool;
    /// `c.points`, each point's `x` and `y`.
    fn points(&self) -> Vec<Vec2d>;
}

/// The 2D curve three.js's `Path` would hold for `c`, guessed from its
/// fields: `Path.add` callers pass three.js curves, other copies of them and
/// plain objects alike. `None` when it is none of the five kinds.
pub fn shape_curve_of(c: &impl CurveFields) -> Option<ShapeCurve> {
    if c.truthy("isEllipseCurve") || c.defined("aX") {
        let radius = |key| c.number(key).or_else(|| c.number("aRadius")).unwrap_or(1.0);
        return Some(ShapeCurve::Ellipse {
            x: c.number("aX").unwrap_or(0.0),
            y: c.number("aY").unwrap_or(0.0),
            x_radius: radius("xRadius"),
            y_radius: radius("yRadius"),
            start_angle: c.number("aStartAngle").unwrap_or(0.0),
            end_angle: c.number("aEndAngle").unwrap_or(std::f64::consts::TAU),
            clockwise: c.truthy("aClockwise"),
            rotation: c.number("aRotation").unwrap_or(0.0),
        });
    }
    if c.truthy("isSplineCurve") || c.points_is_array() {
        return Some(ShapeCurve::Spline { points: c.points() });
    }
    let has = |key| c.truthy(key);
    Some(if has("v3") {
        ShapeCurve::CubicBezier {
            v0: c.vec2("v0"),
            v1: c.vec2("v1"),
            v2: c.vec2("v2"),
            v3: c.vec2("v3"),
        }
    } else if has("v0") && has("v2") {
        ShapeCurve::QuadraticBezier {
            v0: c.vec2("v0"),
            v1: c.vec2("v1"),
            v2: c.vec2("v2"),
        }
    } else if has("v1") && has("v2") {
        ShapeCurve::Line {
            v1: c.vec2("v1"),
            v2: c.vec2("v2"),
        }
    } else {
        return None;
    })
}

/// A field of a 2D curve as three.js's `toJSON` writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum CurveJsonValue {
    Number(f64),
    Bool(bool),
    /// A `Vector2`, written `[x, y]`.
    Vector(Vec2d),
    /// `SplineCurve.points`, each `[x, y]`.
    Points(Vec<Vec2d>),
}

/// `Path.curves` read back: `c` as three.js's `Curve.toJSON` writes the
/// curve it stands for — the class (`LineCurve`, …, `EllipseCurve`), then
/// its fields, `arcLengthDivisions` at a new curve's 200 — for the shim to
/// build with `new Curves[type]().fromJSON(json)`.
pub fn shape_curve_json(c: &ShapeCurve) -> (&'static str, Vec<(&'static str, CurveJsonValue)>) {
    use CurveJsonValue::{Bool, Number, Points, Vector};
    let (ty, mut fields) = match c {
        ShapeCurve::Line { v1, v2 } => {
            ("LineCurve", vec![("v1", Vector(*v1)), ("v2", Vector(*v2))])
        }
        ShapeCurve::QuadraticBezier { v0, v1, v2 } => (
            "QuadraticBezierCurve",
            vec![
                ("v0", Vector(*v0)),
                ("v1", Vector(*v1)),
                ("v2", Vector(*v2)),
            ],
        ),
        ShapeCurve::CubicBezier { v0, v1, v2, v3 } => (
            "CubicBezierCurve",
            vec![
                ("v0", Vector(*v0)),
                ("v1", Vector(*v1)),
                ("v2", Vector(*v2)),
                ("v3", Vector(*v3)),
            ],
        ),
        ShapeCurve::Spline { points } => ("SplineCurve", vec![("points", Points(points.clone()))]),
        ShapeCurve::Ellipse {
            x,
            y,
            x_radius,
            y_radius,
            start_angle,
            end_angle,
            clockwise,
            rotation,
        } => (
            "EllipseCurve",
            vec![
                ("aX", Number(*x)),
                ("aY", Number(*y)),
                ("xRadius", Number(*x_radius)),
                ("yRadius", Number(*y_radius)),
                ("aStartAngle", Number(*start_angle)),
                ("aEndAngle", Number(*end_angle)),
                ("aClockwise", Bool(*clockwise)),
                ("aRotation", Number(*rotation)),
            ],
        ),
    };
    fields.push(("arcLengthDivisions", Number(200.0)));
    (ty, fields)
}

use crate::curves::shapes::{ShapeCurve, Vec2d};
