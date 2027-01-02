//! AutoCAD's `.dwg` drawings, read as what they hold: lines, curves, text,
//! blocks, hatches and solids, with their layers and colours.
//!
//! ```no_run
//! use threers::loaders::dwg::Drawing;
//!
//! let drawing = Drawing::parse(&std::fs::read("plan.dwg")?)?;
//! println!("{} layers", drawing.layers.len());
//! // Every line to be drawn, blocks put in place, within 0.01 units.
//! for s in drawing.strokes(0.01) {
//!     println!("{} points on {}", s.points.len(), drawing.layers[s.layer].name);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! [`Drawing::write`] makes a file again, in the 2000 format, which all
//! programs that know DWG read.
//!
//! Files of the 2000, 2004, 2007, 2010, 2013 and 2018 formats are read, which
//! is what AutoCAD has written since then; older ones are refused. Places are in the drawing's own units and the world's
//! coordinates, whatever plane a thing was drawn in.
//!
//! What is not read is counted in [`Drawing::skipped`] by its name: tables,
//! leaders with text, images and custom objects among them. Line types and
//! text styles are not read, nor the unit, which a file need not have.
//!
//! Solids come as the data that their kernel wrote, to give to
//! [`sat::read`](crate::sat::read).

mod bits;
mod object;
mod pages;
mod stroke;
#[cfg(test)]
mod tests;
mod woven;
mod write;

pub use stroke::Stroke;
pub use write::Written;

use std::collections::BTreeMap;

/// Why a file, or a part of one, could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DwgError(pub String);

impl std::fmt::Display for DwgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DwgError {}

fn fail<T>(m: impl Into<String>) -> Result<T, DwgError> {
    Err(DwgError(m.into()))
}

/// A drawing. Places are in its own units.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    /// The format's year: 2000, 2004, 2007, 2010, 2013 or 2018.
    pub version: u16,
    /// There is one at least.
    pub layers: Vec<Layer>,
    pub blocks: Vec<Block>,
    /// What is in model space.
    pub entities: Vec<Entity>,
    /// What is on the sheets, for all of them.
    pub paper: Vec<Entity>,
    /// What was not read, and how many of it.
    pub skipped: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    pub color: [u8; 3],
    /// Neither off nor frozen.
    pub visible: bool,
}

/// Entities drawn wherever an [`Shape::Insert`] names them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Block {
    pub name: String,
    /// The place in it that is put where the insert is.
    pub base: [f64; 3],
    pub entities: Vec<Entity>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    ByLayer,
    /// That of the insert it is drawn by.
    ByBlock,
    Rgb([u8; 3]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// Its number in the file.
    pub handle: u64,
    /// Its place in [`Drawing::layers`].
    pub layer: usize,
    pub color: Color,
    pub visible: bool,
    pub shape: Shape,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Point([f64; 3]),
    Line([f64; 3], [f64; 3]),
    /// A line without an end, one way or both.
    Ray {
        from: [f64; 3],
        way: [f64; 3],
        both: bool,
    },
    /// Circles, ellipses and arcs of them: `centre + major cos t + minor sin t`
    /// for `t` from `start` to `end`, in radians.
    Ellipse {
        center: [f64; 3],
        major: [f64; 3],
        minor: [f64; 3],
        start: f64,
        end: f64,
    },
    /// Through `points`, back to the first where closed. `bulges[i]` bends
    /// the piece after point `i` into an arc, seen from `up`: the tangent of a
    /// quarter of its sweep. Empty where all are straight.
    Polyline {
        points: Vec<[f64; 3]>,
        bulges: Vec<f64>,
        up: [f64; 3],
        closed: bool,
    },
    /// A NURBS curve; no weights where all are one.
    Spline {
        degree: usize,
        knots: Vec<f64>,
        control: Vec<[f64; 3]>,
        weights: Vec<f64>,
    },
    /// Three or four corners.
    Face(Vec<[f64; 3]>),
    Mesh {
        points: Vec<[f64; 3]>,
        faces: Vec<Vec<usize>>,
    },
    /// What is filled: one way in and out of the outlines, in one plane.
    Hatch {
        pattern: String,
        solid: bool,
        outlines: Vec<Vec<Shape>>,
        /// What the pattern is made of, where it is not solid.
        lines: Vec<HatchLine>,
    },
    Text {
        text: String,
        at: [f64; 3],
        height: f64,
        /// The way it runs.
        along: [f64; 3],
        up: [f64; 3],
        /// Left, middle or right of it is `at`: 0, 1 or 2; and its base,
        /// bottom, middle or top: 0 to 3.
        align: (u8, u8),
    },
    Insert {
        /// In [`Drawing::blocks`].
        block: usize,
        /// Where x, y and z of the block go, and its base.
        axes: [[f64; 3]; 3],
        at: [f64; 3],
        /// Columns and rows of it, and how far apart.
        grid: (u16, u16, [f64; 2]),
    },
    /// A dimension, drawn by a block that is in place as it is.
    Dimension {
        block: Option<usize>,
        /// What it says instead of its size; empty for its size.
        text: String,
        size: f64,
    },
    /// A solid, region or body, as its kernel wrote it. Empty where the file
    /// keeps none of it.
    Acis(Vec<u8>),
}

/// A family of lines beside each other that fills a hatch, in its plane.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HatchLine {
    /// The way they run, in radians.
    pub angle: f64,
    /// Where one of them begins.
    pub at: [f64; 2],
    /// From each to the next.
    pub step: [f64; 2],
    /// How long each dash is, gaps below zero; empty for a whole line.
    pub dashes: Vec<f64>,
}

impl Drawing {
    /// Reads a file.
    pub fn parse(data: &[u8]) -> Result<Drawing, DwgError> {
        let version = match data.get(..6) {
            Some(b"AC1015") => 2000,
            Some(b"AC1018") => 2004,
            Some(b"AC1024") => 2010,
            Some(b"AC1027") => 2013,
            Some(b"AC1032") => 2018,
            Some(b"AC1021") => 2007,
            Some([b'A', b'C', b'1' | b'2', ..] | [b'M', b'C' | b'D', ..]) => {
                return fail("a format before 2000 is not read");
            }
            _ => return fail("it is no DWG file"),
        };
        let sections = match version {
            2000 => pages::plain(data)?,
            2007 => woven::woven(data)?,
            _ => pages::packed(data)?,
        };
        object::drawing(version, &sections)
    }

    /// The colour a thing is drawn in, outside any block.
    pub fn color_of(&self, e: &Entity) -> [u8; 3] {
        match e.color {
            Color::Rgb(c) => c,
            Color::ByLayer => self.layers.get(e.layer).map_or([255; 3], |l| l.color),
            Color::ByBlock => [255; 3],
        }
    }
}

/// A colour by its number, 1 to 255.
fn indexed(i: u8) -> [u8; 3] {
    match i {
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        0 | 7 => [255; 3],
        8 => [128; 3],
        9 => [192; 3],
        250.. => [[51, 91, 132, 173, 214, 255][usize::from(i) - 250]; 3],
        _ => {
            // A hue each ten, five brightnesses of it, each full and pale.
            let hue = f64::from(i / 10 - 1) / 4.0;
            let light = [255.0, 165.0, 127.0, 76.0, 38.0][usize::from(i % 10 / 2)];
            let pale = if i % 2 == 1 { 0.5 } else { 0.0 };
            [0.0, 4.0, 2.0].map(|k| {
                let x = ((hue + k) % 6.0 - 3.0).abs() - 1.0;
                let x = x.clamp(0.0, 1.0);
                (light * (x + (1.0 - x) * pale)) as u8
            })
        }
    }
}
