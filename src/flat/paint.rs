//! Painting on a mesh with plain numbers: colours on its vertices, and how
//! much each vertex follows each joint.

use super::{fail, geometry, FlatError, Out};
use crate::brush::{Brush, ColorPainter, WeightPainter};
use crate::core::BufferAttribute;
use crate::math::{Color, Vector3};

fn brush(radius: f32, strength: f32) -> Out<Brush> {
    if !(radius > 0.0 && radius.is_finite() && strength.is_finite()) {
        return fail("a brush has a radius, and a strength that is a number");
    }
    Ok(Brush::new(radius).strength(strength))
}

fn point(p: [f32; 3]) -> Vector3 {
    Vector3::new(p[0], p[1], p[2])
}

/// Colours painted on the vertices of a mesh: [`ColorPainter`].
pub struct FlatColors(ColorPainter);

impl FlatColors {
    /// A mesh that is white all over, or has the colours given, three
    /// numbers from 0 to 1 for each vertex.
    pub fn new(positions: &[f32], indices: &[u32], colors: Option<&[f32]>) -> Out<FlatColors> {
        let mut g = geometry(positions, indices)?;
        if let Some(colors) = colors {
            if colors.len() != positions.len() {
                return fail("colours are r, g, b for each vertex");
            }
            g.set_attribute("color", BufferAttribute::new(colors.to_vec(), 3));
        }
        match ColorPainter::new(&g) {
            Ok(p) => Ok(FlatColors(p)),
            Err(e) => Err(FlatError(e.0)),
        }
    }

    /// One dab of a brush at a place on the mesh: what is within `radius`
    /// of it over the surface goes towards the colour, by `strength` at the
    /// middle and less towards the rim.
    pub fn paint(&mut self, at: [f32; 3], radius: f32, strength: f32, color: [f32; 3]) -> Out<()> {
        let brush = brush(radius, strength)?;
        let color = Color::new(color[0], color[1], color[2]);
        self.0.paint(&brush, point(at), color);
        Ok(())
    }

    /// The colours now, three numbers for each vertex.
    pub fn colors(&self, positions: &[f32], indices: &[u32]) -> Out<Vec<f32>> {
        let mut g = geometry(positions, indices)?;
        self.0.apply(&mut g);
        let colors = g.get_attribute("color").map(|a| a.array.clone());
        Ok(colors.unwrap_or_default())
    }
}

/// How much each vertex follows each joint, painted: [`WeightPainter`].
pub struct FlatWeights(WeightPainter);

impl FlatWeights {
    /// A mesh with the four joints and four weights of each vertex, as
    /// [`Skeleton::weigh`](super::Skeleton::weigh) gives them.
    pub fn new(
        positions: &[f32],
        indices: &[u32],
        joints: &[u16],
        weights: &[f32],
    ) -> Out<FlatWeights> {
        let mut g = geometry(positions, indices)?;
        let n = positions.len() / 3;
        if joints.len() != n * 4 || weights.len() != n * 4 {
            return fail("there are four joints and four weights for each vertex");
        }
        let joints = joints.iter().map(|j| f32::from(*j)).collect();
        g.set_attribute("joint", BufferAttribute::new(joints, 4));
        g.set_attribute("weight", BufferAttribute::new(weights.to_vec(), 4));
        match WeightPainter::new(&g) {
            Ok(p) => Ok(FlatWeights(p)),
            Err(e) => Err(FlatError(e.0)),
        }
    }

    /// One dab: the vertices near a place follow `joint` more, towards
    /// `value` of all they follow, and the others less.
    pub fn paint(
        &mut self,
        at: [f32; 3],
        radius: f32,
        strength: f32,
        joint: u32,
        value: f32,
    ) -> Out<()> {
        let brush = brush(radius, strength)?;
        self.0.paint(&brush, point(at), joint, value);
        Ok(())
    }

    /// Evens out how much the vertices near a place follow a joint.
    pub fn smooth(&mut self, at: [f32; 3], radius: f32, strength: f32, joint: u32) -> Out<()> {
        let brush = brush(radius, strength)?;
        self.0.smooth(&brush, point(at), joint);
        Ok(())
    }

    /// Keeps a joint's share as it is while others are painted, or lets it
    /// go again.
    pub fn lock(&mut self, joint: u32, on: bool) {
        self.0.lock(joint, on);
    }

    /// How much each vertex follows one joint, 0 to 1.
    pub fn shares(&self, joint: u32) -> Vec<f32> {
        self.0.shares(joint)
    }

    /// The four strongest joints and their weights for each vertex.
    pub fn weights(&self, positions: &[f32], indices: &[u32]) -> Out<(Vec<u16>, Vec<f32>)> {
        let mut g = geometry(positions, indices)?;
        self.0.apply(&mut g);
        let array = |n: &str| g.get_attribute(n).map(|a| a.array.clone());
        let joints = array("joint").unwrap_or_default();
        Ok((
            joints.into_iter().map(|j| j as u16).collect(),
            array("weight").unwrap_or_default(),
        ))
    }
}
