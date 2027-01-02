//! Brushes on meshes: shaping them, and painting weights, colours and
//! textures on them.
//!
//! A [`Surface`] finds where a pointer's ray meets a mesh. [`Sculptor`] pulls,
//! smooths and pinches the mesh there, with new triangles where it is
//! stretched if [`Sculptor::detail`] says so. [`WeightPainter`] changes how a
//! skinned mesh follows its joints, [`ColorPainter`] its vertex colours and
//! [`Canvas`] its texture, across the seams between its parts.
//!
//! What is sculpted and painted can be kept in layers — [`SculptLayers`],
//! [`PaintLayers`] — and painted layers read and written as a layered image
//! file.
//!
//! All of it is in the mesh's own space: take a pointer's ray there with the
//! inverse of its `matrix_world`.
//!
//! ```
//! use threers::brush::{Brush, Sculptor, Tool};
//! use threers::{SphereGeometry, Vector3};
//!
//! let ball = SphereGeometry::new(1.0, 64, 32);
//! let mut s = Sculptor::new(&ball)?;
//! s.tool = Tool::Draw;
//! s.brush = Brush::new(0.3).strength(0.5);
//! let hit = s.surface().cast(Vector3::new(0.0, 0.0, 5.0), Vector3::new(0.0, 0.0, -1.0)).unwrap();
//! s.start(hit.at);
//! s.end();
//! let top = s.surface().cast(Vector3::new(0.0, 0.0, 5.0), Vector3::new(0.0, 0.0, -1.0)).unwrap();
//! assert!(top.at.z > 1.01);
//! s.undo();
//! # Ok::<(), threers::brush::BrushError>(())
//! ```

mod layers;
mod paint;
mod remesh;
mod sculpt;
mod surface;

pub use layers::{LayerBlend, PaintLayer, PaintLayers, SculptLayer, SculptLayers};
pub use paint::{Blend, Canvas, ColorPainter, WeightPainter};
pub use sculpt::{Sculptor, Tool};
pub use surface::{Surface, Touch};

use crate::math::Vector3;

/// Why a mesh cannot be brushed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrushError(pub String);

impl std::fmt::Display for BrushError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BrushError {}

/// How a brush weakens from its middle to its rim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Falloff {
    /// Flat in the middle and at the rim.
    #[default]
    Smooth,
    Linear,
    /// A peak in the middle.
    Sharp,
    /// As strong all over.
    Constant,
}

/// The size and strength of a brush.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Brush {
    pub radius: f32,
    /// From 0 to 1: of one touch.
    pub strength: f32,
    pub falloff: Falloff,
    /// How far it goes between two touches, as a share of its radius.
    pub spacing: f32,
    /// Also on the other side of the planes across x, y and z.
    pub mirror: [bool; 3],
}

impl Brush {
    pub fn new(radius: f32) -> Brush {
        Brush {
            radius,
            strength: 0.5,
            falloff: Falloff::default(),
            spacing: 0.25,
            mirror: [false; 3],
        }
    }

    pub fn strength(mut self, strength: f32) -> Brush {
        self.strength = strength;
        self
    }

    pub fn falloff(mut self, falloff: Falloff) -> Brush {
        self.falloff = falloff;
        self
    }

    pub fn mirror(mut self, x: bool, y: bool, z: bool) -> Brush {
        self.mirror = [x, y, z];
        self
    }

    /// How strong it is `far` from its middle, from 0 to 1.
    pub fn at(&self, far: f32) -> f32 {
        let t = 1.0 - far / self.radius.max(1e-20);
        if t <= 0.0 {
            return 0.0;
        }
        match self.falloff {
            Falloff::Smooth => t * t * (3.0 - 2.0 * t),
            Falloff::Linear => t,
            Falloff::Sharp => t * t,
            Falloff::Constant => 1.0,
        }
    }

    /// Its middle and the others that it is mirrored to, and how each was
    /// turned over.
    fn middles(&self, at: Vector3) -> Vec<(Vector3, Vector3)> {
        let mut all = vec![(at, Vector3::ONE)];
        for (k, on) in self.mirror.iter().enumerate() {
            if *on {
                let mut flip = Vector3::ONE;
                match k {
                    0 => flip.x = -1.0,
                    1 => flip.y = -1.0,
                    _ => flip.z = -1.0,
                }
                let other: Vec<_> = all
                    .iter()
                    .map(|(p, f)| (times(*p, flip), times(*f, flip)))
                    .collect();
                all.extend(other);
            }
        }
        all
    }

    /// The touches from one place to the next, without the first.
    fn steps(&self, from: Vector3, to: Vector3) -> Vec<Vector3> {
        let step = (self.radius * self.spacing).max(1e-6);
        let n = (from.distance_to(to) / step).floor().min(10_000.0) as usize;
        let way = to - from;
        (1..=n)
            .map(|i| from + way * (i as f32 * step / way.length()))
            .collect()
    }
}

fn times(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

#[cfg(test)]
mod tests;
