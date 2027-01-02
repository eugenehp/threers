//! Parts drawn by dimension: constrained sketches, solids built from them,
//! a history that rebuilds when a dimension changes, and assemblies of them
//! held by mates and drawings with their dimensions. Threads, sheet metal and
//! sheets given a thickness, and checks for clashes and for how surfaces bend.
//! Beside them, what a program for drawing parts needs on screen:
//! [`SnapSet`], [`MeasureTool`], [`Dimension`] and [`SectionView`].
//!
//! Sketches and the tools on screen need no feature; solids, [`History`] and
//! [`Assembly`] need `brep-kernel`.
//!
#![cfg_attr(
    feature = "brep-kernel",
    doc = r#"
```
use threers::cad::{Feature, Frame, History, Sketch, mass};
use threers::Params;

// A square, `size` across, as high as it is wide.
let mut square = Sketch::new();
let (p, side) = square.polygon(&[[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 9.0]]);
square.fix(p[0], [0.0, 0.0]);
square.horizontal(side[0]);
square.vertical(side[1]);
square.horizontal(side[2]);
square.vertical(side[3]);
square.length(side[0], "size");
square.equal(side[0], side[1]);

let mut history = History::new(1e-3);
let outline = history.add("outline", Feature::sketch(square, Frame::XY));
history.add("block", Feature::extrude(outline, "size"));

let mut params = Params::new();
params.set("size", 2.0)?;
let part = history.rebuild(&params)?;
assert!((mass(&part.body, 1e-3).unwrap().volume - 8.0).abs() < 1e-6);

params.set("size", 3.0)?;
let part = history.rebuild(&params)?;
assert!((mass(&part.body, 1e-3).unwrap().volume - 27.0).abs() < 1e-6);
# Ok::<(), Box<dyn std::error::Error>>(())
```
"#
)]

#[cfg(feature = "brep-kernel")]
mod along;
#[cfg(all(test, feature = "brep-kernel"))]
mod along_tests;
#[cfg(feature = "brep-kernel")]
mod bend;
#[cfg(all(test, feature = "brep-kernel"))]
mod bend_tests;
#[cfg(feature = "brep-kernel")]
mod block;
#[cfg(feature = "brep-kernel")]
mod build;
#[cfg(all(test, feature = "brep-kernel"))]
mod build_tests;
#[cfg(feature = "brep-kernel")]
mod clash;
#[cfg(feature = "brep-kernel")]
mod configure;
mod dimension;
#[cfg(feature = "brep-kernel")]
mod form;
#[cfg(feature = "brep-kernel")]
mod frames;
#[cfg(feature = "brep-kernel")]
mod history;
#[cfg(all(test, feature = "brep-kernel"))]
mod history_tests;
#[cfg(feature = "brep-kernel")]
mod holes;
#[cfg(feature = "brep-kernel")]
mod inspect;
#[cfg(all(test, feature = "brep-kernel"))]
mod inspect_tests;
#[cfg(feature = "brep-kernel")]
mod kept;
#[cfg(feature = "brep-kernel")]
mod letters;
#[cfg(feature = "brep-kernel")]
mod marks;
#[cfg(feature = "brep-kernel")]
mod mates;
#[cfg(all(test, feature = "brep-kernel"))]
mod mates_tests;
mod measure;
#[cfg(all(feature = "brep-kernel", not(target_arch = "wasm32")))]
mod meeting;
#[cfg(feature = "brep-kernel")]
mod mill;
#[cfg(feature = "brep-kernel")]
mod mould;
#[cfg(feature = "brep-kernel")]
mod moving;
#[cfg(feature = "brep-kernel")]
mod nest;
#[cfg(feature = "brep-kernel")]
mod noted;
#[cfg(feature = "brep-kernel")]
mod pattern;
mod profile;
#[cfg(feature = "brep-kernel")]
mod project;
#[cfg(feature = "brep-kernel")]
mod repeat;
#[cfg(all(test, feature = "brep-kernel"))]
mod repeat_tests;
#[cfg(feature = "brep-kernel")]
mod reshape;
#[cfg(all(test, feature = "brep-kernel"))]
mod reshape_tests;
#[cfg(feature = "brep-kernel")]
mod rib;
#[cfg(feature = "brep-kernel")]
mod save;
#[cfg(feature = "brep-kernel")]
mod save_assembly;
#[cfg(feature = "brep-kernel")]
mod save_sheet;
#[cfg(all(test, feature = "brep-kernel"))]
mod save_tests;
#[cfg(all(feature = "brep-kernel", not(target_arch = "wasm32")))]
mod sealed;
mod section;
#[cfg(feature = "brep-kernel")]
mod sheet;
#[cfg(all(test, feature = "brep-kernel"))]
mod sheet_tests;
mod sketch;
#[cfg(test)]
mod sketch_tests;
mod slots;
mod snap;
#[cfg(feature = "brep-kernel")]
mod thicken;
#[cfg(all(test, feature = "brep-kernel"))]
mod thicken_tests;
#[cfg(feature = "brep-kernel")]
mod thread;
#[cfg(all(test, feature = "brep-kernel"))]
mod thread_tests;
#[cfg(feature = "brep-kernel")]
mod tolerance;
#[cfg(test)]
mod tool_tests;
#[cfg(feature = "brep-kernel")]
mod unfold;
mod vec3;
#[cfg(feature = "brep-kernel")]
mod versions;
#[cfg(all(test, feature = "brep-kernel"))]
mod versions_tests;

#[cfg(feature = "brep-kernel")]
pub use along::Along;
#[cfg(feature = "brep-kernel")]
pub use bend::{Corners, Flange, Relief};
#[cfg(feature = "brep-kernel")]
pub use block::{tilt, Block, Crash, CrashKind, Tool};
#[cfg(feature = "brep-kernel")]
pub use build::{extrude, loft, revolve, sweep, Built, FaceSource, Frame, Path, PathPiece};
#[cfg(feature = "brep-kernel")]
pub use clash::{clashes, Clash, Clashes};
#[cfg(feature = "brep-kernel")]
pub use configure::{Cell, Column, Configurations};
pub use dimension::{Dimension, DimensionStyle, Drawn};
#[cfg(feature = "brep-kernel")]
pub use frames::{Bar, BuiltFrame, Corner, CutBar, CutLine, FrameDesign, Stock};
#[cfg(feature = "brep-kernel")]
pub use history::{
    Combine, EdgeRef, FaceName, FacePart, FaceRef, Feature, FeatureId, History, HistoryError, On,
    Part,
};
#[cfg(feature = "brep-kernel")]
pub use holes::{holes, FoundHole, HoleStep};
#[cfg(feature = "brep-kernel")]
pub use inspect::{
    bending, comb, edge_joint, inspect, zebra, Bending, Bent, Check, Comb, EdgeJoint, Inspected,
};
#[cfg(feature = "brep-kernel")]
pub use kept::Design;
#[cfg(feature = "brep-kernel")]
pub use letters::Lettering;
#[cfg(feature = "brep-kernel")]
pub use marks::{Bead, Finish, Removal, Weld, WeldKind};
#[cfg(feature = "brep-kernel")]
pub use mates::{
    Assembled, Assembly, AssemblyError, ComponentId, Link, LinkId, Mate, MateId, MateKind, Place,
    Pose, Travel,
};
pub use measure::{between, Between, MeasureTool};
#[cfg(feature = "brep-kernel")]
pub use measure::{edge_size, face_area, faces_apart, mass, Apart, EdgeSize, Mass};
#[cfg(all(feature = "brep-kernel", not(target_arch = "wasm32")))]
pub use meeting::{Host, Meeting};
#[cfg(feature = "brep-kernel")]
pub use mill::{drill_point, write_gcode_leaning, Cutter, LeanPath, Milling, Roughing};
#[cfg(feature = "brep-kernel")]
pub use mould::{
    mould, parting, Facing, Mould, MouldOptions, Parting, PartingLine, Slide, Stretch,
};
#[cfg(feature = "brep-kernel")]
pub use moving::{Motion, MotionCheck, MotionClash};
#[cfg(feature = "brep-kernel")]
pub use nest::{nest, Laid, NestPart, Nested, Nesting};
#[cfg(feature = "brep-kernel")]
pub(crate) use noted::spots as note_spots;
#[cfg(feature = "brep-kernel")]
pub use noted::Strokes;
pub use profile::{Profile, ProfileError, Segment, SegmentShape};
#[cfg(feature = "brep-kernel")]
pub use project::{project, Axis, LineOf, ProjectOptions, ProjectedLine, Projection, Shown};
#[cfg(feature = "brep-kernel")]
pub use repeat::{Hole, HoleFace, Layout, Mouth, Row};
#[cfg(feature = "brep-kernel")]
pub use reshape::{draft, fillet_varying, move_faces, shell, Wall};
#[cfg(all(feature = "sealed", not(target_arch = "wasm32")))]
pub use sealed::Identity;
pub use section::{cut, Cut, SectionView};
#[cfg(feature = "brep-kernel")]
pub use sheet::{
    Angle, Detail, Drawing, DrawnLine, DrawnText, LineKind, Look, Measure, Note, NoteId, Section,
    Sheet, SheetTable, SheetView, Spot, ViewId,
};
pub use sketch::{
    Constraint, ConstraintId, CurveId, Dim, PointId, Sketch, SketchCurve, SketchError, Solved,
};
pub use snap::{Snap, SnapKind, SnapOptions, SnapSet};
#[cfg(feature = "brep-kernel")]
pub use thicken::{offset_body, thicken};
#[cfg(feature = "brep-kernel")]
pub use thread::{Thread, Threaded};
#[cfg(feature = "brep-kernel")]
pub use tolerance::{Characteristic, Condition, Tolerance};
#[cfg(feature = "brep-kernel")]
pub use unfold::{unfold, unfold_by, Bend, BendLine, FlatCurve, FlatForm, FlatSheet};
#[cfg(feature = "brep-kernel")]
pub use versions::{Change, Conflict, Difference, Merge, Seen, Shared, VersionId, Versions};

/// Why a solid could not be made. Nothing is approximated instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CadError(pub String);

impl std::fmt::Display for CadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CadError {}
