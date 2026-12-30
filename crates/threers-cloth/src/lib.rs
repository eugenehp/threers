//! Woven and knitted fabric for real time.
//!
//! Small-step XPBD (Macklin, Müller and Chentanez 2016; Macklin et al. 2019):
//! many substeps a frame, one pass over the constraints in each, so a
//! stiff fabric stays stiff without a linear solve. What makes it behave
//! like a *fabric* and not a rubber sheet:
//!
//! - **The weave is orthotropic.** Every edge's stretch stiffness is the
//!   sheet's along the edge's direction in the weave, from the warp and weft
//!   tensile stiffness and the in-plane shear stiffness
//!   ([`Fabric::stiffness_at`]). Along the yarns a woven cloth hardly
//!   stretches; on the bias it gives a hundred times more easily, by
//!   shearing, which is what lets it fall into round folds over a corner.
//! - **Strain limits.** Past a few percent the yarns are straight and the
//!   fabric stops stretching; no edge along the yarns goes past
//!   [`Fabric::stretch_limit`].
//! - **Discrete-shell bending** (Grinspun et al. 2003) on the dihedral angle
//!   of every pair of triangles, weighted `3|e|²/(A₁+A₂)` so the measured
//!   bending rigidity in N·m means the same at any resolution, and different
//!   along warp and weft. Curved rest shapes keep their curvature.
//! - **Damping** as time constants, in the XPBD damping term, so it removes
//!   the motion of a constraint and not the cloth's swing as a whole.
//! - **Air.** Pressure drag through the sheet and skin friction along it,
//!   from the air's velocity relative to each triangle ([`Wind`] gusts and
//!   turbulence included): a flag flaps, a sheet falls slowly and sails.
//! - **Contact.** Planes, spheres, capsules, cylinders and rounded boxes,
//!   moving or still, with Coulomb friction against the surface's motion;
//!   and the cloth against itself (particle pairs on a hashed grid).
//! - **Tearing**: a yarn pulled past its tear strain breaks, and the
//!   triangles either side go with it.
//!
//! The presets in [`Fabric`] are real fabrics' measured magnitudes —
//! density, tensile, shear and bending stiffness — and the tests hold the
//! solver to the textile lab's own checks: Peirce's cantilever bends a strip
//! of overhang `2c` by 41.5°, drape coefficients order silk below cotton
//! below denim, and a cloth on a slope slides only past its friction angle.
//!
//! ```
//! use threers_cloth::{Cloth, Collider, Fabric, Panel, Vec3};
//!
//! // a cotton napkin dropped onto a ball
//! let mut cloth = Cloth::panel(Panel::horizontal(0.5, 0.5, 20, 20, 0.3), Fabric::COTTON);
//! cloth.add_collider(Collider::sphere(Vec3::new(0.0, 0.1, 0.0), 0.1));
//! cloth.add_collider(Collider::ground(0.0));
//! for _ in 0..120 {
//!     cloth.step(1.0 / 60.0);
//! }
//! let top = cloth.positions().iter().map(|p| p.y).fold(0.0, f32::max);
//! assert!(top > 0.19 && top < 0.22); // resting on the ball
//! ```

mod cloth;
mod collide;
mod fabric;
mod implicit;
mod math;
mod wind;

pub use cloth::{Cloth, EdgeKind, Panel, Settings, Stats};
pub use collide::{Collider, Pose, Shape};
pub use fabric::Fabric;
#[cfg(feature = "gpu")]
pub use implicit::gpu;
pub use implicit::net::NedoNet;
#[cfg(feature = "train")]
pub use implicit::train;
pub use implicit::{default_net, ImplicitSettings, ImplicitStats, Solver};
pub use math::{Frame, Vec3};
pub use wind::Wind;

#[cfg(test)]
mod implicit_tests;
#[cfg(test)]
mod tests;
