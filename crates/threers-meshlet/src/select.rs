//! Which meshlets a view needs.
//!
//! Every meshlet carries two errors: its own, and that of the coarser
//! meshlets that would replace it. A view turns each into pixels. The right
//! level of detail for a patch of surface is the coarsest one whose error is
//! still too small to see, which is to say: a meshlet is drawn when its own
//! error is acceptable and its replacement's is not.
//!
//! That rule looks at one meshlet at a time, and yet the meshlets it picks
//! always fit together into exactly one copy of the surface. Two properties
//! of the build make that so. All the meshlets that came out of one group
//! carry that group's sphere and error as their own, and all the meshlets
//! that went into it carry the same numbers as their parent's — so "is this
//! group's error acceptable" has one answer, bit for bit, for everything on
//! either side of it. And a group's sphere contains the spheres of the
//! groups below it while its error is at least theirs, so if a group is
//! acceptable then so is everything it was made from: the answers along any
//! path up the hierarchy go from yes to no exactly once.

use crate::layout::{Meshlet, MeshletMesh};
use threers_math::{Frustum, Vector3};

/// An error in world units and the sphere it is seen through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodBounds {
    pub center: [f32; 3],
    pub radius: f32,
    pub error: f32,
}

/// How a length in the world becomes a length on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// A length `l` at distance `d` covers `l · scale / d` pixels, so
    /// `scale` is the viewport's height in pixels over `2·tan(fov_y / 2)`.
    /// Distances are clamped to `near` from below.
    Perspective { scale: f32, near: f32 },
    /// A length `l` covers `l · scale` pixels wherever it is: `scale` is the
    /// viewport's height in pixels over the view volume's height.
    Orthographic { scale: f32 },
}

/// An eye, a projection and the error, in pixels, that it will tolerate.
///
/// The eye is in the mesh's own space. For a mesh drawn with a model matrix,
/// bring the camera into mesh space with the inverse of it. If the matrix
/// scales uniformly by `s`, a perspective `scale` stays as it is, since the
/// distance in mesh space is `s` times shorter as the error is, and `near` is
/// divided by `s`. An orthographic `scale`, which no distance divides, is
/// multiplied by `s`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub eye: Vector3,
    pub projection: Projection,
    /// The largest error, in pixels, that may be left on screen. One pixel
    /// is the usual choice: below that, a coarser triangle is
    /// indistinguishable from the ones it replaced.
    pub threshold: f32,
}

impl View {
    /// A perspective camera with vertical field of view `fov_y` (radians)
    /// over a viewport `viewport_height` pixels tall.
    pub fn perspective(
        eye: Vector3,
        fov_y: f32,
        viewport_height: f32,
        near: f32,
        threshold: f32,
    ) -> Self {
        let scale = viewport_height / (2.0 * (0.5 * fov_y).tan());
        Self {
            eye,
            projection: Projection::Perspective { scale, near },
            threshold,
        }
    }

    /// An orthographic camera whose view volume is `world_height` tall, over
    /// a viewport `viewport_height` pixels tall. The eye is not used for
    /// level-of-detail selection, only for backface culling.
    pub fn orthographic(
        eye: Vector3,
        world_height: f32,
        viewport_height: f32,
        threshold: f32,
    ) -> Self {
        Self {
            eye,
            projection: Projection::Orthographic {
                scale: viewport_height / world_height,
            },
            threshold,
        }
    }

    /// The distance from the eye to the nearest point of the sphere, clamped
    /// to the near plane; 0 inside the sphere when `near` is 0.
    fn depth(&self, b: &LodBounds, near: f32) -> f64 {
        let d = [
            b.center[0] as f64 - self.eye.x as f64,
            b.center[1] as f64 - self.eye.y as f64,
            b.center[2] as f64 - self.eye.z as f64,
        ];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let depth = dist - b.radius as f64;
        // `max` would quietly replace a NaN by the near plane.
        if depth.is_nan() {
            depth
        } else {
            depth.max(near as f64).max(0.0)
        }
    }

    /// Whether an error is small enough on screen: whether, at the point of
    /// the sphere nearest the eye — where it would look largest — it covers
    /// no more than `threshold` pixels.
    ///
    /// This is the whole of level-of-detail selection, and it is written to
    /// give the same answer wherever it runs: no division (so nothing to go
    /// wrong at distance zero), and in `f64`, where the products of `f32`
    /// inputs are exact. An infinite error is never acceptable and a zero
    /// error always is, for any threshold that is not negative. A NaN
    /// anywhere makes the answer `false`.
    pub fn accepts(&self, b: &LodBounds) -> bool {
        if !b.error.is_finite() {
            return false;
        }
        match self.projection {
            Projection::Perspective { scale, near } => {
                b.error as f64 * scale as f64 <= self.threshold as f64 * self.depth(b, near)
            }
            Projection::Orthographic { scale } => {
                b.error as f64 * scale as f64 <= self.threshold as f64
            }
        }
    }

    /// The error in pixels, for display and for sorting; selection itself
    /// uses [`accepts`](Self::accepts). Infinite when the eye is inside the
    /// sphere with no near plane to keep it at a distance, unless the error
    /// is zero.
    pub fn projected_error(&self, b: &LodBounds) -> f32 {
        if b.error == 0.0 {
            return 0.0;
        }
        match self.projection {
            Projection::Perspective { scale, near } => {
                let depth = self.depth(b, near);
                if depth > 0.0 {
                    (b.error as f64 * scale as f64 / depth) as f32
                } else {
                    f32::INFINITY
                }
            }
            Projection::Orthographic { scale } => b.error * scale,
        }
    }

    /// Whether this view draws `meshlet`: its own error is acceptable and
    /// its replacement's is not. Nothing but the meshlet's own record is
    /// read, so the test can run for every meshlet at once, in any order —
    /// in a compute shader, one invocation per meshlet.
    pub fn draws(&self, meshlet: &Meshlet) -> bool {
        self.accepts(&meshlet.lod_bounds()) && !self.accepts(&meshlet.parent_lod_bounds())
    }
}

impl Meshlet {
    /// Whether every triangle of this meshlet faces away from an eye at
    /// `eye` (in mesh space), so that with backface culling on, drawing it
    /// would draw nothing. Never true for a meshlet without a usable cone.
    ///
    /// The test is `(apex − eye)·axis ≥ cutoff·|apex − eye|`. The cone's
    /// documentation in the source derives why that suffices.
    pub fn faces_away(&self, eye: Vector3) -> bool {
        if self.cone_cutoff >= 1.0 {
            return false;
        }
        let d = Vector3::new(self.cone_apex[0], self.cone_apex[1], self.cone_apex[2]) - eye;
        let axis = Vector3::new(self.cone_axis[0], self.cone_axis[1], self.cone_axis[2]);
        d.dot(axis) >= self.cone_cutoff * d.length()
    }

    /// The same for an orthographic view looking along `direction` (unit
    /// length, pointing away from the eye).
    pub fn faces_away_along(&self, direction: Vector3) -> bool {
        if self.cone_cutoff >= 1.0 {
            return false;
        }
        let axis = Vector3::new(self.cone_axis[0], self.cone_axis[1], self.cone_axis[2]);
        direction.dot(axis) >= self.cone_cutoff
    }

    /// Whether the culling sphere touches the frustum.
    pub fn in_frustum(&self, frustum: &Frustum) -> bool {
        frustum.intersects_sphere(&self.bounding_sphere())
    }
}

impl MeshletMesh {
    /// The meshlets a view draws, by index: the cut of the hierarchy at the
    /// view's threshold. Between them they cover the surface once, with no
    /// gaps and no overlaps, whatever the view.
    pub fn select(&self, view: &View) -> Vec<u32> {
        (0..self.meshlets.len() as u32)
            .filter(|&i| view.draws(&self.meshlets[i as usize]))
            .collect()
    }

    /// The cut, less the meshlets that cannot be seen: those outside
    /// `frustum` and, when `cull_backfaces` is set, those whose triangles
    /// all face away from the eye (for a perspective view; an orthographic
    /// one needs [`Meshlet::faces_away_along`] and a direction).
    pub fn select_visible(&self, view: &View, frustum: &Frustum, cull_backfaces: bool) -> Vec<u32> {
        let perspective = matches!(view.projection, Projection::Perspective { .. });
        (0..self.meshlets.len() as u32)
            .filter(|&i| {
                let m = &self.meshlets[i as usize];
                view.draws(m)
                    && m.in_frustum(frustum)
                    && !(cull_backfaces && perspective && m.faces_away(view.eye))
            })
            .collect()
    }
}
