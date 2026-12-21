//! libccd's Minkowski portal refinement (`ccdMPRPenetration`, `mpr.c`),
//! which MuJoCo runs in place of its own convex collider under
//! `<flag nativeccd="disable"/>`, with the support function MuJoCo hands it
//! (`mjccd_support`). The comparisons against `CCD_EPS`, double precision's
//! epsilon, are libccd's.
//!
//! libccd's license:
//!
//! ```text
//! libccd
//! -------
//!
//! Copyright (c)2010-2012 Daniel Fiser <danfis@danfis.cz>,
//! Intelligent and Mobile Robotics Group, Department of Cybernetics,
//! Faculty of Electrical Engineering, Czech Technical University in Prague.
//! All rights reserved.
//!
//!
//! This work was supported by SYMBRION and REPLICATOR projects.
//! The SYMBRION project is funded by European Commission within the work
//! "Future and Emergent Technologies Proactive" under grant agreement no.
//! 216342.
//! The REPLICATOR project is funded within the work programme "Cognitive
//! Systems, Interaction, Robotics" under grant agreement no. 216240.
//! http://www.symbrion.eu/
//! http://www.replicators.eu/
//!
//!
//! Redistribution and use in source and binary forms, with or without
//! modification, are permitted provided that the following conditions are met:
//!
//!  - Redistributions of source code must retain the above copyright notice,
//!    this list of conditions and the following disclaimer.
//!
//!  - Redistributions in binary form must reproduce the above copyright
//!    notice, this list of conditions and the following disclaimer in the
//!    documentation and/or other materials provided with the distribution.
//!
//!  - Neither the name of the University nor the names of its contributors
//!    may be used to endorse or promote products derived from this software
//!    without specific prior written permission.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
//! AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//! IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
//! ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
//! LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
//! CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
//! SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
//! INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
//! CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
//! ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
//! POSSIBILITY OF SUCH DAMAGE.
//! ```

use super::gjk::{Found, Obj};
use super::math::*;

const EPS: f64 = f64::EPSILON;

/// `ccdIsZero`.
fn is_zero(x: f64) -> bool {
    x.abs() < EPS
}

/// `ccdEq`.
fn eq(a: f64, b: f64) -> bool {
    let ab = (a - b).abs();
    if ab < EPS {
        return true;
    }
    let (a, b) = (a.abs(), b.abs());
    if b > a {
        ab < EPS * b
    } else {
        ab < EPS * a
    }
}

/// `ccdVec3Eq` with the origin.
fn at_origin(a: V3) -> bool {
    eq(a[0], 0.0) && eq(a[1], 0.0) && eq(a[2], 0.0)
}

/// `ccdVec3Normalize`, which does not guard against a zero vector.
fn unit(a: V3) -> V3 {
    scl(a, 1.0 / dot(a, a).sqrt())
}

/// A point of the Minkowski difference and the objects' points it comes
/// from (`ccd_support_t`).
#[derive(Clone, Copy, Default)]
struct Point {
    v: V3,
    v1: V3,
    v2: V3,
}

/// `__ccdSupport`.
fn support(o1: &mut Obj, o2: &mut Obj, dir: V3) -> Point {
    let v1 = o1.ccd_support(dir);
    let v2 = o2.ccd_support(scl(dir, -1.0));
    Point {
        v: sub(v1, v2),
        v1,
        v2,
    }
}

/// What `discoverPortal` found.
enum Portal {
    /// The origin is outside the difference.
    Outside,
    /// The origin is on the portal's first vertex.
    Vertex,
    /// The origin is between the centre and the first vertex.
    Segment,
    Built,
}

/// The direction out of the centre, `v0`, `v1` and `v2` in the portal's
/// plane.
fn plane_dir(p: &[Point; 4]) -> V3 {
    unit(cross(sub(p[1].v, p[0].v), sub(p[2].v, p[0].v)))
}

/// `discoverPortal`: a tetrahedron from the difference's centre that the
/// ray to the origin passes through.
fn discover(o1: &mut Obj, o2: &mut Obj, p: &mut [Point; 4]) -> Portal {
    let (c1, c2) = (o1.center(), o2.center());
    p[0] = Point {
        v: sub(c1, c2),
        v1: c1,
        v2: c2,
    };
    if at_origin(p[0].v) {
        // The centre is moved off the origin.
        p[0].v = add(p[0].v, [EPS * 10.0, 0.0, 0.0]);
    }
    let mut dir = unit(scl(p[0].v, -1.0));
    p[1] = support(o1, o2, dir);
    let d = dot(p[1].v, dir);
    if is_zero(d) || d < 0.0 {
        return Portal::Outside;
    }
    dir = cross(p[0].v, p[1].v);
    if is_zero(dot(dir, dir)) {
        return if at_origin(p[1].v) {
            Portal::Vertex
        } else {
            Portal::Segment
        };
    }
    dir = unit(dir);
    p[2] = support(o1, o2, dir);
    let d = dot(p[2].v, dir);
    if is_zero(d) || d < 0.0 {
        return Portal::Outside;
    }
    dir = plane_dir(p);
    // The portal's faces look away from the origin.
    if dot(dir, p[0].v) > 0.0 {
        p.swap(1, 2);
        dir = scl(dir, -1.0);
    }
    loop {
        p[3] = support(o1, o2, dir);
        let d = dot(p[3].v, dir);
        if is_zero(d) || d < 0.0 {
            return Portal::Outside;
        }
        // The origin outside (v1, v0, v3), then outside (v3, v0, v2).
        let d = dot(cross(p[1].v, p[3].v), p[0].v);
        if d < 0.0 && !is_zero(d) {
            p[2] = p[3];
        } else {
            let d = dot(cross(p[3].v, p[2].v), p[0].v);
            if d < 0.0 && !is_zero(d) {
                p[1] = p[3];
            } else {
                return Portal::Built;
            }
        }
        dir = plane_dir(p);
    }
}

/// `portalDir`: the outward normal of the face `v1`, `v2`, `v3`.
fn portal_dir(p: &[Point; 4]) -> V3 {
    unit(cross(sub(p[2].v, p[1].v), sub(p[3].v, p[1].v)))
}

/// `portalReachTolerance`: `v4`, the support along `dir`, is no farther
/// than the tolerance beyond the portal.
fn reached(p: &[Point; 4], v4: &Point, dir: V3, tolerance: f64) -> bool {
    let (d1, d2, d3) = (dot(p[1].v, dir), dot(p[2].v, dir), dot(p[3].v, dir));
    let d4 = dot(v4.v, dir);
    let least = (d4 - d1).min(d4 - d2).min(d4 - d3);
    eq(least, tolerance) || least < tolerance
}

/// `expandPortal`: `v4` takes the place of the vertex that keeps the ray
/// to the origin inside.
fn expand(p: &mut [Point; 4], v4: Point) {
    let c = cross(v4.v, p[0].v);
    let k = if dot(p[1].v, c) > 0.0 {
        if dot(p[2].v, c) > 0.0 {
            1
        } else {
            3
        }
    } else if dot(p[3].v, c) > 0.0 {
        2
    } else {
        1
    };
    p[k] = v4;
}

/// `refinePortal`: whether the portal, pushed outward, comes to hold the
/// origin.
fn refine(o1: &mut Obj, o2: &mut Obj, p: &mut [Point; 4], tolerance: f64) -> bool {
    loop {
        let dir = portal_dir(p);
        let d = dot(dir, p[1].v);
        if is_zero(d) || d > 0.0 {
            return true;
        }
        let v4 = support(o1, o2, dir);
        let d = dot(v4.v, dir);
        if !(is_zero(d) || d > 0.0) || reached(p, &v4, dir, tolerance) {
            return false;
        }
        expand(p, v4);
    }
}

/// The squared distance from the origin to the segment `x0`, `b`, and the
/// nearest point (`ccdVec3PointSegmentDist2`).
fn segment_dist2(x0: V3, b: V3) -> (f64, V3) {
    let d = sub(b, x0);
    let t = -1.0 * dot(x0, d) / dot(d, d);
    let w = if t < 0.0 || is_zero(t) {
        x0
    } else if t > 1.0 || eq(t, 1.0) {
        b
    } else {
        add(scl(d, t), x0)
    };
    (dot(w, w), w)
}

/// The squared distance from the origin to a triangle, and the nearest
/// point (`ccdVec3PointTriDist2`).
fn triangle_dist2(x0: V3, b: V3, c: V3) -> (f64, V3) {
    let (d1, d2) = (sub(b, x0), sub(c, x0));
    let a = x0;
    let (v, w) = (dot(d1, d1), dot(d2, d2));
    let (p, q, r) = (dot(a, d1), dot(a, d2), dot(d1, d2));
    let d = w * v - r * r;
    let (s, t) = if is_zero(d) {
        (-1.0, -1.0)
    } else {
        let s = (q * r - w * p) / d;
        (s, (-s * r - q) / w)
    };
    if (is_zero(s) || s > 0.0)
        && (eq(s, 1.0) || s < 1.0)
        && (is_zero(t) || t > 0.0)
        && (eq(t, 1.0) || t < 1.0)
        && (eq(t + s, 1.0) || t + s < 1.0)
    {
        let n = add(add(x0, scl(d1, s)), scl(d2, t));
        return (dot(n, n), n);
    }
    let mut best = segment_dist2(x0, b);
    for (p, q) in [(x0, c), (b, c)] {
        let other = segment_dist2(p, q);
        if other.0 < best.0 {
            best = other;
        }
    }
    best
}

/// `findPos`: the origin's barycentric coordinates in the portal's
/// tetrahedron, on each object, and the two points' middle.
fn position(p: &[Point; 4]) -> V3 {
    let dir = portal_dir(p);
    let mut b = [
        dot(cross(p[1].v, p[2].v), p[3].v),
        dot(cross(p[3].v, p[2].v), p[0].v),
        dot(cross(p[0].v, p[1].v), p[3].v),
        dot(cross(p[2].v, p[1].v), p[0].v),
    ];
    let mut sum = b[0] + b[1] + b[2] + b[3];
    if is_zero(sum) || sum < 0.0 {
        b = [
            0.0,
            dot(cross(p[2].v, p[3].v), dir),
            dot(cross(p[3].v, p[1].v), dir),
            dot(cross(p[1].v, p[2].v), dir),
        ];
        sum = b[1] + b[2] + b[3];
    }
    let inv = 1.0 / sum;
    let (mut p1, mut p2) = ([0.0; 3], [0.0; 3]);
    for (x, b) in p.iter().zip(b) {
        p1 = add(p1, scl(x.v1, b));
        p2 = add(p2, scl(x.v2, b));
    }
    scl(add(scl(p1, inv), scl(p2, inv)), 0.5)
}

/// `_libccd_wrapper`: the one contact of two objects that overlap once each
/// is swollen by half the margin.
pub fn penetration(
    tolerance: f64,
    iterations: usize,
    o1: &mut Obj,
    o2: &mut Obj,
    margin: f64,
) -> Option<Found> {
    let mut p = [Point::default(); 4];
    let (depth, dir, pos) = match discover(o1, o2, &mut p) {
        // (Touching at a vertex has no direction, which is no contact.)
        Portal::Outside | Portal::Vertex => return None,
        // `findPenetrSegment`.
        Portal::Segment => {
            let pos = scl(add(p[1].v1, p[1].v2), 0.5);
            (dot(p[1].v, p[1].v).sqrt(), unit(p[1].v), pos)
        }
        Portal::Built => {
            if !refine(o1, o2, &mut p, tolerance) {
                return None;
            }
            // `findPenetr`.
            let mut k = 0;
            loop {
                let dir = portal_dir(&p);
                let v4 = support(o1, o2, dir);
                if reached(&p, &v4, dir, tolerance) || k > iterations {
                    break;
                }
                expand(&mut p, v4);
                k += 1;
            }
            let (d2, dir) = triangle_dist2(p[1].v, p[2].v, p[3].v);
            let depth = d2.sqrt();
            if is_zero(depth) {
                return None;
            }
            (depth, unit(dir), position(&p))
        }
    };
    if at_origin(dir) {
        return None;
    }
    Some(Found {
        dist: margin - depth,
        pos,
        normal: dir,
    })
}
