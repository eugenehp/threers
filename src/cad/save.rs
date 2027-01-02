//! A history as JSON.

use super::along::Along;
use super::bend::{Corners, Flange, Relief};
use super::history::{
    Combine, EdgeRef, FaceName, FacePart, FaceRef, Feature, FeatureId, History, Item, On,
};
use super::repeat::{Hole, HoleFace, Layout, Mouth, Row};
use super::sketch::{Constraint, CurveId, Dim, PointId, Sketch, SketchCurve};
use super::slots::Slots;
use super::thread::Thread;
use super::{CadError, Frame};
use crate::brep::body::{Edge, Face, TrimLoop};
use crate::brep::{Body, Surface};
use crate::loaders::json::{self, Value};
use crate::nurbs::NurbsSurface;
use std::collections::HashMap;

/// Goes up when files written before can no longer be read the same way.
pub(super) const VERSION: usize = 1;

pub(super) type Read<T> = Result<T, String>;

// Writing.

/// An object of those members that are not null.
pub(super) fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let some = members.into_iter().filter(|m| !matches!(m.1, Value::Null));
    Value::Object(some.map(|(k, v)| (k.into(), v)).collect())
}

/// JSON has no infinity and no NaN.
pub(super) fn number(v: f64) -> Value {
    if v.is_finite() {
        Value::Number(v)
    } else {
        Value::Null
    }
}

/// `usize::MAX`, which stands for none in a [`Body`], is null.
pub(super) fn index(i: usize) -> Value {
    match i {
        usize::MAX => Value::Null,
        i => Value::Number(i as f64),
    }
}

pub(super) fn numbers(v: &[f64]) -> Value {
    Value::Array(v.iter().map(|&v| number(v)).collect())
}

fn indices(v: &[usize]) -> Value {
    Value::Array(v.iter().map(|&i| index(i)).collect())
}

/// An id that somebody gave it.
pub(super) fn plain(i: u64) -> Value {
    Value::Number(i as f64)
}

fn ids(v: &[u64]) -> Value {
    Value::Array(v.iter().map(|&i| plain(i)).collect())
}

/// A list, with null for what was taken out; or, if there are ids from others
/// too, each by its own, with false for what was taken out.
pub(super) fn slots<T>(all: &Slots<T>, f: impl Fn(&T) -> Value) -> Value {
    let own = all.all();
    if own.iter().enumerate().all(|(i, s)| s.0 == i as u64) {
        return list(own, |s| s.1.as_ref().map_or(Value::Null, &f));
    }
    let one = |s: &(u64, Option<T>)| {
        let v = s.1.as_ref().map_or(Value::Bool(false), &f);
        (format!("#{}", s.0), v)
    };
    Value::Object(own.iter().map(one).collect())
}

/// The same lists by their ids, whoever made what, so that it can be told what
/// became of each.
pub(super) fn keyed(v: &mut Value) {
    const OF: [&[&str]; 2] = [
        &["points", "curves", "constraints", "construction"],
        &["components", "mates", "links"],
    ];
    match v {
        Value::Array(a) => a.iter_mut().for_each(keyed),
        Value::Object(o) => {
            for names in OF {
                if !names.iter().all(|n| o.contains_key(*n)) {
                    continue;
                }
                for n in names {
                    let Some(Value::Array(a)) = o.get_mut(*n) else {
                        continue;
                    };
                    let all = std::mem::take(a).into_iter().enumerate();
                    let all = all.map(|(i, v)| match v {
                        Value::Number(i) if *n == "construction" => {
                            (format!("#{i}"), Value::Bool(true))
                        }
                        Value::Null => (format!("#{i}"), Value::Bool(false)),
                        v => (format!("#{i}"), v),
                    });
                    let all = Value::Object(all.collect());
                    o.insert(n.to_string(), all);
                }
            }
            o.values_mut().for_each(keyed);
        }
        _ => {}
    }
}

pub(super) fn list<T>(v: &[T], f: impl Fn(&T) -> Value) -> Value {
    Value::Array(v.iter().map(f).collect())
}

pub(super) fn dim(d: &Dim) -> Value {
    match d {
        Dim::Value(v) => number(*v),
        Dim::Expr(e) => Value::string(e),
    }
}

fn id(f: FeatureId) -> Value {
    Value::Number(f.0 as f64)
}

pub(super) fn frame(f: &Frame) -> Value {
    object([
        ("origin", numbers(&f.origin)),
        ("x", numbers(&f.x)),
        ("y", numbers(&f.y)),
    ])
}

fn combine(c: Combine) -> Value {
    Value::string(match c {
        Combine::Add => "add",
        Combine::Cut => "cut",
        Combine::Intersect => "intersect",
    })
}

fn face_name(n: &FaceName) -> Value {
    let part = match &n.part {
        FacePart::Start => Value::string("start"),
        FacePart::End => Value::string("end"),
        FacePart::Side { curve, piece } => object([("side", ids(&[curve.0, *piece as u64]))]),
        FacePart::Between(a, b) => {
            let both = Value::Array(vec![face_name(a), face_name(b)]);
            object([("between", both)])
        }
        FacePart::Corner => Value::string("corner"),
        FacePart::Inside(f) => object([("inside", face_name(f))]),
        FacePart::Given(i) => object([("given", index(*i))]),
        FacePart::Copy { of, at } => {
            let v = object([("of", face_name(of)), ("at", indices(at))]);
            object([("copy", v)])
        }
        FacePart::Hole { point, face } => {
            let v = object([
                ("point", plain(point.0)),
                ("face", Value::string(hole_face(*face))),
            ]);
            object([("hole", v)])
        }
        FacePart::Thread(f) => object([("thread", face_name(f))]),
        FacePart::Formed { curve, inside } => object([(
            "formed",
            object([
                ("curve", curve.map_or(Value::Null, |c| plain(c.0))),
                ("inside", Value::Bool(*inside)),
            ]),
        )]),
    };
    object([("feature", id(n.feature)), ("part", part)])
}

fn hole_face(f: HoleFace) -> &'static str {
    match f {
        HoleFace::Top => "top",
        HoleFace::Mouth => "mouth",
        HoleFace::Floor => "floor",
        HoleFace::Wall => "wall",
        HoleFace::Bottom => "bottom",
    }
}

fn near(p: &Option<[f64; 3]>) -> Value {
    p.as_ref().map_or(Value::Null, |p| numbers(p))
}

pub(super) fn face_ref(r: &FaceRef) -> Value {
    object([("face", face_name(&r.name)), ("near", near(&r.near))])
}

pub(super) fn edge_ref(r: &EdgeRef) -> Value {
    object([
        ("between", list(&r.faces, face_name)),
        ("near", near(&r.near)),
    ])
}

fn sketch(s: &Sketch) -> Value {
    let radii: HashMap<CurveId, f64> = s
        .curves()
        .filter_map(|(c, _)| Some((c, s.radius_of(c)?)))
        .collect();
    let curves: Slots<(CurveId, SketchCurve)> = s.curves().map(|c| (c.0 .0, Some(c))).collect();
    let curve = |(c, curve): &(CurveId, SketchCurve)| match curve {
        SketchCurve::Line { from, to } => object([("line", ids(&[from.0, to.0]))]),
        SketchCurve::Circle { center, .. } => {
            let radius = radii.get(c).copied().unwrap_or(f64::NAN);
            let both = vec![plain(center.0), number(radius)];
            object([("circle", Value::Array(both))])
        }
        SketchCurve::Arc { center, from, to } => object([("arc", ids(&[center.0, from.0, to.0]))]),
    };
    let construction: Vec<u64> = s
        .curves()
        .filter(|c| s.is_construction(c.0))
        .map(|c| c.0 .0)
        .collect();
    object([
        ("points", slots(&s.points, |p| numbers(p))),
        ("curves", slots(&curves, curve)),
        ("construction", ids(&construction)),
        ("constraints", slots(&s.constraints, constraint)),
    ])
}

fn constraint(c: &Constraint) -> Value {
    use Constraint as C;
    let of = |kind: &str, on: &[u64], d: Option<&Dim>| {
        let mut v: Vec<Value> = on.iter().map(|&i| plain(i)).collect();
        v.extend(d.map(dim));
        object([(kind, Value::Array(v))])
    };
    match c {
        C::Coincident(a, b) => of("coincident", &[a.0, b.0], None),
        C::Fix(p, at) => object([("fix", Value::Array(vec![plain(p.0), numbers(at)]))]),
        C::Level(a, b) => of("level", &[a.0, b.0], None),
        C::Plumb(a, b) => of("plumb", &[a.0, b.0], None),
        C::Parallel(a, b) => of("parallel", &[a.0, b.0], None),
        C::Perpendicular(a, b) => of("perpendicular", &[a.0, b.0], None),
        C::Equal(a, b) => of("equal", &[a.0, b.0], None),
        C::On(p, c) => of("on", &[p.0, c.0], None),
        C::Midpoint(p, c) => of("midpoint", &[p.0, c.0], None),
        C::Tangent(a, b) => of("tangent", &[a.0, b.0], None),
        C::Symmetric(a, b, c) => of("symmetric", &[a.0, b.0, c.0], None),
        C::Distance(a, b, d) => of("distance", &[a.0, b.0], Some(d)),
        C::DistanceX(a, b, d) => of("distance_x", &[a.0, b.0], Some(d)),
        C::DistanceY(a, b, d) => of("distance_y", &[a.0, b.0], Some(d)),
        C::PointLine(p, c, d) => of("point_line", &[p.0, c.0], Some(d)),
        C::Radius(c, d) => of("radius", &[c.0], Some(d)),
        C::Angle(a, b, d) => of("angle", &[a.0, b.0], Some(d)),
    }
}

fn surface(s: &Surface) -> Value {
    let round = |kind: &str, at: &[f64; 3], axis: &[f64; 3], x: &[f64; 3], sizes: &[f64]| {
        let v = object([
            ("at", numbers(at)),
            ("axis", numbers(axis)),
            ("x", numbers(x)),
            ("sizes", numbers(sizes)),
        ]);
        object([(kind, v)])
    };
    match s {
        Surface::Plane {
            origin,
            normal,
            x_dir,
        } => round("plane", origin, normal, x_dir, &[]),
        Surface::Cylinder {
            origin,
            axis,
            x_dir,
            radius,
        } => round("cylinder", origin, axis, x_dir, &[*radius]),
        Surface::Sphere {
            center,
            axis,
            x_dir,
            radius,
        } => round("sphere", center, axis, x_dir, &[*radius]),
        Surface::Cone {
            apex,
            axis,
            x_dir,
            half_angle,
        } => round("cone", apex, axis, x_dir, &[*half_angle]),
        Surface::Torus {
            center,
            axis,
            x_dir,
            major,
            minor,
        } => round("torus", center, axis, x_dir, &[*major, *minor]),
        Surface::Nurbs(n) => {
            let v = object([
                ("degree", indices(&[n.degree_u(), n.degree_v()])),
                ("count", indices(&[n.n_u(), n.n_v()])),
                ("knots_u", numbers(n.knots_u())),
                ("knots_v", numbers(n.knots_v())),
                ("control", list(n.homogeneous(), |c| numbers(c))),
            ]);
            object([("nurbs", v)])
        }
    }
}

fn body(b: &Body) -> Value {
    let pair = |r: (f64, f64)| numbers(&[r.0, r.1]);
    let ring = |l: &TrimLoop| {
        object([
            ("vertices", indices(&l.vertices)),
            ("uv", list(&l.uv, |p| numbers(p))),
            ("area", number(l.area)),
        ])
    };
    let edge = |e: &Edge| {
        object([
            ("surfaces", indices(&[e.surfaces.0, e.surfaces.1])),
            ("vertices", indices(&e.vertices)),
            ("closed", Value::Bool(e.closed)),
        ])
    };
    let face = |f: &Face| {
        object([
            ("surface", index(f.surface)),
            ("edges", indices(&f.edges)),
            ("flipped", Value::Bool(f.flipped)),
            ("u_range", pair(f.u_range)),
            ("v_range", pair(f.v_range)),
            ("u_wraps", Value::Bool(f.u_wraps)),
            ("v_wraps", Value::Bool(f.v_wraps)),
            (
                "loops",
                f.loops.as_ref().map_or(Value::Null, |l| list(l, ring)),
            ),
        ])
    };
    object([
        ("surfaces", list(b.surfaces(), surface)),
        ("vertices", list(b.vertices(), |p| numbers(p))),
        ("edges", list(b.edges(), edge)),
        ("faces", list(b.faces(), face)),
    ])
}

fn plane(on: &On) -> Value {
    match on {
        On::Frame(f) => object([("frame", frame(f))]),
        On::Face { face, offset } => {
            let v = object([("on", face_ref(face)), ("offset", dim(offset))]);
            object([("face", v)])
        }
    }
}

fn layout(l: &Layout) -> Value {
    match l {
        Layout::Grid(rows) => {
            let row = |r: &Row| {
                object([
                    ("along", numbers(&r.along)),
                    ("spacing", dim(&r.spacing)),
                    ("count", dim(&r.count)),
                ])
            };
            object([("grid", list(rows, row))])
        }
        Layout::Round {
            about,
            axis,
            step,
            count,
        } => {
            let v = object([
                ("about", numbers(about)),
                ("axis", numbers(axis)),
                ("step", dim(step)),
                ("count", dim(count)),
            ]);
            object([("round", v)])
        }
    }
}

fn hole(h: &Hole) -> Value {
    let or_null = |d: &Option<Dim>| d.as_ref().map_or(Value::Null, dim);
    let two = |kind: &str, a: &Dim, b: &Dim| object([(kind, Value::Array(vec![dim(a), dim(b)]))]);
    object([
        ("diameter", dim(&h.diameter)),
        ("depth", or_null(&h.depth)),
        ("tip", or_null(&h.tip)),
        (
            "mouth",
            match &h.mouth {
                Mouth::Plain => Value::Null,
                Mouth::Counterbore { diameter, depth } => two("counterbore", diameter, depth),
                Mouth::Countersink { diameter, angle } => two("countersink", diameter, angle),
            },
        ),
        ("thread", h.thread.as_ref().map_or(Value::Null, thread)),
    ])
}

fn thread(t: &Thread) -> Value {
    object([
        ("diameter", dim(&t.diameter)),
        ("pitch", dim(&t.pitch)),
        ("length", t.length.as_ref().map_or(Value::Null, dim)),
        ("left", Value::Bool(t.left)),
        ("modelled", Value::Bool(t.modelled)),
    ])
}

fn read_thread(v: &Value) -> Read<Thread> {
    Ok(Thread {
        diameter: read_dim(get(v, "diameter")?)?,
        pitch: read_dim(get(v, "pitch")?)?,
        length: maybe(v, "length", read_dim)?,
        left: read_bool(get(v, "left")?)?,
        modelled: read_bool(get(v, "modelled")?)?,
    })
}

fn along(a: &Along) -> Value {
    match a {
        Along::Helix {
            about,
            axis,
            start,
            radius,
            pitch,
            turns,
            taper,
            left,
        } => {
            let v = object([
                ("about", numbers(about)),
                ("axis", numbers(axis)),
                ("start", numbers(start)),
                ("radius", dim(radius)),
                ("pitch", dim(pitch)),
                ("turns", dim(turns)),
                ("taper", dim(taper)),
                ("left", Value::Bool(*left)),
            ]);
            object([("helix", v)])
        }
        Along::Spline { points, x_hint } => {
            let v = object([
                ("points", list(points, |p| numbers(p))),
                ("x_hint", numbers(x_hint)),
            ]);
            object([("spline", v)])
        }
    }
}

fn read_along(v: &Value) -> Read<Along> {
    let (kind, v) = kind(v)?;
    let d = |name: &str| get(v, name).and_then(read_dim);
    Ok(match kind {
        "helix" => Along::Helix {
            about: read_numbers(get(v, "about")?)?,
            axis: read_numbers(get(v, "axis")?)?,
            start: read_numbers(get(v, "start")?)?,
            radius: d("radius")?,
            pitch: d("pitch")?,
            turns: d("turns")?,
            taper: d("taper")?,
            left: read_bool(get(v, "left")?)?,
        },
        "spline" => Along::Spline {
            points: read_list(get(v, "points")?, read_numbers)?,
            x_hint: read_numbers(get(v, "x_hint")?)?,
        },
        other => return Err(format!("{other:?} is no path known here")),
    })
}

fn feature(f: &Feature) -> Value {
    let (kind, v) = match f {
        Feature::Sketch { sketch: s, on } => (
            "sketch",
            object([("drawing", sketch(s)), ("on", plane(on))]),
        ),
        Feature::Extrude {
            sketch,
            from,
            to,
            draft,
            combine: c,
        } => (
            "extrude",
            object([
                ("sketch", id(*sketch)),
                ("from", dim(from)),
                ("to", dim(to)),
                ("draft", dim(draft)),
                ("combine", combine(*c)),
            ]),
        ),
        Feature::Revolve {
            sketch,
            about,
            along,
            angle,
            combine: c,
        } => (
            "revolve",
            object([
                ("sketch", id(*sketch)),
                ("about", numbers(about)),
                ("along", numbers(along)),
                ("angle", dim(angle)),
                ("combine", combine(*c)),
            ]),
        ),
        Feature::Sweep {
            sketch,
            points,
            bend,
            x_hint,
            combine: c,
        } => (
            "sweep",
            object([
                ("sketch", id(*sketch)),
                ("points", list(points, |p| numbers(p))),
                ("bend", dim(bend)),
                ("x_hint", numbers(x_hint)),
                ("combine", combine(*c)),
            ]),
        ),
        Feature::Along {
            sketch,
            along: a,
            combine: c,
        } => (
            "along",
            object([
                ("sketch", id(*sketch)),
                ("along", along(a)),
                ("combine", combine(*c)),
            ]),
        ),
        Feature::Rib {
            sketch,
            thickness,
            flipped,
        } => (
            "rib",
            object([
                ("sketch", id(*sketch)),
                ("thickness", dim(thickness)),
                ("flipped", Value::Bool(*flipped)),
            ]),
        ),
        Feature::Loft {
            sketches,
            smooth,
            combine: c,
        } => (
            "loft",
            object([
                ("sketches", list(sketches, |s| id(*s))),
                ("smooth", Value::Bool(*smooth)),
                ("combine", combine(*c)),
            ]),
        ),
        Feature::Solid {
            body: b,
            combine: c,
        } => (
            "solid",
            object([("body", body(b)), ("combine", combine(*c))]),
        ),
        Feature::Fillet { edges, radius, to } => (
            "fillet",
            object([
                ("edges", list(edges, edge_ref)),
                ("radius", dim(radius)),
                ("to", to.as_ref().map_or(Value::Null, dim)),
            ]),
        ),
        Feature::Chamfer { edges, distance } => (
            "chamfer",
            object([
                ("edges", list(edges, edge_ref)),
                ("distance", dim(distance)),
            ]),
        ),
        Feature::Shell { open, thickness } => (
            "shell",
            object([
                ("open", list(open, face_ref)),
                ("thickness", dim(thickness)),
            ]),
        ),
        Feature::Draft {
            faces,
            neutral,
            angle,
        } => (
            "draft",
            object([
                ("faces", list(faces, face_ref)),
                ("neutral", frame(neutral)),
                ("angle", dim(angle)),
            ]),
        ),
        Feature::MoveFaces { faces, distance } => (
            "move_faces",
            object([
                ("faces", list(faces, face_ref)),
                ("distance", dim(distance)),
            ]),
        ),
        Feature::Pattern {
            features,
            layout: l,
        } => (
            "pattern",
            object([
                ("features", list(features, |f| id(*f))),
                ("layout", layout(l)),
            ]),
        ),
        Feature::Mirror { features, across } => (
            "mirror",
            object([
                ("features", list(features, |f| id(*f))),
                ("across", plane(across)),
            ]),
        ),
        Feature::Hole {
            sketch,
            points,
            hole: h,
        } => (
            "hole",
            object([
                ("sketch", id(*sketch)),
                ("points", list(points, |p| plain(p.0))),
                ("hole", hole(h)),
            ]),
        ),
        Feature::Form {
            sketch,
            height,
            draft,
            open,
        } => (
            "form",
            object([
                ("sketch", id(*sketch)),
                ("height", dim(height)),
                ("draft", dim(draft)),
                ("open", list(open, |c| plain(c.0))),
            ]),
        ),
        Feature::Flange(f) => (
            "flange",
            object([
                ("edges", list(&f.edges, edge_ref)),
                ("length", dim(&f.length)),
                ("radius", dim(&f.radius)),
                ("angle", dim(&f.angle)),
                ("insets", list(&f.insets, dim)),
                (
                    "corners",
                    match &f.corners {
                        Corners::Open => Value::Null,
                        Corners::Meet { gap } => object([("meet", dim(gap))]),
                        Corners::Over { gap } => object([("over", dim(gap))]),
                    },
                ),
                (
                    "relief",
                    f.relief.as_ref().map_or(Value::Null, |r| {
                        object([
                            ("width", dim(&r.width)),
                            ("depth", dim(&r.depth)),
                            ("round", Value::Bool(r.round)),
                        ])
                    }),
                ),
            ]),
        ),
        Feature::Thread {
            faces,
            thread: t,
            flipped,
        } => (
            "thread",
            object([
                ("faces", list(faces, face_ref)),
                ("thread", thread(t)),
                ("flipped", Value::Bool(*flipped)),
            ]),
        ),
    };
    object([(kind, v)])
}

// Reading. A file may say anything, so every number that points at something
// is checked against how much of it there is.

pub(super) fn get<'a>(v: &'a Value, name: &str) -> Read<&'a Value> {
    v.get(name)
        .filter(|v| !matches!(v, Value::Null))
        .ok_or_else(|| format!("there is no {name:?}"))
}

/// A member that may be left out.
pub(super) fn maybe<T>(v: &Value, name: &str, f: impl Fn(&Value) -> Read<T>) -> Read<Option<T>> {
    match v.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => f(v).map(Some),
    }
}

/// The name and contents of an object with one member; or a name alone.
pub(super) fn kind(v: &Value) -> Read<(&str, &Value)> {
    if let Some(s) = v.as_str() {
        return Ok((s, &Value::Null));
    }
    match v.as_object() {
        Some(o) if o.len() == 1 => Ok(o.iter().map(|(k, v)| (k.as_str(), v)).next())
            .and_then(|m| m.ok_or_else(String::new)),
        _ => Err("an object with one member was expected".into()),
    }
}

pub(super) fn read_list<T>(v: &Value, f: impl Fn(&Value) -> Read<T>) -> Read<Vec<T>> {
    v.as_array()
        .ok_or("a list was expected")?
        .iter()
        .map(f)
        .collect()
}

pub(super) fn read_bool(v: &Value) -> Read<bool> {
    v.as_bool().ok_or_else(|| "true or false expected".into())
}

pub(super) fn read_number(v: &Value) -> Read<f64> {
    v.as_number()
        .filter(|n| n.is_finite())
        .ok_or_else(|| "a number was expected".into())
}

pub(super) fn read_numbers<const N: usize>(v: &Value) -> Read<[f64; N]> {
    read_list(v, read_number)?
        .try_into()
        .map_err(|_| format!("{N} numbers were expected"))
}

/// A whole number below `end`.
pub(super) fn read_index(v: &Value, end: usize) -> Read<usize> {
    let n = read_number(v)?;
    if n < 0.0 || n.fract() != 0.0 || n >= end as f64 {
        return Err(format!("{n} is not one of {end}"));
    }
    Ok(n as usize)
}

/// What [`slots`] and [`keyed`] write.
pub(super) fn read_slots<T>(v: &Value, f: impl Fn(&Value) -> Read<T>) -> Read<Slots<T>> {
    match v {
        Value::Object(o) => {
            let one = |(k, v): (&String, &Value)| {
                let id = k.strip_prefix('#').and_then(|k| k.parse().ok());
                let id = id.filter(|i| *i < 1 << 53);
                let id: u64 = id.ok_or_else(|| format!("{k:?} is no id"))?;
                Ok(match v {
                    Value::Bool(false) => (id, None),
                    v => (id, Some(f(v)?)),
                })
            };
            o.iter().map(one).collect()
        }
        v => {
            let all = read_or_null(v, f)?.into_iter().enumerate();
            Ok(all.map(|(i, v)| (i as u64, v)).collect())
        }
    }
}

pub(super) fn read_or_null<T>(v: &Value, f: impl Fn(&Value) -> Read<T>) -> Read<Vec<Option<T>>> {
    read_list(v, |v| match v {
        Value::Null => Ok(None),
        v => f(v).map(Some),
    })
}

/// An id that is one of these.
pub(super) fn read_of<T>(v: &Value, all: &Slots<T>) -> Read<u64> {
    let id = read_any(v)?;
    match all.has(id) {
        true => Ok(id),
        false => Err(format!("there is no {id} here")),
    }
}

/// The same, or any at all if it is not known which there are.
pub(super) fn read_among<T>(v: &Value, all: Option<&Slots<T>>) -> Read<u64> {
    all.map_or_else(|| read_any(v), |all| read_of(v, all))
}

/// An id, whatever of.
pub(super) fn read_any(v: &Value) -> Read<u64> {
    read_id(v).map(|i| i.0)
}

pub(super) fn read_id(v: &Value) -> Read<FeatureId> {
    let n = read_number(v)?;
    // As far as whole numbers go in JSON.
    if n < 0.0 || n.fract() != 0.0 || n >= 9e15 {
        return Err(format!("{n} is no id"));
    }
    Ok(FeatureId(n as u64))
}

pub(super) fn read_dim(v: &Value) -> Read<Dim> {
    match v {
        Value::String(e) => Ok(Dim::Expr(e.clone())),
        _ => read_number(v)
            .map(Dim::Value)
            .map_err(|_| "a number or an expression was expected".into()),
    }
}

pub(super) fn read_frame(v: &Value) -> Read<Frame> {
    Ok(Frame {
        origin: read_numbers(get(v, "origin")?)?,
        x: read_numbers(get(v, "x")?)?,
        y: read_numbers(get(v, "y")?)?,
    })
}

fn read_combine(v: &Value) -> Read<Combine> {
    match get(v, "combine")?.as_str() {
        Some("add") => Ok(Combine::Add),
        Some("cut") => Ok(Combine::Cut),
        Some("intersect") => Ok(Combine::Intersect),
        _ => Err("\"combine\" is not add, cut or intersect".into()),
    }
}

fn read_face_name(v: &Value) -> Read<FaceName> {
    const ANY: usize = usize::MAX;
    let boxed = |v: &Value| read_face_name(v).map(Box::new);
    let part = match kind(get(v, "part")?)? {
        ("start", _) => FacePart::Start,
        ("end", _) => FacePart::End,
        ("corner", _) => FacePart::Corner,
        ("side", v) => match read_list(v, read_any)?[..] {
            [curve, piece] => FacePart::Side {
                curve: CurveId(curve),
                piece: piece as usize,
            },
            _ => return Err("a side is a curve and a piece".into()),
        },
        ("between", v) => match v.as_array().map(Vec::as_slice) {
            Some([a, b]) => FacePart::Between(boxed(a)?, boxed(b)?),
            _ => return Err("\"between\" is two faces".into()),
        },
        ("inside", v) => FacePart::Inside(boxed(v)?),
        ("thread", v) => FacePart::Thread(boxed(v)?),
        ("formed", v) => FacePart::Formed {
            curve: maybe(v, "curve", |v| read_any(v).map(CurveId))?,
            inside: read_bool(get(v, "inside")?)?,
        },
        ("given", v) => FacePart::Given(read_index(v, ANY)?),
        ("copy", v) => FacePart::Copy {
            of: boxed(get(v, "of")?)?,
            at: read_list(get(v, "at")?, |v| read_index(v, ANY))?
                .try_into()
                .map_err(|_| "a copy's place is three numbers")?,
        },
        ("hole", v) => {
            let face = get(v, "face")?.as_str();
            let mut known = HoleFace::ALL.into_iter();
            FacePart::Hole {
                point: PointId(read_any(get(v, "point")?)?),
                face: known
                    .find(|f| face == Some(hole_face(*f)))
                    .ok_or("a hole has no such face")?,
            }
        }
        (other, _) => return Err(format!("{other:?} is no part of a feature")),
    };
    Ok(FaceName {
        feature: read_id(get(v, "feature")?)?,
        part,
    })
}

pub(super) fn read_face_ref(v: &Value) -> Read<FaceRef> {
    Ok(FaceRef {
        name: read_face_name(get(v, "face")?)?,
        near: maybe(v, "near", read_numbers)?,
    })
}

pub(super) fn read_edge_ref(v: &Value) -> Read<EdgeRef> {
    Ok(EdgeRef {
        faces: read_list(get(v, "between")?, read_face_name)?
            .try_into()
            .map_err(|_| "an edge is between two faces")?,
        near: maybe(v, "near", read_numbers)?,
    })
}

/// A curve, with its radius if it is a circle.
pub(super) fn read_curve(c: &Value, points: &Slots<[f64; 2]>) -> Read<(SketchCurve, Option<f64>)> {
    let point = |v: &Value| read_of(v, points).map(PointId);
    let (kind, v) = kind(c)?;
    Ok(match (kind, v.as_array().map(Vec::as_slice)) {
        ("line", Some([a, b])) => {
            let (from, to) = (point(a)?, point(b)?);
            (SketchCurve::Line { from, to }, None)
        }
        ("circle", Some([c, r])) => {
            let center = point(c)?;
            (SketchCurve::Circle { center }, Some(read_number(r)?))
        }
        ("arc", Some([c, a, b])) => {
            let (center, from, to) = (point(c)?, point(a)?, point(b)?);
            (SketchCurve::Arc { center, from, to }, None)
        }
        _ => return Err(format!("{} is not a curve", c.to_json())),
    })
}

pub(super) fn read_constraint(
    v: &Value,
    points: &Slots<[f64; 2]>,
    curves: &Slots<(SketchCurve, Option<f64>)>,
) -> Read<Constraint> {
    let point = |v: &Value| read_of(v, points).map(PointId);
    let curve = |v: &Value| read_of(v, curves).map(CurveId);
    use Constraint as C;
    let (kind, on) = kind(v)?;
    Ok(match (kind, on.as_array().map(Vec::as_slice)) {
        ("coincident", Some([a, b])) => C::Coincident(point(a)?, point(b)?),
        ("fix", Some([p, at])) => C::Fix(point(p)?, read_numbers(at)?),
        ("level", Some([a, b])) => C::Level(point(a)?, point(b)?),
        ("plumb", Some([a, b])) => C::Plumb(point(a)?, point(b)?),
        ("parallel", Some([a, b])) => C::Parallel(curve(a)?, curve(b)?),
        ("perpendicular", Some([a, b])) => C::Perpendicular(curve(a)?, curve(b)?),
        ("equal", Some([a, b])) => C::Equal(curve(a)?, curve(b)?),
        ("on", Some([p, c])) => C::On(point(p)?, curve(c)?),
        ("midpoint", Some([p, c])) => C::Midpoint(point(p)?, curve(c)?),
        ("tangent", Some([a, b])) => C::Tangent(curve(a)?, curve(b)?),
        ("symmetric", Some([a, b, c])) => C::Symmetric(point(a)?, point(b)?, curve(c)?),
        ("distance", Some([a, b, d])) => C::Distance(point(a)?, point(b)?, read_dim(d)?),
        ("distance_x", Some([a, b, d])) => C::DistanceX(point(a)?, point(b)?, read_dim(d)?),
        ("distance_y", Some([a, b, d])) => C::DistanceY(point(a)?, point(b)?, read_dim(d)?),
        ("point_line", Some([p, c, d])) => C::PointLine(point(p)?, curve(c)?, read_dim(d)?),
        ("radius", Some([c, d])) => C::Radius(curve(c)?, read_dim(d)?),
        ("angle", Some([a, b, d])) => C::Angle(curve(a)?, curve(b)?, read_dim(d)?),
        _ => return Err(format!("{} is not a constraint", v.to_json())),
    })
}

fn read_sketch(v: &Value) -> Read<Sketch> {
    let mut s = Sketch::new();
    s.points = read_slots(get(v, "points")?, read_numbers)?;
    let curves = read_slots(get(v, "curves")?, |c| read_curve(c, &s.points))?;
    for (id, (c, radius)) in curves.iter() {
        s.put_curve(CurveId(id), *c, *radius);
    }
    let curve = |v: &Value| read_of(v, &curves).map(CurveId);
    match v.get("construction") {
        // By their ids, each with whether it is.
        Some(Value::Object(o)) => {
            for (c, yes) in read_slots(&Value::Object(o.clone()), read_bool)?.iter() {
                if !curves.has(c) {
                    return Err(format!("there is no {c} here"));
                }
                s.set_construction(CurveId(c), *yes);
            }
        }
        _ => {
            for c in maybe(v, "construction", |v| read_list(v, &curve))?.unwrap_or_default() {
                s.set_construction(c, true);
            }
        }
    }
    let read = |v: &Value| read_constraint(v, &s.points, &curves);
    s.constraints = read_slots(get(v, "constraints")?, read)?;
    Ok(s)
}

fn read_surface(v: &Value) -> Read<Surface> {
    let (kind, v) = kind(v)?;
    if kind == "nurbs" {
        let two = |name: &str| -> Read<[usize; 2]> {
            read_list(get(v, name)?, |v| read_index(v, 1 << 31))?
                .try_into()
                .map_err(|_| format!("{name:?} is two numbers"))
        };
        let ([du, dv], [nu, nv]) = (two("degree")?, two("count")?);
        let knots = |name: &str| read_list(get(v, name)?, read_number);
        let control = read_list(get(v, "control")?, read_numbers::<4>)?;
        if du == 0 || dv == 0 || nu.checked_mul(nv) != Some(control.len()) {
            return Err("a NURBS surface has the wrong number of points".into());
        }
        let s = NurbsSurface::from_homogeneous(
            du,
            dv,
            knots("knots_u")?,
            knots("knots_v")?,
            nu,
            nv,
            control,
        );
        return s
            .map(|s| Surface::Nurbs(Box::new(s)))
            .map_err(|e| e.to_string());
    }
    let at = read_numbers(get(v, "at")?)?;
    let axis = read_numbers(get(v, "axis")?)?;
    let x_dir = read_numbers(get(v, "x")?)?;
    let sizes = read_list(get(v, "sizes")?, read_number)?;
    Ok(match (kind, &sizes[..]) {
        ("plane", []) => Surface::Plane {
            origin: at,
            normal: axis,
            x_dir,
        },
        ("cylinder", &[radius]) => Surface::Cylinder {
            origin: at,
            axis,
            x_dir,
            radius,
        },
        ("sphere", &[radius]) => Surface::Sphere {
            center: at,
            axis,
            x_dir,
            radius,
        },
        ("cone", &[half_angle]) => Surface::Cone {
            apex: at,
            axis,
            x_dir,
            half_angle,
        },
        ("torus", &[major, minor]) => Surface::Torus {
            center: at,
            axis,
            x_dir,
            major,
            minor,
        },
        _ => {
            return Err(format!(
                "{kind:?} is not a surface of {} sizes",
                sizes.len()
            ))
        }
    })
}

fn read_body(v: &Value) -> Read<Body> {
    let surfaces = read_list(get(v, "surfaces")?, read_surface)?;
    let vertices = read_list(get(v, "vertices")?, read_numbers)?;
    let vertex = |v: &Value| read_index(v, vertices.len());
    // Null is none.
    let or_none = |v: &Value, end: usize| match v {
        Value::Null => Ok(usize::MAX),
        v => read_index(v, end),
    };
    let edges = read_list(get(v, "edges")?, |v| {
        let on = read_list(get(v, "surfaces")?, |v| or_none(v, surfaces.len()))?;
        let e = Edge {
            surfaces: match on[..] {
                [a, b] => (a, b),
                _ => return Err("an edge is on two surfaces".into()),
            },
            vertices: read_list(get(v, "vertices")?, vertex)?,
            closed: read_bool(get(v, "closed")?)?,
        };
        if e.vertices.is_empty() {
            return Err("an edge has no points".into());
        }
        Ok(e)
    })?;
    let ring = |v: &Value| {
        let l = TrimLoop {
            vertices: read_list(get(v, "vertices")?, |v| or_none(v, vertices.len()))?,
            uv: read_list(get(v, "uv")?, read_numbers)?,
            area: read_number(get(v, "area")?)?,
        };
        if l.vertices.len() > l.uv.len() {
            return Err("a loop has points without parameters".into());
        }
        Ok(l)
    };
    let range = |v: &Value| -> Read<(f64, f64)> {
        match v.as_array().map(Vec::as_slice) {
            Some([a, b]) => Ok((
                if matches!(a, Value::Null) {
                    f64::NEG_INFINITY
                } else {
                    read_number(a)?
                },
                if matches!(b, Value::Null) {
                    f64::INFINITY
                } else {
                    read_number(b)?
                },
            )),
            _ => Err("a range is two numbers".into()),
        }
    };
    let faces = read_list(get(v, "faces")?, |v| {
        Ok(Face {
            surface: read_index(get(v, "surface")?, surfaces.len())?,
            edges: read_list(get(v, "edges")?, |v| read_index(v, edges.len()))?,
            flipped: read_bool(get(v, "flipped")?)?,
            u_range: range(get(v, "u_range")?)?,
            v_range: range(get(v, "v_range")?)?,
            u_wraps: read_bool(get(v, "u_wraps")?)?,
            v_wraps: read_bool(get(v, "v_wraps")?)?,
            loops: maybe(v, "loops", |v| read_list(v, ring))?,
        })
    })?;
    Ok(Body::from_parts(surfaces, vertices, edges, faces))
}

fn read_plane(v: &Value) -> Read<On> {
    Ok(match kind(v)? {
        ("frame", f) => On::Frame(read_frame(f)?),
        ("face", f) => On::Face {
            face: read_face_ref(get(f, "on")?)?,
            offset: read_dim(get(f, "offset")?)?,
        },
        (other, _) => return Err(format!("{other:?} is not a plane")),
    })
}

fn read_layout(v: &Value) -> Read<Layout> {
    let row = |v: &Value| -> Read<Row> {
        Ok(Row {
            along: read_numbers(get(v, "along")?)?,
            spacing: read_dim(get(v, "spacing")?)?,
            count: read_dim(get(v, "count")?)?,
        })
    };
    Ok(match kind(v)? {
        ("grid", v) => Layout::Grid(read_list(v, row)?),
        ("round", v) => Layout::Round {
            about: read_numbers(get(v, "about")?)?,
            axis: read_numbers(get(v, "axis")?)?,
            step: read_dim(get(v, "step")?)?,
            count: read_dim(get(v, "count")?)?,
        },
        (other, _) => return Err(format!("{other:?} is not a layout")),
    })
}

fn read_mouth(v: &Value) -> Read<Mouth> {
    let (kind, v) = kind(v)?;
    let Some([a, b]) = v.as_array().map(Vec::as_slice) else {
        return Err("a hole's mouth has two sizes".into());
    };
    let (diameter, second) = (read_dim(a)?, read_dim(b)?);
    match kind {
        "counterbore" => Ok(Mouth::Counterbore {
            diameter,
            depth: second,
        }),
        "countersink" => Ok(Mouth::Countersink {
            diameter,
            angle: second,
        }),
        other => Err(format!("a hole cannot begin with {other:?}")),
    }
}

fn read_feature(v: &Value) -> Read<Feature> {
    let (kind, v) = kind(v)?;
    let d = |name: &str| get(v, name).and_then(read_dim);
    let from = |name: &str| get(v, name).and_then(read_id);
    let faces = |name: &str| read_list(get(v, name)?, read_face_ref);
    let edges = || read_list(get(v, "edges")?, read_edge_ref);
    Ok(match kind {
        "form" => Feature::Form {
            sketch: from("sketch")?,
            height: d("height")?,
            draft: d("draft")?,
            open: read_list(get(v, "open")?, |v| read_any(v).map(CurveId))?,
        },
        "flange" => Feature::Flange(Flange {
            edges: edges()?,
            length: d("length")?,
            radius: d("radius")?,
            angle: d("angle")?,
            insets: read_list(get(v, "insets")?, read_dim)?
                .try_into()
                .map_err(|_| "a flange has two insets")?,
            corners: maybe(v, "corners", |v| {
                let (how, gap) = self::kind(v)?;
                let gap = read_dim(gap)?;
                match how {
                    "meet" => Ok(Corners::Meet { gap }),
                    "over" => Ok(Corners::Over { gap }),
                    other => Err(format!("{other:?} is no corner of a flange")),
                }
            })?
            .unwrap_or_default(),
            relief: maybe(v, "relief", |v| {
                Ok(Relief {
                    width: read_dim(get(v, "width")?)?,
                    depth: read_dim(get(v, "depth")?)?,
                    round: read_bool(get(v, "round")?)?,
                })
            })?,
        }),
        "thread" => Feature::Thread {
            faces: faces("faces")?,
            thread: read_thread(get(v, "thread")?)?,
            flipped: read_bool(get(v, "flipped")?)?,
        },
        "sketch" => Feature::Sketch {
            sketch: read_sketch(get(v, "drawing")?)?,
            on: read_plane(get(v, "on")?)?,
        },
        "extrude" => Feature::Extrude {
            sketch: from("sketch")?,
            from: d("from")?,
            to: d("to")?,
            draft: d("draft")?,
            combine: read_combine(v)?,
        },
        "revolve" => Feature::Revolve {
            sketch: from("sketch")?,
            about: read_numbers(get(v, "about")?)?,
            along: read_numbers(get(v, "along")?)?,
            angle: d("angle")?,
            combine: read_combine(v)?,
        },
        "sweep" => Feature::Sweep {
            sketch: from("sketch")?,
            points: read_list(get(v, "points")?, read_numbers)?,
            bend: d("bend")?,
            x_hint: read_numbers(get(v, "x_hint")?)?,
            combine: read_combine(v)?,
        },
        "along" => Feature::Along {
            sketch: from("sketch")?,
            along: read_along(get(v, "along")?)?,
            combine: read_combine(v)?,
        },
        "rib" => Feature::Rib {
            sketch: from("sketch")?,
            thickness: d("thickness")?,
            flipped: read_bool(get(v, "flipped")?)?,
        },
        "loft" => Feature::Loft {
            sketches: read_list(get(v, "sketches")?, read_id)?,
            smooth: read_bool(get(v, "smooth")?)?,
            combine: read_combine(v)?,
        },
        "solid" => Feature::Solid {
            body: Box::new(read_body(get(v, "body")?)?),
            combine: read_combine(v)?,
        },
        "fillet" => Feature::Fillet {
            edges: edges()?,
            radius: d("radius")?,
            to: maybe(v, "to", read_dim)?,
        },
        "chamfer" => Feature::Chamfer {
            edges: edges()?,
            distance: d("distance")?,
        },
        "shell" => Feature::Shell {
            open: faces("open")?,
            thickness: d("thickness")?,
        },
        "draft" => Feature::Draft {
            faces: faces("faces")?,
            neutral: read_frame(get(v, "neutral")?)?,
            angle: d("angle")?,
        },
        "move_faces" => Feature::MoveFaces {
            faces: faces("faces")?,
            distance: d("distance")?,
        },
        "pattern" => Feature::Pattern {
            features: read_list(get(v, "features")?, read_id)?,
            layout: read_layout(get(v, "layout")?)?,
        },
        "mirror" => Feature::Mirror {
            features: read_list(get(v, "features")?, read_id)?,
            across: read_plane(get(v, "across")?)?,
        },
        "hole" => {
            let h = get(v, "hole")?;
            Feature::Hole {
                sketch: from("sketch")?,
                points: read_list(get(v, "points")?, |v| read_any(v).map(PointId))?,
                hole: Hole {
                    diameter: read_dim(get(h, "diameter")?)?,
                    depth: maybe(h, "depth", read_dim)?,
                    tip: maybe(h, "tip", read_dim)?,
                    mouth: maybe(h, "mouth", read_mouth)?.unwrap_or_default(),
                    thread: maybe(h, "thread", read_thread)?,
                },
            }
        }
        other => return Err(format!("{other:?} is not a feature known here")),
    })
}

impl History {
    /// The features as JSON, with everything needed to make the part again:
    /// their order, names and ids, dimensions as the numbers or expressions
    /// they are, and solids brought in ready made. Results are not in it, nor
    /// are the parameters, which [`Params::to_json`](crate::Params::to_json)
    /// writes.
    ///
    /// ```
    /// use threers::cad::{Feature, Frame, History, Sketch};
    /// use threers::Params;
    ///
    /// let mut s = Sketch::new();
    /// s.polygon(&[[0.0, 0.0], [3.0, 0.0], [3.0, 2.0], [0.0, 2.0]]);
    /// let mut part = History::new(1e-3);
    /// let outline = part.add("outline", Feature::sketch(s, Frame::XY));
    /// part.add("block", Feature::extrude(outline, "height"));
    /// let mut params = Params::new();
    /// params.set("height", 1.5)?;
    ///
    /// let (file, values) = (part.to_json(), params.to_json());
    ///
    /// let mut part = History::from_json(&file)?;
    /// let mut params = Params::from_json(&values)?;
    /// params.update(0.0)?;
    /// assert_eq!(part.rebuild(&params)?.body.faces().len(), 6);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn to_json(&self) -> String {
        let features = list(&self.items, |i| {
            let mut v = item_to_json(i);
            if let Some(o) = v.as_object_mut() {
                o.insert("id".into(), id(i.id));
            }
            v
        });
        object([
            ("version", index(VERSION)),
            ("tolerance", number(self.tolerance)),
            ("next", id(FeatureId(self.next))),
            ("features", features),
        ])
        .to_json()
    }

    /// Reads what [`to_json`](Self::to_json) writes. Ids are as they were, so
    /// those kept elsewhere still hold. Nothing is worked out until the next
    /// [`rebuild`](Self::rebuild), which makes the same part to the last bit.
    pub fn from_json(src: &str) -> Result<History, CadError> {
        read_history(src).map_err(CadError)
    }
}

/// A feature with its name, without its id.
pub(super) fn item_to_json(i: &Item) -> Value {
    let suppressed = i.suppressed.then_some(Value::Bool(true));
    object([
        ("name", Value::string(&i.name)),
        ("suppressed", suppressed.unwrap_or(Value::Null)),
        ("feature", feature(&i.feature)),
    ])
}

pub(super) fn read_item(id: FeatureId, v: &Value, revision: u64) -> Read<Item> {
    let name = get(v, "name")?.as_str().ok_or("its name is no text")?;
    Ok(Item {
        id,
        name: name.into(),
        feature: read_feature(get(v, "feature")?)?,
        suppressed: maybe(v, "suppressed", read_bool)?.unwrap_or(false),
        revision,
    })
}

fn read_history(src: &str) -> Read<History> {
    let v = json::parse(src)?;
    let version = read_index(get(&v, "version")?, usize::MAX)?;
    if version != VERSION {
        return Err(format!("version {version} is not one that is read here"));
    }
    let tolerance = read_number(get(&v, "tolerance")?)?;
    if tolerance <= 0.0 {
        return Err("the tolerance is not above 0".into());
    }
    let mut out = History::new(tolerance);
    out.next = read_id(get(&v, "next")?)?.0;
    let features = get(&v, "features")?.as_array();
    for (i, v) in features.ok_or("no list of features")?.iter().enumerate() {
        let name = get(v, "name")
            .and_then(|n| n.as_str().ok_or_else(|| "its name is no text".into()))
            .map_err(|m| format!("feature {i}: {m}"))?;
        let read = || -> Read<Item> {
            let id = read_id(get(v, "id")?)?;
            if out.position(id).is_some() {
                return Err("its id is another's too".into());
            }
            read_item(id, v, i as u64 + 1)
        };
        let item = read().map_err(|m| format!("{name}: {m}"))?;
        // A new feature never gets an id that is taken. Who shares a part has
        // ids of their own, by the upper half.
        if item.id.0 >> 32 == out.next >> 32 {
            out.next = out.next.max(item.id.0 + 1);
        }
        out.revision = item.revision;
        out.items.push(item);
    }
    Ok(out)
}
