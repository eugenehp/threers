//! Reading sizes off a model: between two places picked with the pointer, or
//! of a solid, its faces and its edges.

use super::dimension::Dimension;
use super::snap::{Snap, SnapKind};
use super::vec3::{dist, sub, V3};

/// Two clicks and what is between them.
///
/// Feed it the [`Snap`] under the pointer as it moves and as it clicks;
/// [`shown`](Self::shown) is what to draw meanwhile.
#[derive(Debug, Clone, Default)]
pub struct MeasureTool {
    first: Option<Snap>,
    second: Option<Snap>,
    hover: Option<Snap>,
}

/// What is between two points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Between {
    pub from: V3,
    pub to: V3,
    pub distance: f64,
    /// Along x, y and z.
    pub delta: V3,
}

pub fn between(from: V3, to: V3) -> Between {
    Between {
        from,
        to,
        distance: dist(from, to),
        delta: sub(to, from),
    }
}

impl MeasureTool {
    pub fn new() -> Self {
        Self::default()
    }

    /// The point being measured from, for [`SnapOptions::from`](super::SnapOptions).
    pub fn from(&self) -> Option<V3> {
        self.first
            .filter(|_| self.second.is_none())
            .map(|s| s.point)
    }

    pub fn moved(&mut self, snap: Option<Snap>) {
        self.hover = snap;
    }

    /// The first click starts, the second ends, and a third starts again.
    pub fn clicked(&mut self, snap: Snap) -> Option<Between> {
        self.hover = Some(snap);
        if self.first.is_none() || self.second.is_some() {
            self.first = Some(snap);
            self.second = None;
            return None;
        }
        self.second = Some(snap);
        self.result()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// What was measured, once both ends are chosen.
    pub fn result(&self) -> Option<Between> {
        Some(between(self.first?.point, self.second?.point))
    }

    /// The dimension to draw: to the pointer until the second click.
    pub fn shown(&self) -> Option<Dimension> {
        let from = self.first?.point;
        let to = self.second.or(self.hover)?.point;
        (dist(from, to) > 0.0).then_some(Dimension::Linear {
            from,
            to,
            offset: [0.0; 3],
        })
    }

    /// What the pointer is on, for a marker.
    pub fn hover(&self) -> Option<(SnapKind, V3)> {
        self.hover.map(|s| (s.kind, s.point))
    }
}

/// A solid's volume, surface and centre of mass.
#[cfg(feature = "brep-kernel")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mass {
    pub volume: f64,
    pub area: f64,
    pub center: V3,
}

/// What an edge is and how long.
#[cfg(feature = "brep-kernel")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeSize {
    pub length: f64,
    /// Centre, axis and radius of one that is a circle or part of one.
    pub circle: Option<(V3, V3, f64)>,
}

/// Works a solid's volume, surface and centre out from its triangles at
/// `tolerance`; `None` unless they close.
#[cfg(feature = "brep-kernel")]
pub fn mass(body: &crate::brep::Body, tolerance: f64) -> Option<Mass> {
    use super::vec3::{add, cross, dot, norm, scale};
    // Its edges may be coarser than its faces are asked to be.
    let mut body = body.clone();
    body.refine_edges(tolerance);
    let (mesh, report) = body.tessellate(tolerance);
    if !report.is_closed() || report.carried_through > 0 {
        return None;
    }
    let t = super::snap::triangles(&mesh, &crate::math::Matrix4::identity());
    // From a point of its own, for the sake of one far from the origin.
    let o = t.first()?.0[0];
    let (mut volume, mut area, mut center) = (0.0, 0.0, [0.0; 3]);
    for (p, _) in &t {
        let [a, b, c] = p.map(|p| sub(p, o));
        let v = dot(a, cross(b, c)) / 6.0;
        volume += v;
        area += norm(cross(sub(b, a), sub(c, a))) / 2.0;
        center = add(center, scale(add(a, add(b, c)), v / 4.0));
    }
    (volume > 0.0).then(|| Mass {
        volume,
        area,
        center: add(o, scale(center, 1.0 / volume)),
    })
}

/// The area of one face, from its triangles at `tolerance`.
#[cfg(feature = "brep-kernel")]
pub fn face_area(body: &crate::brep::Body, face: usize, tolerance: f64) -> Option<f64> {
    use super::vec3::{cross, norm};
    body.faces().get(face)?;
    let (mesh, _, of) = body.tessellate_faces(tolerance);
    let t = super::snap::triangles(&mesh, &crate::math::Matrix4::identity());
    Some(
        t.iter()
            .zip(of)
            .filter(|(_, f)| *f as usize == face)
            .map(|((p, _), _)| norm(cross(sub(p[1], p[0]), sub(p[2], p[0]))) / 2.0)
            .sum(),
    )
}

/// How long an edge is, exactly where it is straight or a circle.
#[cfg(feature = "brep-kernel")]
pub fn edge_size(body: &crate::brep::Body, edge: usize, tolerance: f64) -> Option<EdgeSize> {
    let e = body.edges().get(edge)?;
    let p: Vec<V3> = e.vertices.iter().map(|&v| body.vertices()[v]).collect();
    let circle = super::snap::circle_of(&p, tolerance);
    let length = match circle {
        // Each chord as the arc it stands for.
        Some((_, _, r)) => p
            .windows(2)
            .map(|w| 2.0 * r * (dist(w[0], w[1]) / (2.0 * r)).min(1.0).asin())
            .sum(),
        None => p.windows(2).map(|w| dist(w[0], w[1])).sum(),
    };
    Some(EdgeSize { length, circle })
}

/// How two faces lie to each other.
#[cfg(feature = "brep-kernel")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Apart {
    /// Flat and parallel: how far apart.
    Parallel(f64),
    /// Flat, at an angle (radians, 0 to a right angle) between their planes.
    Angle(f64),
    /// Round, with parallel axes: how far apart those are.
    Axes(f64),
}

/// How far apart two flat faces are, or at what angle, or how far apart two
/// round ones' axes are. `None` for any other pair.
#[cfg(feature = "brep-kernel")]
pub fn faces_apart(body: &crate::brep::Body, a: usize, b: usize) -> Option<Apart> {
    use super::vec3::{cross, dot, norm};
    use crate::brep::Surface;
    let surface = |f: usize| Some(&body.surfaces()[body.faces().get(f)?.surface]);
    let axis = |s: &Surface| match *s {
        Surface::Cylinder { origin, axis, .. } => Some((origin, axis)),
        Surface::Cone { apex, axis, .. } => Some((apex, axis)),
        Surface::Torus { center, axis, .. } => Some((center, axis)),
        _ => None,
    };
    let (s, t) = (surface(a)?, surface(b)?);
    if let (
        Surface::Plane {
            origin: o,
            normal: n,
            ..
        },
        Surface::Plane {
            origin: q,
            normal: m,
            ..
        },
    ) = (s, t)
    {
        let angle = norm(cross(*n, *m)).atan2(dot(*n, *m).abs());
        return Some(if angle < 1e-9 {
            Apart::Parallel(dot(sub(*q, *o), *n).abs())
        } else {
            Apart::Angle(angle)
        });
    }
    let ((o, n), (q, m)) = (axis(s)?, axis(t)?);
    (norm(cross(n, m)) < 1e-9).then(|| Apart::Axes(norm(cross(sub(q, o), n))))
}
