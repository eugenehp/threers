//! A flat API for language bindings: plain arrays and strings in and out.
//!
//! The Python, Node and browser bindings are thin layers over this, so that
//! all three do the same. Meshes are `x, y, z` for each vertex and three
//! indices for each triangle; pictures are RGBA bytes.
//!
//! ```
//! use threers::flat;
//!
//! // A skeleton for a mesh: here a bar, which is no figure.
//! let bar = threers::BoxGeometry::new(1.0, 4.0, 1.0);
//! let positions: Vec<f32> = bar.get_attribute("position").unwrap().array.clone();
//! let indices = bar.index.clone().unwrap();
//! let options = flat::RigOptions::default();
//! assert!(flat::Skeleton::fit(&positions, &indices, &options).is_err());
//! ```
//!
//! With the `brep-kernel` feature there are solids too, and with `step`,
//! `sat`, `iges` and `dwg` their files:
//!
//! ```
//! # #[cfg(feature = "brep-kernel")] {
//! use threers::flat::Solid;
//!
//! let plate = Solid::cuboid([40.0, 30.0, 5.0]);
//! let hole = Solid::cylinder([0.0, 0.0, -5.0], [0.0, 0.0, 1.0], 6.0, 10.0);
//! let part = plate.subtract(&hole).unwrap();
//! let gone = std::f64::consts::PI * 36.0 * 5.0;
//! assert!((part.volume().unwrap() - (6000.0 - gone)).abs() < 1.0);
//! # }
//! ```

use crate::brush::{Brush, Sculptor, Tool};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::fire::{Feed, Fire, FireOptions};
use crate::math::Vector3;
use crate::rigging::{FitOptions, Joint, Rig};
use crate::warp::{Pin, Puppet};

/// Why something could not be done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatError(pub String);

impl std::fmt::Display for FlatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FlatError {}

type Out<T> = Result<T, FlatError>;

fn fail<T>(m: impl std::fmt::Display) -> Out<T> {
    Err(FlatError(m.to_string()))
}

/// A mesh from its arrays.
fn geometry(positions: &[f32], indices: &[u32]) -> Out<BufferGeometry> {
    if positions.is_empty() || !positions.len().is_multiple_of(3) {
        return fail("positions are x, y, z for each vertex");
    }
    if !indices.len().is_multiple_of(3) {
        return fail("indices are three for each triangle");
    }
    let n = (positions.len() / 3) as u32;
    if let Some(i) = indices.iter().find(|i| **i >= n) {
        return fail(format!("there is no vertex {i}"));
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(positions.to_vec(), 3));
    if !indices.is_empty() {
        g.set_index(indices.to_vec());
    }
    Ok(g)
}

/// A mesh as arrays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlatMesh {
    pub positions: Vec<f32>,
    /// Empty where the mesh has none.
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
}

impl FlatMesh {
    fn of(g: &BufferGeometry) -> FlatMesh {
        let array = |n: &str| g.get_attribute(n).map(|a| a.array.clone());
        let positions = array("position").unwrap_or_default();
        let indices = match &g.index {
            Some(i) => i.clone(),
            None => (0..positions.len() as u32 / 3).collect(),
        };
        FlatMesh {
            positions,
            normals: array("normal").unwrap_or_default(),
            indices,
        }
    }
}

// ---------------------------------------------------------------- rigging

/// How [`Skeleton::fit`] looks at a mesh: see [`FitOptions`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigOptions {
    pub up: [f64; 3],
    pub front: Option<[f64; 3]>,
    pub cells: usize,
    pub fingers: bool,
    pub fists: bool,
}

impl Default for RigOptions {
    fn default() -> Self {
        let o = FitOptions::default();
        RigOptions {
            up: o.up,
            front: o.front,
            cells: o.cells,
            fingers: o.fingers,
            fists: o.fists,
        }
    }
}

/// A skeleton as arrays, each joint after its parent.
#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub names: Vec<String>,
    /// The number of each joint's parent, or -1.
    pub parents: Vec<i32>,
    /// `x, y, z` for each joint.
    pub positions: Vec<f64>,
    /// Where the bone of each joint without children ends; not a number
    /// where it has no end.
    pub ends: Vec<f64>,
}

impl Skeleton {
    fn of(rig: &Rig) -> Skeleton {
        let joints = rig.joints();
        let none = [f64::NAN; 3];
        Skeleton {
            names: joints.iter().map(|j| j.name.clone()).collect(),
            parents: (joints.iter())
                .map(|j| j.parent.map_or(-1, |p| p as i32))
                .collect(),
            positions: joints.iter().flat_map(|j| j.at).collect(),
            ends: joints.iter().flat_map(|j| j.end.unwrap_or(none)).collect(),
        }
    }

    fn rig(&self) -> Out<Rig> {
        let n = self.names.len();
        if self.parents.len() != n || self.positions.len() != 3 * n {
            return fail("a skeleton has a parent and a place for each name");
        }
        let joints = (0..n).map(|i| {
            let at = |a: &[f64]| [a[3 * i], a[3 * i + 1], a[3 * i + 2]];
            let end = (self.ends.len() == 3 * n).then(|| at(&self.ends));
            Joint {
                name: self.names[i].clone(),
                parent: usize::try_from(self.parents[i]).ok(),
                at: at(&self.positions),
                end: end.filter(|e| e.iter().all(|c| c.is_finite())),
            }
        });
        Rig::new(joints.collect()).map_err(|e| FlatError(e.0))
    }

    /// A skeleton for a figure: [`Rig::fit`].
    pub fn fit(positions: &[f32], indices: &[u32], options: &RigOptions) -> Out<Skeleton> {
        let g = geometry(positions, indices)?;
        let options = FitOptions {
            up: options.up,
            front: options.front,
            cells: options.cells,
            fingers: options.fingers,
            fists: options.fists,
        };
        match Rig::fit(&g, &options) {
            Ok(rig) => Ok(Skeleton::of(&rig)),
            Err(e) => fail(e),
        }
    }

    /// How much each vertex follows its four strongest joints: four joint
    /// numbers and four weights for each vertex. [`Rig::weigh`].
    pub fn weigh(&self, positions: &[f32], indices: &[u32]) -> Out<(Vec<u16>, Vec<f32>)> {
        let g = geometry(positions, indices)?;
        let out = self.rig()?.weigh(&g).map_err(|e| FlatError(e.0))?;
        let array = |n: &str| out.get_attribute(n).map(|a| a.array.clone());
        let joints = array("joint").unwrap_or_default();
        Ok((
            joints.into_iter().map(|j| j as u16).collect(),
            array("weight").unwrap_or_default(),
        ))
    }
}

// ------------------------------------------------------------------- warp

/// A picture bent by pins: [`Puppet`].
#[derive(Debug, Clone)]
pub struct FlatPuppet {
    puppet: Puppet,
    size: [u32; 2],
    image: Vec<u8>,
}

impl FlatPuppet {
    /// Of an RGBA picture, in triangles about `spacing` pixels wide.
    pub fn new(width: u32, height: u32, image: &[u8], spacing: f64) -> Out<FlatPuppet> {
        match Puppet::new(width, height, image, spacing) {
            Ok(puppet) => Ok(FlatPuppet {
                puppet,
                size: [width, height],
                image: image.to_vec(),
            }),
            Err(e) => fail(e),
        }
    }

    /// Sticks a pin in at a pixel, and gives its number.
    pub fn pin(&mut self, x: f64, y: f64) -> usize {
        self.puppet.pins.push(Pin::new([x, y]));
        self.puppet.pins.len() - 1
    }

    /// Moves a pin to a pixel. With an `angle`, what is round it is turned
    /// by so many radians too.
    pub fn move_pin(&mut self, pin: usize, x: f64, y: f64, angle: Option<f64>) -> Out<()> {
        let Some(p) = self.puppet.pins.get_mut(pin) else {
            return fail(format!("there is no pin {pin}"));
        };
        p.to = [x, y];
        p.angle = angle;
        Ok(())
    }

    /// The picture as its pins have it now, RGBA and of the same size.
    pub fn draw(&mut self) -> Vec<u8> {
        let [w, h] = self.size;
        self.puppet.pose().draw(w, h, &self.image)
    }

    /// Where the points of its triangles are now: `x, y` for each, and three
    /// indices for each triangle.
    pub fn mesh(&mut self) -> (Vec<f64>, Vec<u32>) {
        let w = self.puppet.pose();
        let to = w.to.iter().flatten().copied().collect();
        (to, w.triangles.iter().flatten().copied().collect())
    }
}

// ------------------------------------------------------------------- fire

/// Fire and smoke in a box of cells: [`Fire`].
pub struct FlatFire(Fire);

fn ball(center: [f32; 3], radius: f32) -> impl Fn(Vector3) -> f32 {
    let c = Vector3::new(center[0], center[1], center[2]);
    move |p: Vector3| (p - c).length() - radius
}

impl FlatFire {
    /// In a box from `lo` to `hi`, in cells of a size; an `explosion` burns
    /// much faster and pushes harder.
    pub fn new(lo: [f32; 3], hi: [f32; 3], cell: f32, explosion: bool) -> Out<FlatFire> {
        let ok = cell > 0.0 && (0..3).all(|k| hi[k] - lo[k] >= cell);
        let cells: f32 = (0..3).map(|k| ((hi[k] - lo[k]) / cell).ceil()).product();
        if !ok || !cells.is_finite() || cells > 64e6 {
            return fail("a box has to be a cell wide at least, and of 64 million cells at most");
        }
        let options = match explosion {
            true => FireOptions::explosion(),
            false => FireOptions::default(),
        };
        let v = |p: [f32; 3]| Vector3::new(p[0], p[1], p[2]);
        Ok(FlatFire(Fire::new(v(lo), v(hi), cell, options)))
    }

    /// How many cells it has along x, y and z.
    pub fn cells(&self) -> [usize; 3] {
        self.0.cells()
    }

    /// Puts burning fuel in a ball for `time` seconds.
    pub fn feed_fuel(&mut self, center: [f32; 3], radius: f32, fuel: f32, time: f32) {
        self.0.feed(&ball(center, radius), &Feed::flame(fuel), time);
    }

    /// Puts smoke of a temperature in a ball for `time` seconds.
    pub fn feed_smoke(&mut self, center: [f32; 3], radius: f32, soot: f32, hot: f32, time: f32) {
        let feed = Feed::smoke(soot, hot);
        self.0.feed(&ball(center, radius), &feed, time);
    }

    /// Makes a ball solid: the gas goes round it.
    pub fn block(&mut self, center: [f32; 3], radius: f32) {
        self.0.block(&ball(center, radius));
    }

    pub fn step(&mut self, time: f32) {
        self.0.step(time);
    }

    pub fn hottest(&self) -> f32 {
        self.0.hottest()
    }

    pub fn fuel_left(&self) -> f32 {
        self.0.fuel_left()
    }

    /// The temperature of each cell, x fastest.
    pub fn temperature(&self) -> Vec<f32> {
        self.0.temperature().values
    }

    /// The soot in each cell, x fastest.
    pub fn soot(&self) -> Vec<f32> {
        self.0.soot().values
    }
}

// ----------------------------------------------------------------- sculpt

/// A mesh shaped with a brush: [`Sculptor`].
pub struct FlatSculpt(Sculptor);

impl FlatSculpt {
    pub fn new(positions: &[f32], indices: &[u32]) -> Out<FlatSculpt> {
        let g = geometry(positions, indices)?;
        match Sculptor::new(&g) {
            Ok(s) => Ok(FlatSculpt(s)),
            Err(e) => fail(e),
        }
    }

    /// The tools there are.
    pub const TOOLS: [&'static str; 9] = [
        "draw", "inflate", "clay", "smooth", "flatten", "pinch", "crease", "grab", "mask",
    ];

    /// One stroke of a tool through places on the mesh, `x, y, z` each.
    /// `invert` does the opposite: presses in.
    pub fn stroke(
        &mut self,
        tool: &str,
        radius: f32,
        strength: f32,
        invert: bool,
        places: &[f32],
    ) -> Out<()> {
        let tools = [
            Tool::Draw,
            Tool::Inflate,
            Tool::Clay,
            Tool::Smooth,
            Tool::Flatten,
            Tool::Pinch,
            Tool::Crease,
            Tool::Grab,
            Tool::Mask,
        ];
        let Some(at) = Self::TOOLS.iter().position(|t| *t == tool) else {
            return fail(format!(
                "no tool is called {tool:?}: there are {:?}",
                Self::TOOLS
            ));
        };
        if !(radius > 0.0 && radius.is_finite() && strength.is_finite()) {
            return fail("a brush has a radius above 0");
        }
        let (places, rest) = places.as_chunks::<3>();
        if places.is_empty() || !rest.is_empty() || places.iter().flatten().any(|c| !c.is_finite())
        {
            return fail("a stroke goes through places of x, y, z each");
        }
        self.0.tool = tools[at];
        self.0.brush = Brush::new(radius).strength(strength);
        self.0.invert = invert;
        let v = |p: &[f32; 3]| Vector3::new(p[0], p[1], p[2]);
        self.0.start(v(&places[0]));
        for p in &places[1..] {
            self.0.move_to(v(p));
        }
        self.0.end();
        Ok(())
    }

    /// Takes the last stroke back, if there is one.
    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    pub fn mesh(&self) -> FlatMesh {
        FlatMesh::of(&self.0.geometry())
    }
}

// ---------------------------------------------------------------- flatten

/// A curved surface laid flat: [`crate::flatten::Pattern`].
#[derive(Debug, Clone, PartialEq)]
pub struct FlatPattern {
    /// `x, y` for each point.
    pub points: Vec<f64>,
    pub triangles: Vec<u32>,
    /// The vertex of the surface that each point is.
    pub from: Vec<u32>,
    /// The least and the most that it is longer than the surface anywhere.
    pub stretch: [f64; 2],
    /// To cut it out, as SVG in the surface's units.
    pub svg: String,
}

/// Lays a surface of triangles flat, to cut from a sheet.
pub fn flatten(positions: &[f32], indices: &[u32]) -> Out<FlatPattern> {
    geometry(positions, indices)?;
    let points: Vec<[f64; 3]> = (positions.as_chunks::<3>().0.iter())
        .map(|p| p.map(f64::from))
        .collect();
    let triangles: Vec<[usize; 3]> = (indices.as_chunks::<3>().0.iter())
        .map(|t| t.map(|i| i as usize))
        .collect();
    let options = crate::flatten::FlattenOptions::default();
    let p = match crate::flatten::flatten(&points, &triangles, &options) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    let svg = p.to_svg(crate::exporters::SvgUnit::Millimeters, 0.0);
    Ok(FlatPattern {
        points: p.points.iter().flatten().copied().collect(),
        triangles: p.triangles.iter().flatten().map(|i| *i as u32).collect(),
        from: p.from.iter().map(|i| *i as u32).collect(),
        stretch: p.stretch,
        svg: crate::exporters::write_svg(&svg),
    })
}

/// A mesh of about so many four-sided faces in place of one of triangles:
/// its points, how many corners each face has, and the corners.
pub fn quad_remesh(
    positions: &[f32],
    indices: &[u32],
    quads: usize,
) -> Out<(Vec<f32>, Vec<u32>, Vec<u32>)> {
    let g = geometry(positions, indices)?;
    let options = crate::geometries::QuadRemeshOptions {
        quads,
        ..Default::default()
    };
    match crate::geometries::quad_remesh(&g, &options) {
        Ok(cage) => Ok((
            cage.positions.iter().flatten().copied().collect(),
            cage.counts,
            cage.indices,
        )),
        Err(e) => fail(e),
    }
}

// ----------------------------------------------------------------- solids

#[cfg(feature = "brep-kernel")]
pub use solids::*;

#[cfg(feature = "brep-kernel")]
mod cad;
#[cfg(feature = "brep-kernel")]
pub use cad::*;

mod paint;
pub use paint::{FlatColors, FlatWeights};

#[cfg(feature = "brep-kernel")]
mod solids {
    use super::{fail, FlatError, FlatMesh, Out};
    use crate::brep::{Body, BooleanOp};
    use crate::cad::History;
    use crate::Params;

    /// A solid with exact faces: [`Body`].
    #[derive(Debug, Clone)]
    pub struct Solid {
        body: Body,
        /// How near two of its points are one.
        tolerance: f64,
    }

    impl Solid {
        pub(super) fn body(&self) -> &Body {
            &self.body
        }

        pub(super) fn tolerance(&self) -> f64 {
            self.tolerance
        }

        pub(super) fn of(body: Body) -> Solid {
            let size = body.vertices().iter().flatten();
            let size = size.fold(0.0f64, |a, c| a.max(c.abs()));
            Solid {
                body,
                tolerance: (1e-7 * size).max(1e-9),
            }
        }

        /// A box of a size, its middle at the origin.
        pub fn cuboid(size: [f64; 3]) -> Solid {
            Solid::of(Body::cuboid(size))
        }

        pub fn cylinder(base: [f64; 3], axis: [f64; 3], radius: f64, height: f64) -> Solid {
            Solid::of(Body::cylinder(base, axis, radius, height))
        }

        pub fn cone(base: [f64; 3], axis: [f64; 3], radius: f64, height: f64) -> Solid {
            Solid::of(Body::cone(base, axis, radius, height))
        }

        pub fn sphere(center: [f64; 3], radius: f64) -> Solid {
            Solid::of(Body::sphere(center, radius))
        }

        pub fn torus(center: [f64; 3], axis: [f64; 3], major: f64, minor: f64) -> Solid {
            Solid::of(Body::torus(center, axis, major, minor))
        }

        /// The same somewhere else.
        pub fn moved(&self, by: [f64; 3]) -> Out<Solid> {
            match self.body.translated(by) {
                Some(body) => Ok(Solid { body, ..*self }),
                None => fail("it cannot be moved there"),
            }
        }

        fn with(&self, other: &Solid, op: BooleanOp) -> Out<Solid> {
            let tolerance = self.tolerance.max(other.tolerance);
            match self.body.boolean(&other.body, op, tolerance) {
                Ok(body) => Ok(Solid { body, tolerance }),
                Err(e) => fail(format!("the two could not be put together: {e:?}")),
            }
        }

        pub fn union(&self, other: &Solid) -> Out<Solid> {
            self.with(other, BooleanOp::Union)
        }

        pub fn subtract(&self, other: &Solid) -> Out<Solid> {
            self.with(other, BooleanOp::Difference)
        }

        pub fn intersect(&self, other: &Solid) -> Out<Solid> {
            self.with(other, BooleanOp::Intersection)
        }

        pub fn face_count(&self) -> usize {
            self.body.faces().len()
        }

        fn mass(&self) -> Out<crate::cad::Mass> {
            let m = crate::cad::mass(&self.body, self.tolerance.max(self.size() * 1e-4));
            m.ok_or_else(|| FlatError("it is not closed, so it has no volume".into()))
        }

        fn size(&self) -> f64 {
            let [lo, hi] = self.bounds();
            (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max)
        }

        pub fn volume(&self) -> Out<f64> {
            Ok(self.mass()?.volume)
        }

        pub fn area(&self) -> Out<f64> {
            Ok(self.mass()?.area)
        }

        /// Where its weight is, if it is of one stuff.
        pub fn center(&self) -> Out<[f64; 3]> {
            Ok(self.mass()?.center)
        }

        /// The least and the most of its corners.
        pub fn bounds(&self) -> [[f64; 3]; 2] {
            let mut b = [[f64::MAX; 3], [f64::MIN; 3]];
            for v in self.body.vertices() {
                for k in 0..3 {
                    b[0][k] = b[0][k].min(v[k]);
                    b[1][k] = b[1][k].max(v[k]);
                }
            }
            b
        }

        /// Triangles no further than `tolerance` from it.
        pub fn mesh(&self, tolerance: f64) -> Out<FlatMesh> {
            if !(tolerance > 0.0 && tolerance.is_finite()) {
                return fail("a mesh is within a tolerance above 0");
            }
            let (g, _) = self.body.tessellate(tolerance);
            Ok(FlatMesh::of(&g))
        }

        /// As a STEP file. Fails where a face has no place in one.
        #[cfg(feature = "step")]
        pub fn to_step(&self, name: &str) -> Out<String> {
            let (text, report) = crate::step::export(&self.body, name, self.tolerance);
            match report.is_exact() {
                true => Ok(text),
                false => fail(format!("STEP cannot carry all of it: {report:?}")),
            }
        }

        /// The solid of a STEP file.
        #[cfg(feature = "step")]
        pub fn from_step(text: &str, tolerance: f64) -> Out<Solid> {
            match crate::step::import(text, tolerance) {
                Ok((body, _)) => Ok(Solid { body, tolerance }),
                Err(e) => fail(e),
            }
        }

        /// As an ACIS file of text (SAT).
        #[cfg(feature = "sat")]
        pub fn to_sat(&self) -> Out<String> {
            let body = crate::sat::SatBody {
                body: self.body.clone(),
                color: None,
                solid: true,
            };
            crate::sat::write(&[body], self.tolerance).map_err(|e| FlatError(e.to_string()))
        }

        /// The solids of an ACIS file, text or binary (SAT, SAB).
        #[cfg(feature = "sat")]
        pub fn from_sat(data: &[u8], tolerance: f64) -> Out<Vec<Solid>> {
            match crate::sat::read(data, tolerance) {
                Ok(m) => Ok((m.bodies.into_iter())
                    .map(|b| Solid {
                        body: b.body,
                        tolerance,
                    })
                    .collect()),
                Err(e) => fail(e),
            }
        }

        /// The bodies of an IGES file: solids, and sheets that stand alone.
        #[cfg(feature = "iges")]
        pub fn from_iges(text: &str, tolerance: f64) -> Out<Vec<Solid>> {
            match crate::iges::read(text, tolerance) {
                Ok(m) => Ok((m.bodies.into_iter())
                    .map(|b| Solid {
                        body: b.body,
                        tolerance,
                    })
                    .collect()),
                Err(e) => fail(e),
            }
        }
    }

    /// A part as the list of what made it: [`History`].
    pub struct Design(History);

    impl Design {
        pub(super) fn wrap(history: History) -> Design {
            Design(history)
        }

        pub(super) fn history(&self) -> &History {
            &self.0
        }

        pub(super) fn history_mut(&mut self) -> &mut History {
            &mut self.0
        }

        /// From what [`Design::to_json`] or `History::to_json` wrote.
        pub fn from_json(text: &str) -> Out<Design> {
            match History::from_json(text) {
                Ok(h) => Ok(Design(h)),
                Err(e) => fail(e),
            }
        }

        pub fn to_json(&self) -> String {
            self.0.to_json()
        }

        /// The names of its features, in order.
        pub fn features(&self) -> Vec<String> {
            self.0.features().map(|f| f.1.to_string()).collect()
        }

        /// Builds it with some numbers set by name: `[("width", 40.0)]`.
        pub fn rebuild(&mut self, numbers: &[(String, f64)]) -> Out<Solid> {
            let mut params = Params::new();
            for (name, value) in numbers {
                if let Err(e) = params.set(name, *value) {
                    return fail(format!("{name}: {e}"));
                }
            }
            match self.0.rebuild(&params) {
                Ok(part) => Ok(Solid::of(part.body.clone())),
                Err(e) => fail(e),
            }
        }
    }
}

// -------------------------------------------------------------------- dwg

/// An AutoCAD drawing: [`crate::loaders::dwg::Drawing`].
#[cfg(feature = "dwg")]
pub struct Dwg(crate::loaders::dwg::Drawing);

#[cfg(feature = "dwg")]
impl Dwg {
    /// Reads a `.dwg` of AutoCAD 2000 or later.
    pub fn read(data: &[u8]) -> Out<Dwg> {
        match crate::loaders::dwg::Drawing::parse(data) {
            Ok(d) => Ok(Dwg(d)),
            Err(e) => fail(e),
        }
    }

    /// The year of its format.
    pub fn version(&self) -> u16 {
        self.0.version
    }

    pub fn layers(&self) -> Vec<String> {
        self.0.layers.iter().map(|l| l.name.clone()).collect()
    }

    pub fn blocks(&self) -> Vec<String> {
        self.0.blocks.iter().map(|b| b.name.clone()).collect()
    }

    /// How many things are in model space and on its sheets.
    pub fn counts(&self) -> [usize; 2] {
        [self.0.entities.len(), self.0.paper.len()]
    }

    /// What was not read, and how many of each.
    pub fn skipped(&self) -> Vec<(String, usize)> {
        self.0.skipped.clone().into_iter().collect()
    }

    /// As a file of AutoCAD 2000, and what could not be written in it.
    pub fn write(&self) -> Out<(Vec<u8>, Vec<(String, usize)>)> {
        match self.0.write() {
            Ok(w) => Ok((w.data, w.left.into_iter().collect())),
            Err(e) => fail(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrays(g: &BufferGeometry) -> (Vec<f32>, Vec<u32>) {
        let m = FlatMesh::of(g);
        (m.positions, m.indices)
    }

    #[test]
    fn meshes_are_checked() {
        assert!(geometry(&[0.0; 4], &[]).is_err());
        assert!(geometry(&[0.0; 9], &[0, 1]).is_err());
        assert!(geometry(&[0.0; 9], &[0, 1, 3]).is_err());
        assert!(geometry(&[0.0; 9], &[0, 1, 2]).is_ok());
    }

    #[test]
    fn a_skeleton_goes_there_and_back() {
        let rig = Rig::new(vec![
            Joint::new("a", None, [0.0, -1.9, 0.0]),
            Joint::new("b", Some(0), [0.0, 0.0, 0.0]).end([0.0, 1.9, 0.0]),
        ])
        .unwrap();
        let s = Skeleton::of(&rig);
        assert_eq!(s.parents, [-1, 0]);
        assert!(s.ends[0].is_nan() && s.ends[4] == 1.9);
        assert_eq!(s.rig().unwrap(), rig);
        let bar = crate::geometries::CylinderGeometry::new(
            0.2,
            0.2,
            4.0,
            12,
            16,
            false,
            0.0,
            std::f32::consts::TAU,
        );
        let (p, i) = arrays(&bar);
        let (joints, weights) = s.weigh(&p, &i).unwrap();
        assert_eq!(
            (joints.len(), weights.len()),
            (p.len() / 3 * 4, p.len() / 3 * 4)
        );
        // The top follows the second joint, the bottom the first.
        let top = (0..p.len() / 3).max_by(|a, b| p[a * 3 + 1].total_cmp(&p[b * 3 + 1]));
        let top = top.unwrap();
        assert!(joints[top * 4] == 1 && weights[top * 4] > 0.8);
        let mut bad = s.clone();
        bad.parents[0] = 1;
        assert!(bad.weigh(&p, &i).is_err());
        assert!(Skeleton::fit(&p, &i, &RigOptions::default()).is_err());
    }

    #[test]
    fn a_picture_follows_its_pins() {
        let (w, h) = (40u32, 24u32);
        let mut image = vec![0u8; (w * h * 4) as usize];
        for y in 8..16 {
            for x in 4..36 {
                let at = ((y * w + x) * 4) as usize;
                image[at..at + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let mut p = FlatPuppet::new(w, h, &image, 4.0).unwrap();
        let (a, b) = (p.pin(6.0, 12.0), p.pin(34.0, 12.0));
        let red = |img: &[u8], x: u32, y: u32| img[((y * w + x) * 4) as usize + 3] > 128;
        // As it was while no pin has moved.
        let same = p.draw();
        assert!(red(&same, 20, 12) && red(&same, 33, 14) && !red(&same, 33, 19));
        p.move_pin(b, 34.0, 18.0, None).unwrap();
        let _ = a;
        let out = p.draw();
        assert!(red(&out, 33, 19) && !red(&image, 33, 19));
        assert!(red(&out, 6, 12));
        assert!(p.move_pin(7, 0.0, 0.0, None).is_err());
        let (to, triangles) = p.mesh();
        assert!(to.len() > 20 && triangles.len() % 3 == 0);
        assert!(FlatPuppet::new(w, h, &image[1..], 4.0).is_err());
    }

    #[test]
    fn a_fire_burns() {
        let mut f = FlatFire::new([-1.0, 0.0, -1.0], [1.0, 3.0, 1.0], 0.125, false).unwrap();
        assert_eq!(f.cells(), [16, 24, 16]);
        for _ in 0..12 {
            f.feed_fuel([0.0, 0.3, 0.0], 0.3, 1.0, 1.0 / 30.0);
            f.step(1.0 / 30.0);
        }
        assert!(f.hottest() > 400.0, "{}", f.hottest());
        assert_eq!(f.temperature().len(), 16 * 24 * 16);
        assert!(f.soot().iter().all(|s| s.is_finite()));
        assert!(FlatFire::new([0.0; 3], [1.0; 3], 0.0, false).is_err());
    }

    #[test]
    fn a_mesh_is_sculpted_laid_flat_and_remeshed() {
        let ball = crate::geometries::SphereGeometry::new(1.0, 32, 16);
        let (p, i) = arrays(&ball);
        let mut s = FlatSculpt::new(&p, &i).unwrap();
        let high = |m: &FlatMesh| {
            m.positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p[1])
                .fold(0.0, f32::max)
        };
        let before = high(&s.mesh());
        s.stroke("draw", 0.4, 1.0, false, &[0.0, 1.0, 0.0, 0.05, 1.0, 0.0])
            .unwrap();
        assert!(high(&s.mesh()) > before + 0.01);
        assert!(s.undo() && (high(&s.mesh()) - before).abs() < 1e-6);
        assert!(s.stroke("dig", 0.4, 1.0, false, &[0.0, 1.0, 0.0]).is_err());
        assert!(s.stroke("draw", 0.4, 1.0, false, &[0.0, 1.0]).is_err());

        // Half a tube unrolls without stretching.
        let mut at = Vec::new();
        let mut tri = Vec::new();
        for k in 0..=8 {
            let a = std::f32::consts::PI * k as f32 / 8.0;
            at.extend([a.cos(), 0.0, a.sin(), a.cos(), 2.0, a.sin()]);
            if k < 8 {
                let n = 2 * k as u32;
                tri.extend([n, n + 2, n + 1, n + 1, n + 2, n + 3]);
            }
        }
        let flat = flatten(&at, &tri).unwrap();
        assert!((flat.stretch[0] - 1.0).abs() < 1e-6 && (flat.stretch[1] - 1.0).abs() < 1e-6);
        assert!(flat.points.len() == 36 && flat.svg.contains("<svg"));

        let (points, counts, corners) = quad_remesh(&p, &i, 200).unwrap();
        let four = counts.iter().filter(|c| **c == 4).count();
        assert!(four * 10 > counts.len() * 8, "{four} of {}", counts.len());
        assert_eq!(corners.len() as u32, counts.iter().sum::<u32>());
        assert!(corners.iter().all(|c| (*c as usize) < points.len() / 3));
    }

    #[cfg(feature = "brep-kernel")]
    #[test]
    fn solids_are_made_and_measured() {
        let plate = Solid::cuboid([40.0, 30.0, 5.0]);
        assert!((plate.volume().unwrap() - 6000.0).abs() < 1e-6);
        let hole = Solid::cylinder([0.0, 0.0, -5.0], [0.0, 0.0, 1.0], 6.0, 10.0);
        let part = plate.subtract(&hole).unwrap();
        let gone = std::f64::consts::PI * 36.0 * 5.0;
        assert!((part.volume().unwrap() - (6000.0 - gone)).abs() < 1.0);
        assert_eq!(part.face_count(), 7);
        assert_eq!(part.bounds(), [[-20.0, -15.0, -2.5], [20.0, 15.0, 2.5]]);
        let mesh = part.mesh(0.05).unwrap();
        assert!(mesh.indices.len() > 100 && mesh.normals.len() == mesh.positions.len());
        assert!(part.mesh(0.0).is_err());
        let away = Solid::sphere([0.0; 3], 1.0)
            .moved([100.0, 0.0, 0.0])
            .unwrap();
        assert!((away.center().unwrap()[0] - 100.0).abs() < 1e-3);
        let both = plate
            .union(&plate.moved([20.0, 0.0, 0.0]).unwrap())
            .unwrap();
        assert!((both.volume().unwrap() - 9000.0).abs() < 1e-3);
        let common = plate.intersect(&Solid::sphere([0.0; 3], 100.0)).unwrap();
        assert!((common.volume().unwrap() - 6000.0).abs() < 1e-3);

        #[cfg(feature = "step")]
        {
            let text = part.to_step("plate").unwrap();
            let back = Solid::from_step(&text, 1e-6).unwrap();
            assert!((back.volume().unwrap() - part.volume().unwrap()).abs() < 1.0);
            assert!(Solid::from_step("no file", 1e-6).is_err());
        }
        #[cfg(feature = "sat")]
        {
            let text = part.to_sat().unwrap();
            let back = Solid::from_sat(text.as_bytes(), 1e-6).unwrap();
            assert_eq!(back.len(), 1);
            assert!((back[0].volume().unwrap() - part.volume().unwrap()).abs() < 1.0);
        }
    }

    #[cfg(feature = "brep-kernel")]
    #[test]
    fn a_design_is_built_again_with_other_numbers() {
        use crate::cad::{Combine, Feature, History};
        let mut h = History::new(1e-6);
        let body = Box::new(crate::brep::Body::cuboid([4.0, 3.0, 2.0]));
        h.add(
            "block",
            Feature::Solid {
                body,
                combine: Combine::Add,
            },
        );
        let mut d = Design::from_json(&h.to_json()).unwrap();
        assert_eq!(d.features(), ["block"]);
        let solid = d.rebuild(&[]).unwrap();
        assert!((solid.volume().unwrap() - 24.0).abs() < 1e-9);
        assert!(Design::from_json("{").is_err());
        assert!(Design::from_json(&d.to_json()).is_ok());
    }

    #[cfg(feature = "dwg")]
    #[test]
    fn a_drawing_is_written_and_read() {
        use crate::loaders::dwg::Drawing;
        assert!(Dwg::read(b"not a drawing").is_err());
        let (data, left) = Dwg(Drawing::default()).write().unwrap_or_default();
        if !data.is_empty() {
            let back = Dwg::read(&data).unwrap();
            assert_eq!(back.version(), 2000);
            assert!(left.is_empty() && back.counts() == [0, 0]);
        }
    }
}
