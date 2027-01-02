//! Rhino `.3dm` files, read as what they hold: points, curves, exact
//! surfaces, solids, meshes and blocks, with their layers and materials.
//!
//! ```no_run
//! use threers::loaders::rhino::RhinoFile;
//!
//! let file = RhinoFile::parse(&std::fs::read("part.3dm")?)?;
//! println!("{} objects, {:?} metres a unit", file.objects.len(), file.metres_per_unit);
//! # let mut scene = threers::Scene::new();
//! // Everything visible, tessellated within 0.01 units.
//! file.add_to(&mut scene, 0.01);
//! // Or one solid, exactly, to cut and measure.
//! for o in &file.objects {
//!     if let threers::loaders::rhino::RhinoGeometry::Brep(b) = &o.geometry {
//!         let body = b.to_body(0.01)?;
//!         println!("{} has {} faces", o.name, body.faces().len());
//!     }
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Files of versions 2 to 8 are read. Coordinates stay as they are in the
//! file: in its units, and with `z` up as Rhino has it.
//!
//! What is not read is counted in [`RhinoFile::skipped`] by its openNURBS
//! class: lights and details among them; so is an object that could not be made
//! sense of. Of materials the colour, name
//! and transparency are read, not their textures. Render meshes stored beside
//! exact geometry are passed over: the exact geometry is what is drawn.

mod brep;
mod mesh;
mod read;
mod scene;
mod shape;
#[cfg(test)]
mod tests;

pub use brep::{RhinoBrep, RhinoEdge, RhinoFace, RhinoLoop, RhinoTrim};
pub use shape::{RhinoCurve, RhinoSurface};

use crate::core::BufferGeometry;
use crate::geometries::subdivision::Cage;
use crate::geometries::SubdivisionOptions;
use crate::math::Matrix4;
use crate::nurbs::V3;

/// Why a file, or a part of one, could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RhinoError(pub String);

impl std::fmt::Display for RhinoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RhinoError {}

fn fail<T>(m: impl Into<String>) -> Result<T, RhinoError> {
    Err(RhinoError(m.into()))
}

/// openNURBS's object and class ids, as the file stores them.
pub type RhinoId = [u8; 16];

/// A `.3dm` file (see the [module docs](self)).
#[derive(Debug, Clone, Default)]
pub struct RhinoFile {
    /// 2 to 8.
    pub version: u32,
    /// `None` where the file states no unit.
    pub metres_per_unit: Option<f64>,
    pub layers: Vec<RhinoLayer>,
    pub materials: Vec<RhinoMaterial>,
    pub blocks: Vec<RhinoBlock>,
    /// The names of the hatch patterns.
    pub patterns: Vec<String>,
    pub objects: Vec<RhinoObject>,
    /// What was not read: a class name (or id), or why, and how many times.
    pub skipped: Vec<(String, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RhinoLayer {
    pub name: String,
    pub id: RhinoId,
    /// The layer this one is under; all zero for none.
    pub parent: RhinoId,
    /// Red, green, blue, 0 to 255, sRGB.
    pub color: [u8; 3],
    pub visible: bool,
    pub material: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RhinoMaterial {
    pub name: String,
    pub diffuse: [u8; 3],
    /// 0 opaque to 1 clear.
    pub transparency: f64,
}

/// Objects drawn wherever a [`RhinoGeometry::Block`] names them.
#[derive(Debug, Clone, PartialEq)]
pub struct RhinoBlock {
    pub id: RhinoId,
    pub name: String,
    pub objects: Vec<RhinoId>,
}

#[derive(Debug, Clone)]
pub struct RhinoObject {
    pub id: RhinoId,
    pub name: String,
    pub layer: Option<usize>,
    /// The object's own colour, where it does not take its layer's.
    pub color: Option<[u8; 3]>,
    /// The object's own material, where it does not take its layer's.
    pub material: Option<usize>,
    pub visible: bool,
    /// Whether it is part of a block, and so not itself in the model.
    pub in_block: bool,
    pub geometry: RhinoGeometry,
}

#[derive(Debug, Clone)]
pub enum RhinoGeometry {
    Points(Vec<V3>),
    Curve(RhinoCurve),
    Surface(RhinoSurface),
    /// Joined, trimmed surfaces: a solid, or an open sheet. Extrusions are
    /// read as these too.
    Brep(RhinoBrep),
    Mesh(BufferGeometry),
    SubD(RhinoSubD),
    Hatch(RhinoHatch),
    /// Text, a leader or a dimension.
    Note(RhinoNote),
    /// A label that faces whoever looks.
    Dot {
        at: V3,
        text: String,
    },
    Block {
        block: RhinoId,
        transform: Matrix4,
    },
}

/// A subdivision surface: the mesh that it is smoothed from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RhinoSubD {
    pub points: Vec<V3>,
    pub faces: Vec<Vec<usize>>,
    /// Edges that stay sharp.
    pub creases: Vec<[usize; 2]>,
    /// Edges that are sharp for a while, and how much at either end.
    pub sharp: Vec<([usize; 2], [f64; 2])>,
    /// Points that stay where they are.
    pub corners: Vec<usize>,
}

impl RhinoSubD {
    /// The mesh and what is sharp in it, to refine with
    /// [`catmull_clark`](crate::geometries::subdivision::catmull_clark) or to make exact
    /// surfaces of with
    /// [`from_subdivision`](crate::nurbs::from_subdivision).
    ///
    /// An edge sharper at one end than the other is taken as what is between.
    pub fn cage(&self) -> (Cage, SubdivisionOptions) {
        let n = |i: usize| i as u32;
        let cage = Cage {
            positions: self.points.iter().map(|p| p.map(|x| x as f32)).collect(),
            counts: self.faces.iter().map(|f| n(f.len())).collect(),
            indices: self.faces.iter().flatten().map(|&i| n(i)).collect(),
        };
        let sharp = self.sharp.iter();
        let options = SubdivisionOptions {
            corners: self.corners.iter().map(|&i| n(i)).collect(),
            creases: self.creases.iter().map(|e| (n(e[0]), n(e[1]))).collect(),
            edge_sharpness: sharp
                .map(|(e, s)| (n(e[0]), n(e[1]), (0.5 * (s[0] + s[1])) as f32))
                .collect(),
            ..Default::default()
        };
        (cage, options)
    }
}

/// What is filled with a pattern, in a plane.
#[derive(Debug, Clone)]
pub struct RhinoHatch {
    pub origin: V3,
    /// The ways of x and y in its plane.
    pub x: V3,
    pub y: V3,
    /// Its name is in [`RhinoFile::patterns`].
    pub pattern: Option<usize>,
    pub scale: f64,
    pub rotation: f64,
    /// Its outlines in the plane's x and y, and whether each is a hole.
    pub loops: Vec<(bool, RhinoCurve)>,
}

impl RhinoHatch {
    /// Its outlines in space, to within `tolerance`.
    pub fn outlines(&self, tolerance: f64) -> Vec<Vec<V3>> {
        let on = |p: V3| [0, 1, 2].map(|k| self.origin[k] + self.x[k] * p[0] + self.y[k] * p[1]);
        let of = |l: &(bool, RhinoCurve)| l.1.points(tolerance).into_iter().map(on).collect();
        self.loops.iter().map(of).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    Text,
    Leader,
    Linear,
    Angular,
    /// A radius or a diameter.
    Radial,
    Ordinate,
    /// The mark at the middle of a circle.
    Center,
}

/// Text, a leader or a dimension.
#[derive(Debug, Clone, PartialEq)]
pub struct RhinoNote {
    pub kind: Written,
    /// Without its fonts and sizes. In a dimension `<>` is its size.
    pub text: String,
    pub origin: V3,
    /// The way it runs, and up from that.
    pub x: V3,
    pub y: V3,
    /// How high its letters are. Since version 6 only its style says, which is
    /// not read.
    pub height: Option<f64>,
    /// The points that a leader goes through, or that a dimension is of.
    pub points: Vec<V3>,
}
