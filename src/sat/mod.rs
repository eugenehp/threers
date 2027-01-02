//! Solids in the files of the ACIS and ShapeManager kernels: SAT, which is
//! text, and SAB, its binary form. AutoCAD, Inventor, Fusion and others write
//! them, and DWG and DXF files hold them inside.
//!
//! Read are bodies with faces on planes, cylinders, cones, balls, rings and
//! splines, and edges along lines, ellipses and splines. What one kernel works
//! out from others when it loads them (a blend or an offset) is taken by the
//! spline that the file holds of it. What could not be read is named, with why.
//! [`write`] writes solids as SAT.
//!
//! ```
//! // A square plate without a thickness.
//! let text = "400 0 1 0
//! 7 example 3 1.0 24 Mon Jan 01 00:00:00 2024
//! 1 9.9999999999999995e-007 1e-010
//! body $-1 $1 $-1 $-1 #
//! lump $-1 $-1 $2 $0 #
//! shell $-1 $-1 $-1 $3 $-1 $1 #
//! face $-1 $-1 $4 $2 $-1 $5 forward double out #
//! loop $-1 $-1 $6 $3 #
//! plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #
//! coedge $-1 $7 $8 $-1 $9 forward $4 $-1 #
//! coedge $-1 $8 $6 $-1 $10 forward $4 $-1 #
//! coedge $-1 $6 $7 $-1 $11 forward $4 $-1 #
//! edge $-1 $12 $13 $6 $15 forward #
//! edge $-1 $13 $14 $7 $16 forward #
//! edge $-1 $14 $12 $8 $17 forward #
//! vertex $-1 $9 $18 #
//! vertex $-1 $9 $19 #
//! vertex $-1 $10 $20 #
//! straight-curve $-1 0 0 0 1 0 0 I I #
//! straight-curve $-1 4 0 0 -0.8 0.6 0 I I #
//! straight-curve $-1 0 3 0 0 -1 0 I I #
//! point $-1 0 0 0 #
//! point $-1 4 0 0 #
//! point $-1 0 3 0 #
//! End-of-ACIS-data ";
//! let model = threers::sat::read(text.as_bytes(), 1e-3)?;
//! assert_eq!(model.bodies[0].body.faces().len(), 1);
//! assert!(!model.bodies[0].solid);
//! assert_eq!(model.unit_mm, Some(1.0));
//! # Ok::<(), threers::sat::SatError>(())
//! ```

mod records;
mod shape;
#[cfg(test)]
mod tests;
mod write;

pub use records::SatError;
pub use write::write;

use crate::brep::Body;

/// One body of a file.
#[derive(Debug, Clone)]
pub struct SatBody {
    pub body: Body,
    pub color: Option<[f32; 3]>,
    /// Whether it is closed.
    pub solid: bool,
}

/// Something in a file that was left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SatSkipped {
    /// What kind of record, as `face` or `wire`.
    pub kind: String,
    /// Its number.
    pub record: usize,
    pub why: String,
}

/// What a file holds, in its own units.
#[derive(Debug, Clone, Default)]
pub struct SatModel {
    pub bodies: Vec<SatBody>,
    pub skipped: Vec<SatSkipped>,
    /// Millimetres in one unit, where the file says.
    pub unit_mm: Option<f64>,
    /// Its version, as 700 for 7.0.
    pub version: u32,
}

/// Reads a file, of text or binary. Edges are followed to within `tolerance`,
/// in the file's units.
pub fn read(data: &[u8], tolerance: f64) -> Result<SatModel, SatError> {
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return Err(SatError("the tolerance is no size".into()));
    }
    let file = records::parse(data)?;
    Ok(shape::model(&file, tolerance))
}
