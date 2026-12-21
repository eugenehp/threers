//! Houdini's way of placing copies: Copy to Points reads how to place each
//! copy from the target points' own attributes, by Houdini's names, rather
//! than from sockets wired into the node.
//!
//! - `orient` (a vector4 quaternion) turns the copy; without it, `N` (the
//!   `normal` attribute) points the copy's +Z, with `up` (default +Y) its
//!   +Y; without `N`, `v` (`velocity`) points +Z instead. `rot` (a
//!   quaternion) turns the copy before that.
//! - `pscale` (a float) and `scale` (a vector) scale it, together.
//! - `trans` moves it on from `P`; `pivot` is the point of the copy that
//!   lands there.
//!
//! Every other point attribute (`Cd` — `color` — above all) goes to the
//! copy, replacing the copy's own of that name.

use std::sync::Arc;

use super::geometry::{Attributes, Column, Geometry, Instances};
use super::nodes;
use crate::math::{Matrix4, Quaternion, Vector3};

/// The attributes that place a copy rather than go along with it.
const PLACING: [&str; 8] = [
    "orient", "rot", "normal", "up", "pscale", "scale", "trans", "pivot",
];

/// Copy to Points: a copy of `geometry` on every point of `points`, each
/// placed by the point's attributes (see the module). `pack` keeps them
/// as instances (Houdini's Pack and Instance); otherwise they are real
/// geometry.
pub fn copy_to_points(geometry: &Geometry, points: &Geometry, pack: bool) -> Geometry {
    let (pos, attrs): (&[Vector3], &Attributes) = if let Some(p) = &points.points {
        (&p.positions, &p.attributes)
    } else if let Some(m) = &points.mesh {
        (&m.positions, &m.point_attributes)
    } else if let Some(c) = &points.curves {
        (&c.positions, &c.point_attributes)
    } else {
        return Geometry::default();
    };
    let transforms = (0..pos.len())
        .map(|i| placement(attrs, pos[i], i))
        .collect();
    let carried: Attributes = attrs
        .iter()
        .filter(|(k, _)| !PLACING.contains(&k.as_str()))
        .map(|(k, c)| (k.clone(), c.clone()))
        .collect();
    // The point's value wins over the copy's own, as in Houdini.
    let mut source = geometry.clone();
    for name in carried.keys() {
        source = nodes::remove_named_attribute(&source, name);
    }
    let copies = Geometry::from_instances(Instances {
        references: vec![Arc::new(source)],
        reference_index: vec![0; pos.len()].into(),
        transforms,
        attributes: carried,
    });
    if pack {
        copies
    } else {
        nodes::realize_instances(&copies)
    }
}

/// Where point `i`'s copy goes: translate(P + trans) · rotate · scale ·
/// translate(−pivot).
fn placement(attrs: &Attributes, p: Vector3, i: usize) -> Matrix4 {
    let vector = |name: &str| attrs.get(name).map(|c| c.get(i).as_vector());
    let quat = |name: &str| {
        attrs
            .get(name)
            .filter(|c| matches!(c, Column::Color(_)))
            .map(|c| {
                let q = c.get(i).as_color();
                let q = Quaternion::new(q[0], q[1], q[2], q[3]);
                if q.dot(q) > 0.0 {
                    q.normalize()
                } else {
                    Quaternion::IDENTITY
                }
            })
    };
    let facing = |z: Vector3| {
        if z.length() == 0.0 {
            return Quaternion::IDENTITY;
        }
        let z = z.normalize();
        let up = vector("up")
            .filter(|u| u.length() > 0.0)
            .unwrap_or(Vector3::UP);
        let x = up.cross(z);
        if x.length() < 1e-6 {
            return Quaternion::from_unit_vectors(Vector3::new(0.0, 0.0, 1.0), z);
        }
        let x = x.normalize();
        let y = z.cross(x);
        let mut m = Matrix4::identity();
        m.elements[..3].copy_from_slice(&[x.x, x.y, x.z]);
        m.elements[4..7].copy_from_slice(&[y.x, y.y, y.z]);
        m.elements[8..11].copy_from_slice(&[z.x, z.y, z.z]);
        Quaternion::from_rotation_matrix(&m)
    };
    let orient =
        quat("orient").unwrap_or_else(|| match vector("normal").or_else(|| vector("velocity")) {
            Some(n) => facing(n),
            None => Quaternion::IDENTITY,
        });
    let rotation = match quat("rot") {
        Some(r) => orient.multiply(r),
        None => orient,
    };
    let pscale = attrs
        .get("pscale")
        .map(|c| c.get(i).as_float())
        .unwrap_or(1.0);
    let scale = vector("scale").unwrap_or(Vector3::ONE) * pscale;
    let at = p + vector("trans").unwrap_or(Vector3::ZERO);
    let m = Matrix4::compose(at, rotation, scale);
    match vector("pivot") {
        Some(pivot) => m.multiply(&Matrix4::translation(-pivot)),
        None => m,
    }
}

/// A Houdini group pattern as a selection field: what a `Selection` input
/// takes as a string in a tree, so `"top"`, `"0-9"`, `"@P.y>0"` or
/// `"* ^rim"` pick elements as they would in Houdini.
///
/// Terms, separated by spaces, are taken left to right: each adds to the
/// selection, a term starting with `^` takes away from it, and `!` turns a
/// term around.
///
/// - `name` — the boolean attribute (Houdini's group) of that name;
/// - `*` — everything;
/// - `12`, `0-9`, `0-20:2` — element numbers, a range, a range by steps;
/// - `@attr>0.5`, `@P.y<=0`, `@id==3`, `@name=2` — an attribute against a
///   number (`=` is `==`; Houdini's names, `@Cd` and `@N`, work).
impl super::field::Field {
    pub fn group(pattern: &str) -> Result<super::field::Field, String> {
        super::expr::parse(&group_formula(pattern)?, &[])
            .map_err(|e| format!("group {pattern:?}: {e}"))
    }
}

/// The pattern as a formula.
fn group_formula(pattern: &str) -> Result<String, String> {
    let mut acc: Option<String> = None;
    for raw in pattern.split_whitespace() {
        let (remove, rest) = match raw.strip_prefix('^') {
            Some(r) => (true, r),
            None => (false, raw),
        };
        let (negate, rest) = match rest.strip_prefix('!') {
            Some(r) => (true, r),
            None => (false, rest),
        };
        let term = group_term(rest).map_err(|e| format!("group {pattern:?}: {e}"))?;
        let term = if negate { format!("!({term})") } else { term };
        acc = Some(match (acc, remove) {
            (None, false) => term,
            (None, true) => "false".into(),
            (Some(a), false) => format!("({a}) || ({term})"),
            (Some(a), true) => format!("({a}) && !({term})"),
        });
    }
    Ok(acc.unwrap_or_else(|| "false".into()))
}

fn group_term(t: &str) -> Result<String, String> {
    if t == "*" {
        return Ok("true".into());
    }
    if let Some(expr) = t.strip_prefix('@') {
        let at = expr
            .find(|c: char| "=!<>".contains(c))
            .ok_or_else(|| format!("{t:?} compares nothing: use @name>value"))?;
        let (lhs, rest) = expr.split_at(at);
        let op_len = if rest.len() > 1 && rest.as_bytes()[1] == b'=' {
            2
        } else {
            1
        };
        let (op, value) = rest.split_at(op_len);
        let op = if op == "=" { "==" } else { op };
        if !["==", "!=", "<", ">", "<=", ">="].contains(&op) {
            return Err(format!("{t:?}: unknown comparison {op:?}"));
        }
        let value: f32 = value
            .trim()
            .parse()
            .map_err(|_| format!("{t:?}: {value:?} is not a number"))?;
        let (name, comp) = match lhs.split_once('.') {
            Some((n, c)) if matches!(c, "x" | "y" | "z") => (n, format!(".{c}")),
            Some((_, c)) => return Err(format!("{t:?}: no component .{c}")),
            None => (lhs, String::new()),
        };
        let field = match name {
            "P" => "P".to_string(),
            "N" => "N".to_string(),
            "ptnum" | "primnum" | "elemnum" | "vtxnum" => "i".to_string(),
            "Cd" => "@color".to_string(),
            "v" => "@velocity".to_string(),
            "" => return Err(format!("{t:?} names no attribute")),
            other if other.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                format!("@{other}")
            }
            other => return Err(format!("{other:?} is not an attribute name")),
        };
        return Ok(format!("{field}{comp} {op} {value}"));
    }
    if t.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        let (range, step) = match t.split_once(':') {
            Some((r, s)) => (
                r,
                Some(
                    s.parse::<u32>()
                        .map_err(|_| format!("{t:?}: bad step"))?
                        .max(1),
                ),
            ),
            None => (t, None),
        };
        let (lo, hi) = match range.split_once('-') {
            Some((a, b)) => (a.parse::<u32>(), b.parse::<u32>()),
            None => (range.parse::<u32>(), range.parse::<u32>()),
        };
        let (lo, hi) = (
            lo.map_err(|_| format!("{t:?} is not a number or range"))?,
            hi.map_err(|_| format!("{t:?} is not a number or range"))?,
        );
        let (lo, hi) = (lo.min(hi), lo.max(hi));
        let mut f = format!("i >= {lo} && i <= {hi}");
        if let Some(s) = step {
            f = format!("{f} && (i - {lo}) % {s} == 0");
        }
        return Ok(f);
    }
    if t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        // A group is a boolean attribute: true where it is set.
        return Ok(format!("@{t} != 0"));
    }
    Err(format!("{t:?}: groups are names, numbers, ranges, * or @attr comparisons (wildcards in names are not supported)"))
}
