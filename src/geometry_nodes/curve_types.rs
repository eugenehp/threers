//! Curve types: poly, Bézier (control points with left and right handles),
//! NURBS (weights and an order) and Catmull–Rom — kept as control points,
//! as Blender's are, and evaluated into poly curves where a node needs
//! the shape (Curve to Mesh, Resample, lengths, filling…).
//!
//! The type is the curve attribute `curve_type` (0 poly, 1 Bézier, 2
//! NURBS, 3 Catmull–Rom) with `resolution` (evaluated points per segment,
//! 12 when unset) and `nurbs_order` (4); handles are the point attributes
//! `handle_left` and `handle_right`, with their types in
//! `handle_type_left` and `handle_type_right` ([`HandleType`]), weights
//! `nurbs_weight`.

use super::field::{CurveContext, Field};
use super::geometry::{Column, Curves, Domain, Geometry};
use super::nodes::{rebuild_curves, CurveSample};
use crate::math::Vector3;

/// A curve's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveType {
    Poly = 0,
    Bezier = 1,
    Nurbs = 2,
    CatmullRom = 3,
}

impl CurveType {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Poly" => CurveType::Poly,
            "Bezier" | "Bézier" => CurveType::Bezier,
            "NURBS" | "Nurbs" => CurveType::Nurbs,
            "Catmull Rom" | "CatmullRom" => CurveType::CatmullRom,
            _ => return None,
        })
    }

    fn from_int(i: i32) -> Self {
        match i {
            1 => CurveType::Bezier,
            2 => CurveType::Nurbs,
            3 => CurveType::CatmullRom,
            _ => CurveType::Poly,
        }
    }
}

fn int_attr(c: &Curves, name: &str, k: usize, default: i32) -> i32 {
    match c.curve_attributes.get(name) {
        Some(col) if k < col.len() => match col.get(k).as_int() {
            0 => default,
            v => v,
        },
        _ => default,
    }
}

fn vec_attr<'a>(c: &'a Curves, name: &str) -> Option<&'a Vec<Vector3>> {
    match c.point_attributes.get(name) {
        Some(Column::Vector(v)) => Some(v),
        _ => None,
    }
}

impl Curves {
    /// Curve `k`'s type.
    pub fn curve_type(&self, k: usize) -> CurveType {
        match self.curve_attributes.get("curve_type") {
            Some(col) if k < col.len() => CurveType::from_int(col.get(k).as_int()),
            _ => CurveType::Poly,
        }
    }

    /// Whether every curve is poly, so the points are the shape.
    pub fn is_poly(&self) -> bool {
        (0..self.curves_len()).all(|k| self.curve_type(k) == CurveType::Poly)
    }

    /// Every curve as a poly curve of its evaluated points, point
    /// attributes carried along (interpolated between the control points
    /// each evaluated point lies between).
    pub fn evaluated(&self) -> Curves {
        if self.is_poly() {
            return self.clone();
        }
        let left = vec_attr(self, "handle_left");
        let right = vec_attr(self, "handle_right");
        let weights = match self.point_attributes.get("nurbs_weight") {
            Some(Column::Float(v)) => Some(v),
            _ => None,
        };
        let lists = (0..self.curves_len())
            .map(|k| {
                let idx: Vec<usize> = self.points(k).collect();
                let cyclic = self.cyclic[k];
                let res = int_attr(self, "resolution", k, 12).max(1) as usize;
                let list = match self.curve_type(k) {
                    CurveType::Poly => idx.iter().map(|&i| CurveSample::lerp(i, i, 0.0)).collect(),
                    CurveType::Bezier => self.bezier(&idx, cyclic, res, left, right),
                    CurveType::CatmullRom => self.catmull_rom(&idx, cyclic, res),
                    CurveType::Nurbs => self.nurbs(
                        &idx,
                        cyclic,
                        res,
                        int_attr(self, "nurbs_order", k, 4).max(2) as usize,
                        weights.map(|w| w.as_slice()),
                    ),
                };
                (list, cyclic, k)
            })
            .collect();
        let mut out = rebuild_curves(self, lists);
        for name in [
            "handle_left",
            "handle_right",
            "handle_type_left",
            "handle_type_right",
            "nurbs_weight",
        ] {
            out.point_attributes.remove(name);
        }
        for name in ["curve_type", "resolution", "nurbs_order"] {
            out.curve_attributes.remove(name);
        }
        out
    }

    fn segments(n: usize, cyclic: bool) -> usize {
        if cyclic && n > 2 {
            n
        } else {
            n.saturating_sub(1)
        }
    }

    fn bezier(
        &self,
        idx: &[usize],
        cyclic: bool,
        res: usize,
        left: Option<&Vec<Vector3>>,
        right: Option<&Vec<Vector3>>,
    ) -> Vec<CurveSample> {
        let n = idx.len();
        let mut out = Vec::new();
        let p = |i: usize| self.positions[i];
        let hl = |i: usize| left.map(|v| v[i]).unwrap_or_else(|| p(i));
        let hr = |i: usize| right.map(|v| v[i]).unwrap_or_else(|| p(i));
        for s in 0..Self::segments(n, cyclic) {
            let (a, b) = (idx[s], idx[(s + 1) % n]);
            let (p0, p1, p2, p3) = (p(a), hr(a), hl(b), p(b));
            for j in 0..res {
                let t = j as f32 / res as f32;
                let u = 1.0 - t;
                let at = p0 * (u * u * u)
                    + p1 * (3.0 * u * u * t)
                    + p2 * (3.0 * u * t * t)
                    + p3 * (t * t * t);
                out.push(CurveSample {
                    a,
                    b,
                    t,
                    at: Some(at),
                });
            }
        }
        if !cyclic || n <= 2 {
            let last = idx[n - 1];
            out.push(CurveSample::lerp(last, last, 0.0));
        }
        out
    }

    fn catmull_rom(&self, idx: &[usize], cyclic: bool, res: usize) -> Vec<CurveSample> {
        let n = idx.len();
        let at = |i: i64| -> Vector3 {
            let i = if cyclic {
                i.rem_euclid(n as i64)
            } else {
                i.clamp(0, n as i64 - 1)
            };
            self.positions[idx[i as usize]]
        };
        let mut out = Vec::new();
        for s in 0..Self::segments(n, cyclic) {
            let (p0, p1, p2, p3) = (
                at(s as i64 - 1),
                at(s as i64),
                at(s as i64 + 1),
                at(s as i64 + 2),
            );
            for j in 0..res {
                let t = j as f32 / res as f32;
                let (t2, t3) = (t * t, t * t * t);
                let q = (p1 * 2.0
                    + (p2 - p0) * t
                    + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
                    + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * t3)
                    * 0.5;
                out.push(CurveSample {
                    a: idx[s],
                    b: idx[(s + 1) % n],
                    t,
                    at: Some(q),
                });
            }
        }
        if !cyclic || n <= 2 {
            out.push(CurveSample::lerp(idx[n - 1], idx[n - 1], 0.0));
        }
        out
    }

    /// A rational B-spline: clamped (through its end points) when open,
    /// uniform and wrapped when cyclic.
    fn nurbs(
        &self,
        idx: &[usize],
        cyclic: bool,
        res: usize,
        order: usize,
        weights: Option<&[f32]>,
    ) -> Vec<CurveSample> {
        let n = idx.len();
        if n < 2 {
            return idx.iter().map(|&i| CurveSample::lerp(i, i, 0.0)).collect();
        }
        let k = order.min(if cyclic { n + 1 } else { n });
        // Control points (and their source indices), wrapped when cyclic.
        let mut ctrl: Vec<usize> = idx.to_vec();
        if cyclic {
            ctrl.extend(idx.iter().take(k - 1));
        }
        let m = ctrl.len();
        let knots: Vec<f32> = if cyclic {
            (0..m + k).map(|i| i as f32).collect()
        } else {
            (0..m + k)
                .map(|i| {
                    if i < k {
                        0.0
                    } else if i >= m {
                        (m - k + 1) as f32
                    } else {
                        (i - k + 1) as f32
                    }
                })
                .collect()
        };
        let (u0, u1) = (knots[k - 1], knots[m]);
        let w = |i: usize| weights.map(|v| v[i]).filter(|w| *w > 0.0).unwrap_or(1.0);
        let segments = Self::segments(n, cyclic);
        let count = segments * res + usize::from(!cyclic);
        let mut out = Vec::with_capacity(count);
        for s in 0..count {
            let t = s as f32 / (segments * res) as f32;
            let u = (u0 + (u1 - u0) * t).min(u1 - 1e-6).max(u0);
            // Cox–de Boor, order 1 up to k.
            let mut basis: Vec<f32> = (0..m + k - 1)
                .map(|i| {
                    if knots[i] <= u && u < knots[i + 1] {
                        1.0
                    } else {
                        0.0
                    }
                })
                .collect();
            for d in 2..=k {
                for i in 0..m + k - d {
                    let l = if knots[i + d - 1] > knots[i] {
                        (u - knots[i]) / (knots[i + d - 1] - knots[i]) * basis[i]
                    } else {
                        0.0
                    };
                    let r = if knots[i + d] > knots[i + 1] {
                        (knots[i + d] - u) / (knots[i + d] - knots[i + 1]) * basis[i + 1]
                    } else {
                        0.0
                    };
                    basis[i] = l + r;
                }
            }
            let mut sum = Vector3::ZERO;
            let mut wsum = 0.0;
            for i in 0..m {
                let b = basis[i] * w(ctrl[i]);
                sum = sum + self.positions[ctrl[i]] * b;
                wsum += b;
            }
            let at = if wsum > 0.0 {
                sum * (1.0 / wsum)
            } else {
                self.positions[ctrl[0]]
            };
            // Attributes between the control points the parameter is
            // between, by position along the curve.
            let f = t * segments as f32;
            let a = (f.floor() as usize).min(n - 1);
            let b = if cyclic {
                (a + 1) % n
            } else {
                (a + 1).min(n - 1)
            };
            out.push(CurveSample {
                a: idx[a],
                b: idx[b],
                t: f - a as f32,
                at: Some(at),
            });
        }
        out
    }

    /// Handles placed automatically, as Blender's Auto handles: along the
    /// line through the neighbours, a third of the way to each.
    pub fn auto_handles(&self, k: usize) -> (Vec<Vector3>, Vec<Vector3>) {
        let idx: Vec<usize> = self.points(k).collect();
        let n = idx.len();
        let p = |j: i64| -> Vector3 {
            let j = if self.cyclic[k] {
                j.rem_euclid(n as i64)
            } else {
                j.clamp(0, n as i64 - 1)
            };
            self.positions[idx[j as usize]]
        };
        let mut left = Vec::with_capacity(n);
        let mut right = Vec::with_capacity(n);
        for j in 0..n as i64 {
            let (prev, here, next) = (p(j - 1), p(j), p(j + 1));
            let dir = (next - prev).normalize();
            let dir = if dir.length() > 0.0 {
                dir
            } else {
                Vector3::RIGHT
            };
            left.push(here - dir * (here.distance_to(prev) / 3.0));
            right.push(here + dir * (here.distance_to(next) / 3.0));
        }
        (left, right)
    }
}

/// The geometry with its curves evaluated to poly curves (unchanged when
/// they already are).
pub fn poly(geometry: &Geometry) -> std::borrow::Cow<'_, Geometry> {
    match &geometry.curves {
        Some(c) if !c.is_poly() => {
            let mut g = geometry.clone();
            g.curves = Some(c.evaluated());
            std::borrow::Cow::Owned(g)
        }
        _ => std::borrow::Cow::Borrowed(geometry),
    }
}

fn set_curve_int(c: &mut Curves, name: &str, sel: &[bool], value: impl Fn(usize) -> i32) {
    let mut col: Vec<i32> = match c.curve_attributes.get(name) {
        Some(col) => col.values().iter().map(|v| v.as_int()).collect(),
        None => vec![0; c.curves_len()],
    };
    for k in 0..col.len() {
        if sel[k] {
            col[k] = value(k);
        }
    }
    c.curve_attributes
        .insert(name.into(), Column::Int(col.into()));
}

/// Set Spline Type: the selected curves made `kind`. Their control points
/// stay; becoming Bézier gives them automatic handles.
pub fn set_spline_type(geometry: &Geometry, selection: &Field, kind: CurveType) -> Geometry {
    let mut g = geometry.clone();
    let Some(c) = &mut g.curves else {
        return g;
    };
    let sel: Vec<bool> = selection
        .evaluate(&CurveContext {
            curves: c,
            domain: Domain::Curve,
        })
        .iter()
        .map(|v| v.as_bool())
        .collect();
    if kind == CurveType::Bezier {
        let n = c.positions.len();
        let mut left = vec_attr(c, "handle_left")
            .cloned()
            .unwrap_or_else(|| c.positions.to_vec());
        let mut right = vec_attr(c, "handle_right")
            .cloned()
            .unwrap_or_else(|| c.positions.to_vec());
        left.resize(n, Vector3::ZERO);
        right.resize(n, Vector3::ZERO);
        for k in (0..c.curves_len()).filter(|&k| sel[k] && c.curve_type(k) != CurveType::Bezier) {
            let (l, r) = c.auto_handles(k);
            for (j, i) in c.points(k).enumerate() {
                left[i] = l[j];
                right[i] = r[j];
            }
        }
        c.point_attributes
            .insert("handle_left".into(), Column::Vector(left.into()));
        c.point_attributes
            .insert("handle_right".into(), Column::Vector(right.into()));
        // The new handles are Auto: they follow the points from now on.
        for name in ["handle_type_left", "handle_type_right"] {
            let mut col = int_column(c, name);
            col.resize(n, 0);
            for k in (0..c.curves_len()).filter(|&k| sel[k] && c.curve_type(k) != CurveType::Bezier)
            {
                for i in c.points(k) {
                    col[i] = HandleType::Auto as i32;
                }
            }
            c.point_attributes
                .insert(name.into(), Column::Int(col.into()));
        }
    }
    set_curve_int(c, "curve_type", &sel, |_| kind as i32);
    g
}

/// Set Spline Cyclic: the selected curves closed (or opened).
pub fn set_spline_cyclic(geometry: &Geometry, selection: &Field, cyclic: &Field) -> Geometry {
    let mut g = geometry.clone();
    let Some(c) = &mut g.curves else {
        return g;
    };
    let ctx = CurveContext {
        curves: c,
        domain: Domain::Curve,
    };
    let sel: Vec<bool> = selection
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_bool())
        .collect();
    let new: Vec<bool> = cyclic.evaluate(&ctx).iter().map(|v| v.as_bool()).collect();
    for k in 0..c.cyclic.len() {
        if sel[k] {
            c.cyclic[k] = new[k];
        }
    }
    g
}

/// Set Spline Resolution: evaluated points per segment of the selected
/// curves.
pub fn set_spline_resolution(
    geometry: &Geometry,
    selection: &Field,
    resolution: &Field,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(c) = &mut g.curves else {
        return g;
    };
    let ctx = CurveContext {
        curves: c,
        domain: Domain::Curve,
    };
    let sel: Vec<bool> = selection
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_bool())
        .collect();
    let res: Vec<i32> = resolution
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_int().clamp(1, 1024))
        .collect();
    set_curve_int(c, "resolution", &sel, |k| res[k]);
    g
}

/// How a Bézier handle is placed, as Blender's handle types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleType {
    /// Where it was put.
    Free = 0,
    /// Smooth through the neighbours: along the line between them, a third
    /// of the way to each — recomputed when the points move.
    Auto = 1,
    /// Straight at its neighbour, a third of the way: corners.
    Vector = 2,
    /// Opposite the other handle, keeping its own length.
    Align = 3,
}

impl HandleType {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Free" => HandleType::Free,
            "Auto" => HandleType::Auto,
            "Vector" => HandleType::Vector,
            "Align" | "Aligned" => HandleType::Align,
            _ => return None,
        })
    }

    fn from_int(i: i32) -> Self {
        match i {
            1 => HandleType::Auto,
            2 => HandleType::Vector,
            3 => HandleType::Align,
            _ => HandleType::Free,
        }
    }
}

fn int_column(c: &Curves, name: &str) -> Vec<i32> {
    match c.point_attributes.get(name) {
        Some(col) => col.values().iter().map(|v| v.as_int()).collect(),
        None => vec![0; c.positions.len()],
    }
}

/// Every Bézier curve's Auto, Vector and Align handles placed from its
/// points (and Align from the opposite handle); Free ones left.
pub fn update_handles(c: &mut Curves) {
    if !c.point_attributes.contains_key("handle_type_left")
        && !c.point_attributes.contains_key("handle_type_right")
    {
        return;
    }
    let tl = int_column(c, "handle_type_left");
    let tr = int_column(c, "handle_type_right");
    let mut left = vec_attr(c, "handle_left")
        .cloned()
        .unwrap_or_else(|| c.positions.to_vec());
    let mut right = vec_attr(c, "handle_right")
        .cloned()
        .unwrap_or_else(|| c.positions.to_vec());
    for k in 0..c.curves_len() {
        if c.curve_type(k) != CurveType::Bezier {
            continue;
        }
        let idx: Vec<usize> = c.points(k).collect();
        let n = idx.len();
        let (auto_l, auto_r) = c.auto_handles(k);
        let neighbour = |j: usize, step: i64| -> Vector3 {
            let m = j as i64 + step;
            let m = if c.cyclic[k] {
                m.rem_euclid(n as i64)
            } else {
                m.clamp(0, n as i64 - 1)
            };
            c.positions[idx[m as usize]]
        };
        for (j, &i) in idx.iter().enumerate() {
            let p = c.positions[i];
            let (a, b) = (HandleType::from_int(tl[i]), HandleType::from_int(tr[i]));
            match a {
                HandleType::Auto => left[i] = auto_l[j],
                HandleType::Vector => left[i] = p + (neighbour(j, -1) - p) * (1.0 / 3.0),
                _ => {}
            }
            match b {
                HandleType::Auto => right[i] = auto_r[j],
                HandleType::Vector => right[i] = p + (neighbour(j, 1) - p) * (1.0 / 3.0),
                _ => {}
            }
            // Align: opposite the other handle, its own length kept; both
            // aligned, they meet on the line between them.
            let (dl, dr) = (left[i] - p, right[i] - p);
            match (a == HandleType::Align, b == HandleType::Align) {
                (true, true) => {
                    let dir = (dr - dl).normalize();
                    if dir.length() > 0.0 {
                        left[i] = p - dir * dl.length();
                        right[i] = p + dir * dr.length();
                    }
                }
                (true, false) if dr.length() > 0.0 => left[i] = p - dr.normalize() * dl.length(),
                (false, true) if dl.length() > 0.0 => right[i] = p - dl.normalize() * dr.length(),
                _ => {}
            }
        }
    }
    c.point_attributes
        .insert("handle_left".into(), Column::Vector(left.into()));
    c.point_attributes
        .insert("handle_right".into(), Column::Vector(right.into()));
}

/// Set Handle Type: the selected points' left, right or both handles made
/// `kind`, and placed accordingly.
pub fn set_handle_type(
    geometry: &Geometry,
    selection: &Field,
    side: HandleSide,
    kind: HandleType,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(c) = &mut g.curves else {
        return g;
    };
    let sel: Vec<bool> = selection
        .evaluate(&CurveContext {
            curves: c,
            domain: Domain::Point,
        })
        .iter()
        .map(|v| v.as_bool())
        .collect();
    for (name, on) in [
        ("handle_type_left", side != HandleSide::Right),
        ("handle_type_right", side != HandleSide::Left),
    ] {
        if !on {
            continue;
        }
        let mut col = int_column(c, name);
        for i in 0..col.len() {
            if sel[i] {
                col[i] = kind as i32;
            }
        }
        c.point_attributes
            .insert(name.into(), Column::Int(col.into()));
    }
    update_handles(c);
    g
}

/// Handle Type Selection: whether a point's left, right or either handle
/// is `kind`.
pub fn handle_type_selection(kind: HandleType, side: HandleSide) -> Field {
    use super::field::{Binary, Compare};
    let is = |name: &str| {
        Field::compare(
            Compare::Equal,
            Field::attribute(name),
            Field::from(kind as i32),
        )
    };
    match side {
        HandleSide::Left => is("handle_type_left"),
        HandleSide::Right => is("handle_type_right"),
        HandleSide::Both => {
            Field::binary(Binary::Or, is("handle_type_left"), is("handle_type_right"))
        }
    }
}

/// Which handle Set Handle Positions moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleSide {
    Left,
    Right,
    Both,
}

/// Set Handle Positions: the selected points' handles put at `position`
/// (when given) and moved by `offset` — the left, the right or both.
pub fn set_handle_positions(
    geometry: &Geometry,
    selection: &Field,
    side: HandleSide,
    position: Option<&Field>,
    offset: &Field,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(c) = &mut g.curves else {
        return g;
    };
    let ctx = CurveContext {
        curves: c,
        domain: Domain::Point,
    };
    let sel: Vec<bool> = selection
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_bool())
        .collect();
    let target: Option<Vec<Vector3>> =
        position.map(|p| p.evaluate(&ctx).iter().map(|v| v.as_vector()).collect());
    let off: Vec<Vector3> = offset
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_vector())
        .collect();
    for (name, type_name, moved) in [
        ("handle_left", "handle_type_left", side != HandleSide::Right),
        (
            "handle_right",
            "handle_type_right",
            side != HandleSide::Left,
        ),
    ] {
        if !moved {
            continue;
        }
        // A handle put somewhere is no longer computed: Auto becomes
        // Align — and so does an Auto partner, which then turns to face
        // it — and Vector becomes Free, as in Blender.
        if c.point_attributes.contains_key(type_name) {
            let other_name = if type_name == "handle_type_left" {
                "handle_type_right"
            } else {
                "handle_type_left"
            };
            let mut types = int_column(c, type_name);
            let mut other = int_column(c, other_name);
            for i in 0..types.len() {
                if sel[i] {
                    let was = HandleType::from_int(types[i]);
                    types[i] = match was {
                        HandleType::Auto => HandleType::Align as i32,
                        HandleType::Vector => HandleType::Free as i32,
                        t => t as i32,
                    };
                    if was == HandleType::Auto
                        && side != HandleSide::Both
                        && HandleType::from_int(other[i]) == HandleType::Auto
                    {
                        other[i] = HandleType::Align as i32;
                    }
                }
            }
            c.point_attributes
                .insert(type_name.into(), Column::Int(types.into()));
            c.point_attributes
                .insert(other_name.into(), Column::Int(other.into()));
        }
        let mut h = vec_attr(c, name)
            .cloned()
            .unwrap_or_else(|| c.positions.to_vec());
        for i in 0..h.len() {
            if sel[i] {
                if let Some(t) = &target {
                    h[i] = t[i];
                }
                h[i] = h[i] + off[i];
            }
        }
        c.point_attributes
            .insert(name.into(), Column::Vector(h.into()));
    }
    // The opposite handles of aligned pairs follow.
    align_after_move(c, side);
    g
}

/// After one side's handles were set: Align handles on the *other* side
/// turned to face them.
fn align_after_move(c: &mut Curves, moved: HandleSide) {
    if moved == HandleSide::Both {
        return;
    }
    let (fixed, follow, follow_type) = match moved {
        HandleSide::Left => ("handle_left", "handle_right", "handle_type_right"),
        _ => ("handle_right", "handle_left", "handle_type_left"),
    };
    let types = int_column(c, follow_type);
    let (Some(f), Some(mut o)) = (vec_attr(c, fixed).cloned(), vec_attr(c, follow).cloned()) else {
        return;
    };
    for i in 0..c.positions.len() {
        if HandleType::from_int(types[i]) == HandleType::Align {
            let p = c.positions[i];
            let d = f[i] - p;
            if d.length() > 0.0 {
                o[i] = p - d.normalize() * (o[i] - p).length();
            }
        }
    }
    c.point_attributes
        .insert(follow.into(), Column::Vector(o.into()));
}

/// Bézier Segment: one Bézier curve from `start` to `end`, its handles at
/// `start_handle` and `end_handle` (the others mirrored), `resolution`
/// evaluated points.
pub fn bezier_segment(
    resolution: u32,
    start: Vector3,
    start_handle: Vector3,
    end_handle: Vector3,
    end: Vector3,
) -> Geometry {
    let mut c = Curves::single(vec![start, end], false);
    c.point_attributes.insert(
        "handle_left".into(),
        Column::Vector(vec![start * 2.0 - start_handle, end_handle].into()),
    );
    c.point_attributes.insert(
        "handle_right".into(),
        Column::Vector(vec![start_handle, end * 2.0 - end_handle].into()),
    );
    c.point_attributes.insert(
        "handle_type_left".into(),
        Column::Int(vec![HandleType::Align as i32; 2].into()),
    );
    c.point_attributes.insert(
        "handle_type_right".into(),
        Column::Int(vec![HandleType::Align as i32; 2].into()),
    );
    c.curve_attributes.insert(
        "curve_type".into(),
        Column::Int(vec![CurveType::Bezier as i32].into()),
    );
    c.curve_attributes.insert(
        "resolution".into(),
        Column::Int(vec![resolution.max(1) as i32].into()),
    );
    Geometry::from_curves(c)
}
