//! Boolean operations on bodies.
//!
//! [`Body::boolean`] is the one way in, and the general fuse
//! ([`super::fuse`]) the one way through: it cuts every face along every
//! curve the other solid meets it in, and shares each split point and edge
//! by construction.
//!
//! It is exact or it declines: the surfaces of a result are the surfaces of
//! the inputs, unchanged, and [`Declined`] says why there is none. A boolean
//! that quietly gives a nearly right solid is worse than one that says it
//! cannot, because the error comes up later and somewhere else.
//!
//! Whether a piece is inside the other solid is asked of a point well away
//! from any surface, by ray parity against that solid's tessellation.

use crate::nurbs::v3;
use crate::nurbs::V3;

use super::body::Body;

/// Which boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BooleanOp {
    Union,
    Difference,
    Intersection,
}

/// Why a boolean declined.
///
/// Reported rather than collapsed into `None`, because "these two surfaces have
/// no closed form" and "this split needs an arrangement" call for different
/// responses — the first is inherent, the second is the next feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declined {
    /// A face pair whose surfaces have no closed-form intersection.
    NoClosedForm { face_a: usize, face_b: usize },
    /// An intersection curve crosses a face's boundary, so splitting it needs a
    /// planar subdivision in parameter space.
    NeedsArrangement { face: usize },
    /// A piece of a split face had no point that could be classified as inside
    /// or outside, so whether it belongs in the result is unknown.
    ///
    /// Dropping it instead would return a solid with a face missing — which
    /// looks like success and is not. This is the difference between a boolean
    /// that declines and one that is quietly wrong.
    UnclassifiablePiece { face: usize },
    /// The pieces were classified, but what they assemble into is not closed.
    ///
    /// The last gate before returning: whatever the cause, a result with a hole
    /// in it is worse than no result, because a caller cannot tell it is wrong.
    NotWatertight { open_edges: usize },
    /// The two surfaces *touch* along their intersection rather than crossing
    /// it, so the curve pinches to a point and two of its branches meet there.
    ///
    /// A torus with an off-axis cylinder through it is the standard case: the
    /// cylinder grazes the torus's inner equator at exactly one point, the two
    /// intersection loops meet, and the curve is no longer a manifold. Resolving
    /// it needs that point as a *node* of the curve network, with four branches
    /// leaving it, which the tracer does not produce — `settle` has no direction
    /// to step in when the normals are parallel.
    ///
    /// Reported separately because it is not a fault. Left as `NotWatertight` it
    /// reads as "the kernel built something broken" when it means "this pair is
    /// not supported yet", and those want different responses.
    TangentialContact { face_a: usize, face_b: usize },
    /// A body that is not a closed solid has no inside, so no boolean.
    NotASolid,
}

/// A boolean's result read as topology and written back as the body that
/// topology is: every edge sampled from its curve. The result itself where
/// it does not read, is not sound read, or does not come back a solid; with
/// `strict`, a panic saying which.
fn through_topo(result: Body, tolerance: f64, strict: bool) -> Body {
    let fail = |why: String| {
        if strict {
            panic!("a boolean's result did not go through topology: {why}");
        }
        if std::env::var_os("THREERS_BREP_DEBUG").is_some() {
            eprintln!("  [brep] result kept as it was: {why}");
        }
    };
    let topo = match super::topo::Topo::from_body(&result, tolerance) {
        Ok(t) => t,
        Err(e) => {
            fail(format!("{e}"));
            return result;
        }
    };
    let defects = topo.check(tolerance);
    if !defects.is_empty() {
        fail(format!("{defects:?}"));
        return result;
    }
    let back = topo.to_body(tolerance);
    if !back.is_valid_solid(tolerance) {
        fail(format!("written back with {:?}", back.defects(tolerance)));
        return result;
    }
    back
}

impl Body {
    /// Boolean this body against another, exactly or not at all.
    ///
    /// `tolerance` is used for the tessellation that answers inside/outside
    /// questions, not for the geometry — the surfaces of the result are the
    /// surfaces of the inputs, unchanged.
    pub fn boolean(&self, other: &Body, op: BooleanOp, tolerance: f64) -> Result<Body, Declined> {
        let result = self.boolean_direct(other, op, tolerance)?;
        // THREERS_BREP_TOPO turns it on from outside, for running a suite
        // through it; `strict` fails on a result that does not survive.
        let mode = std::env::var("THREERS_BREP_TOPO").ok();
        if result.faces().is_empty() || !(super::settings().through_topo || mode.is_some()) {
            return Ok(result);
        }
        let strict = mode.as_deref() == Some("strict");
        Ok(through_topo(result, tolerance, strict))
    }

    fn boolean_direct(
        &self,
        other: &Body,
        op: BooleanOp,
        tolerance: f64,
    ) -> Result<Body, Declined> {
        if !self.is_valid_solid(tolerance) || !other.is_valid_solid(tolerance) {
            // A solid only to a coarser tolerance than this, as one read
            // from a file is: its points put where its surfaces say they
            // are, it may be one at this.
            fn sound(b: &Body, tolerance: f64) -> Option<std::borrow::Cow<'_, Body>> {
                if b.is_valid_solid(tolerance) {
                    Some(std::borrow::Cow::Borrowed(b))
                } else {
                    b.healed(tolerance).map(std::borrow::Cow::Owned)
                }
            }
            return match (sound(self, tolerance), sound(other, tolerance)) {
                (Some(a), Some(b)) => a.boolean_direct(&b, op, tolerance),
                _ => Err(Declined::NotASolid),
            };
        }
        if std::env::var_os("THREERS_BREP_DEBUG").is_some() {
            let kinds = |b: &Body| {
                let mut k: Vec<&str> = b
                    .faces()
                    .iter()
                    .map(|f| b.surfaces()[f.surface].kind())
                    .collect();
                k.sort_unstable();
                k.dedup();
                k
            };
            eprintln!(
                "  [brep] boolean of {:?} with {:?}",
                kinds(self),
                kinds(other)
            );
        }
        // `None` is a face the fuse could not lay out in its parameters.
        match super::fuse::general(self, other, op, tolerance) {
            Some(Ok(body)) if body.faces().is_empty() || body.is_valid_solid(tolerance) => Ok(body),
            Some(Ok(body)) => {
                if std::env::var_os("THREERS_BREP_DEBUG").is_some() {
                    eprintln!("  [brep] not a solid: {:?}", body.defects(tolerance));
                }
                Err(Declined::NotWatertight { open_edges: 0 })
            }
            Some(Err(why)) => {
                if std::env::var_os("THREERS_BREP_DEBUG").is_some() {
                    eprintln!("  [brep] declined: {why:?}");
                }
                Err(why)
            }
            None => {
                if std::env::var_os("THREERS_BREP_DEBUG").is_some() {
                    eprintln!("  [brep] declined: a face was not laid out");
                }
                Err(Declined::NeedsArrangement { face: 0 })
            }
        }
    }

    /// This body as a triangle list, for in/out tests only.
    pub(crate) fn solid_triangles(&self, tolerance: f64) -> Vec<[V3; 3]> {
        // `refine_edges` is not optional here. Without it the edges stay at the
        // resolution the body was built at while the fills go to tolerance, the
        // two disagree, and the mesh is not closed — nine tests' worth.
        let mut body = self.clone();
        body.refine_edges(tolerance);
        let (mesh, report) = body.tessellate(tolerance);
        if !report.is_closed() {
            return Vec::new();
        }
        let Some(pos) = mesh.get_attribute("position") else {
            return Vec::new();
        };
        let Some(idx) = &mesh.index else {
            return Vec::new();
        };
        let v = |i: u32| -> V3 {
            let o = i as usize * 3;
            [
                pos.array[o] as f64,
                pos.array[o + 1] as f64,
                pos.array[o + 2] as f64,
            ]
        };
        idx.as_chunks::<3>()
            .0
            .iter()
            .map(|t| [v(t[0]), v(t[1]), v(t[2])])
            .collect()
    }
}

/// Ray parity against a closed triangle mesh.
///
/// The ray direction is irrational on purpose: an axis-aligned one hits shared
/// edges and vertices of a tessellated quadric constantly, and each such hit is
/// a coin flip on the parity.
pub(crate) fn point_in_mesh(tris: &[[V3; 3]], p: V3) -> bool {
    // An arbitrary direction, unlikely to line up with any face; its first
    // component only happens to be close to Euler's gamma.
    #[allow(clippy::approx_constant)]
    let dir = [0.577_215_66, 0.413_255_11, 0.700_113_47];
    let mut hits = 0usize;
    for t in tris {
        if let Some(d) = ray_triangle(p, dir, t)
            && d > 1e-9
        {
            hits += 1;
        }
    }
    hits % 2 == 1
}

/// Möller–Trumbore.
fn ray_triangle(origin: V3, dir: V3, t: &[V3; 3]) -> Option<f64> {
    let e1 = v3::sub(t[1], t[0]);
    let e2 = v3::sub(t[2], t[0]);
    let h = v3::cross(dir, e2);
    let a = v3::dot(e1, h);
    if a.abs() < 1e-14 {
        return None;
    }
    let f = 1.0 / a;
    let s = v3::sub(origin, t[0]);
    let u = f * v3::dot(s, h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = v3::cross(s, e1);
    let v = f * v3::dot(dir, q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(f * v3::dot(e2, q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brep::{Curve3d, Surface};

    /// Signed volume of a closed mesh, by the divergence theorem.
    fn volume(body: &Body, tolerance: f64) -> f64 {
        let mut b = body.clone();
        b.refine_edges(tolerance);
        let (mesh, report) = b.tessellate(tolerance);
        assert!(report.is_closed(), "{} open edges", report.boundary_edges);
        let pos = &mesh.get_attribute("position").unwrap().array;
        let idx = mesh.index.as_ref().unwrap();
        let v = |i: u32| -> V3 {
            let o = i as usize * 3;
            [pos[o] as f64, pos[o + 1] as f64, pos[o + 2] as f64]
        };
        idx.as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
                v3::dot(a, v3::cross(b, c)) / 6.0
            })
            .sum::<f64>()
            .abs()
    }

    fn plate_and_drill() -> (Body, Body) {
        (
            Body::cuboid([10.0, 8.0, 2.0]),
            Body::cylinder([0.0, 0.0, -3.0], [0.0, 0.0, 1.0], 2.0, 6.0),
        )
    }

    #[test]
    fn a_difference_produces_the_solid_it_should() {
        // A plate with a bore, *computed* — the same shape `Body::plate_with_hole`
        // authors, arrived at by intersecting surfaces instead of by construction.
        let (plate, drill) = plate_and_drill();
        let result = plate
            .boolean(&drill, BooleanOp::Difference, 1e-3)
            .expect("every pair has a closed form");

        assert_eq!(result.faces().len(), 7, "six walls and a bore");
        // The two faces the bore passes through are the planar ones bounded by
        // a closed edge — the seam circle. Asserted on the *edges* rather than
        // on trim loops, because a boundary an edge already describes does not
        // get a loop as well: the loop would be a fixed polyline beside an edge
        // that refines, and the two would part company.
        let holed = result
            .faces()
            .iter()
            .filter(|f| result.surfaces()[f.surface].kind() == "plane")
            .filter(|f| f.edges.iter().any(|&e| result.edges()[e].closed))
            .count();
        assert_eq!(holed, 2, "the two faces the bore passes through");

        // 10 × 8 × 2, less a bore of radius 2 through a depth of 2.
        let expected = 160.0 - std::f64::consts::PI * 4.0 * 2.0;
        let got = volume(&result, 1e-3);
        assert!(
            (got - expected).abs() / expected < 0.01,
            "volume {got}, expected {expected}"
        );
    }

    #[test]
    fn a_difference_is_watertight() {
        // The property the shared-curve sampling exists for. Each face samples
        // the seam from the *same* vertex list, so the result closes by
        // construction — sampling per face leaves a crack along every seam.
        let (plate, drill) = plate_and_drill();
        let mut result = plate.boolean(&drill, BooleanOp::Difference, 1e-3).unwrap();
        // The plate's own twelve edges, carried through, plus one shared edge
        // per seam. Every one is used by exactly two faces — that is what makes
        // the result close rather than merely line up.
        assert_eq!(result.edges().len(), 14);
        for i in 0..result.edges().len() {
            let users = result
                .faces()
                .iter()
                .filter(|f| f.edges.contains(&i))
                .count();
            assert_eq!(users, 2, "edge {i} used by {users} faces");
        }
        result.refine_edges(1e-3);
        let (_, report) = result.tessellate(1e-3);
        assert_eq!(report.carried_through, 0);
        assert!(report.is_closed(), "{} open edges", report.boundary_edges);
    }

    #[test]
    fn union_and_intersection_give_the_volumes_they_should() {
        let (plate, drill) = plate_and_drill();
        let bore = std::f64::consts::PI * 4.0 * 2.0; // the overlap
        let rod = std::f64::consts::PI * 4.0 * 6.0;

        let inter = plate
            .boolean(&drill, BooleanOp::Intersection, 1e-3)
            .expect("closed form");
        let got = volume(&inter, 1e-3);
        assert!(
            (got - bore).abs() / bore < 0.01,
            "intersection {got}, expected {bore}"
        );

        let union = plate
            .boolean(&drill, BooleanOp::Union, 1e-3)
            .expect("closed form");
        let expected = 160.0 + rod - bore;
        let got = volume(&union, 1e-3);
        assert!(
            (got - expected).abs() / expected < 0.01,
            "union {got}, expected {expected}"
        );
    }

    #[test]
    fn the_three_operations_are_consistent_with_each_other() {
        // |A| + |B| = |A ∪ B| + |A ∩ B|, which holds whatever the shapes are and
        // does not depend on any hand-computed expectation.
        let (plate, drill) = plate_and_drill();
        let a = volume(&plate, 1e-3);
        let b = volume(&drill, 1e-3);
        let u = volume(
            &plate.boolean(&drill, BooleanOp::Union, 1e-3).unwrap(),
            1e-3,
        );
        let i = volume(
            &plate
                .boolean(&drill, BooleanOp::Intersection, 1e-3)
                .unwrap(),
            1e-3,
        );
        let d = volume(
            &plate.boolean(&drill, BooleanOp::Difference, 1e-3).unwrap(),
            1e-3,
        );
        assert!(
            ((a + b) - (u + i)).abs() / (a + b) < 0.01,
            "|A|+|B| = {} but |A∪B|+|A∩B| = {}",
            a + b,
            u + i
        );
        assert!(
            (d - (a - i)).abs() / a < 0.01,
            "|A−B| = {d} but |A|−|A∩B| = {}",
            a - i
        );
    }

    #[test]
    fn a_sphere_drilled_by_a_coaxial_cylinder() {
        // A curved face split by a curved one, so the seam is not a plane cut.
        let ball = Body::sphere([0.0; 3], 3.0);
        let drill = Body::cylinder([0.0, 0.0, -5.0], [0.0, 0.0, 1.0], 1.0, 10.0);
        let result = ball
            .boolean(&drill, BooleanOp::Difference, 1e-3)
            .expect("a coaxial sphere and cylinder have a closed form");
        let mut r = result.clone();
        r.refine_edges(1e-3);
        let (_, report) = r.tessellate(1e-3);
        assert_eq!(report.carried_through, 0);

        // A sphere less a coaxial bore: the exact volume of the remainder is
        // 4/3·π·(r² − a²)^{3/2}, the "napkin ring" identity.
        let h = (9.0f64 - 1.0).sqrt();
        let expected = 4.0 / 3.0 * std::f64::consts::PI * h.powi(3);
        let got = volume(&result, 1e-3);
        assert!(
            (got - expected).abs() / expected < 0.02,
            "volume {got}, expected {expected}"
        );
    }

    #[test]
    fn a_body_that_is_not_a_solid_has_no_boolean() {
        // An open tube has no inside, so "inside the other body" is not a
        // question with an answer.
        let tube = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0);
        let mut open = tube.clone();
        open.faces_mut().truncate(1); // drop the caps
        let cube = Body::cuboid([4.0, 4.0, 4.0]);
        assert!(matches!(
            open.boolean(&cube, BooleanOp::Union, 1e-3),
            Err(Declined::NotASolid)
        ));
    }

    #[test]
    fn a_pair_without_a_closed_form_is_traced_not_fitted() {
        // A torus against a cylinder off its axis is a quartic: there is no
        // conic to name. It is *traced* — walked along `n₁ × n₂` with every
        // point driven back onto both surfaces — rather than fitted to
        // something plausible, and what matters is that the result lies on both
        // surfaces to the tolerance it claims.
        let torus = Surface::torus([0.0; 3], [0.0, 0.0, 1.0], 4.0, 1.0);
        let cyl = Surface::cylinder([4.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.5);
        let curves = super::super::intersect::march(&torus, &cyl, ([-6.0; 3], [6.0; 3]), 1e-3);
        assert!(!curves.is_empty(), "the cylinder passes through the tube");
        for c in &curves {
            let Curve3d::Sampled { points, closed } = c else {
                panic!("a quartic has no closed form to return");
            };
            assert!(closed, "the tube is entered and left");
            for p in points {
                assert!(
                    torus.distance(*p) <= 1e-6,
                    "{} off the torus",
                    torus.distance(*p)
                );
                assert!(
                    cyl.distance(*p) <= 1e-6,
                    "{} off the cylinder",
                    cyl.distance(*p)
                );
            }
        }
    }

    #[test]
    fn a_solid_with_itself() {
        // Every face coincident, every pair facing the same way. The rule says
        // one copy survives a union and an intersection, and a difference takes
        // the whole thing away — which is what these operations mean.
        let a = Body::cuboid([2.0, 2.0, 2.0]);
        let b = Body::cuboid([2.0, 2.0, 2.0]);
        assert_eq!(
            a.boolean(&b, BooleanOp::Union, 1e-3).unwrap().faces().len(),
            6
        );
        assert_eq!(
            a.boolean(&b, BooleanOp::Intersection, 1e-3)
                .unwrap()
                .faces()
                .len(),
            6
        );
        assert!(a
            .boolean(&b, BooleanOp::Difference, 1e-3)
            .unwrap()
            .faces()
            .is_empty());
    }

    #[test]
    fn ray_parity_agrees_with_the_shape_it_is_asked_about() {
        let mut body = Body::sphere([0.0; 3], 2.0);
        body.refine_edges(1e-2);
        let tris = body.solid_triangles(1e-2);
        assert!(!tris.is_empty());
        assert!(
            point_in_mesh(&tris, [0.0, 0.0, 0.0]),
            "the centre is inside"
        );
        assert!(point_in_mesh(&tris, [1.0, 0.5, -0.5]));
        assert!(!point_in_mesh(&tris, [5.0, 0.0, 0.0]), "well outside");
        assert!(!point_in_mesh(&tris, [0.0, 0.0, 3.0]));
    }
}
