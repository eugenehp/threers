//! Parts made step by step, assemblies, drawing sheets, sheet metal, moulds,
//! milling paths, painting and designs shared over a network, through
//! `threers::flat`.
//!
//! ```js
//! const { Design } = require("threers");
//! const d = new Design(0.001);
//! const s = d.sketch("outline", { outlines: [[[0, 0], [40, 0], [40, 30], [0, 30]]] });
//! d.extrude("block", s, "thick");
//! const part = d.rebuild({ thick: 5 });
//! console.log(part.volume(), part.drawing().toSvg().length);
//! ```
//!
//! A size is a number or a formula of named numbers, `"2 * thick"`. A plane
//! is nine numbers: a point on it, its x and its y.

use crate::studio::{JsDesign, JsSolid};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use threers::flat;

fn err(e: flat::FlatError) -> Error {
    Error::new(Status::InvalidArg, e.to_string())
}

fn bad(why: &str) -> Error {
    Error::new(Status::InvalidArg, why.to_string())
}

fn arr<const N: usize>(a: &[f64], what: &str) -> Result<[f64; N]> {
    let n = a.len();
    a.try_into()
        .map_err(|_| bad(&format!("{what} is {N} numbers, and {n} were given")))
}

fn f3(a: &[f64]) -> Result<[f32; 3]> {
    Ok(arr::<3>(a, "a point")?.map(|c| c as f32))
}

fn rows<const N: usize>(all: &[Vec<f64>], what: &str) -> Result<Vec<[f64; N]>> {
    all.iter().map(|a| arr(a, what)).collect()
}

const XY: [f64; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn plane(given: Option<Vec<f64>>) -> Result<[f64; 9]> {
    given.map_or(Ok(XY), |p| arr(&p, "a plane"))
}

type Size = Either<f64, String>;

fn amount(size: &Size) -> flat::Amount {
    match size {
        Either::A(n) => flat::Amount::Number(*n),
        Either::B(f) => flat::Amount::Formula(f.clone()),
    }
}

fn places(all: &[u32]) -> Vec<usize> {
    all.iter().map(|&i| i as usize).collect()
}

fn numbers(given: Option<HashMap<String, f64>>) -> Vec<(String, f64)> {
    let mut all: Vec<(String, f64)> = given.unwrap_or_default().into_iter().collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

fn key(bytes: &[u8]) -> Result<[u8; 32]> {
    bytes.try_into().map_err(|_| bad("a key is 32 bytes"))
}

type Paths = Vec<Vec<Vec<f64>>>;

fn paths(all: Vec<Vec<[f64; 3]>>) -> Paths {
    let one = |p: Vec<[f64; 3]>| p.into_iter().map(|q| q.to_vec()).collect();
    all.into_iter().map(one).collect()
}

/// What is drawn in a sketch.
#[napi(object)]
pub struct SketchShapes {
    /// Closed outlines, each through points `[x, y]`.
    pub outlines: Option<Vec<Vec<Vec<f64>>>>,
    /// Circles as `[x, y, radius]`.
    pub circles: Option<Vec<Vec<f64>>>,
    /// Points `[x, y]`, which holes are made at.
    pub points: Option<Vec<Vec<f64>>>,
    /// The plane it is on; the world's x and y unless given.
    pub plane: Option<Vec<f64>>,
}

#[napi]
impl JsDesign {
    /// An empty one. `tolerance` is how near two points are one; 0.001
    /// unless given.
    #[napi(constructor)]
    pub fn new(tolerance: Option<f64>) -> Result<Self> {
        let made = flat::Design::new(tolerance.unwrap_or(1e-3));
        made.map(Self).map_err(err)
    }

    /// A sketch on a plane. Gives its place among the features.
    #[napi]
    pub fn sketch(&mut self, name: String, shapes: SketchShapes) -> Result<u32> {
        let mut outlines = Vec::new();
        for outline in shapes.outlines.unwrap_or_default() {
            outlines.push(rows::<2>(&outline, "a point of a sketch")?);
        }
        let circles = rows::<3>(&shapes.circles.unwrap_or_default(), "a circle")?;
        let points = rows::<2>(&shapes.points.unwrap_or_default(), "a point of a sketch")?;
        let on = plane(shapes.plane)?;
        let made = self.0.sketch(&name, &on, &outlines, &circles, &points);
        made.map(|i| i as u32).map_err(err)
    }

    /// Material from a sketch, so far out of its plane.
    #[napi]
    pub fn extrude(&mut self, name: String, sketch: u32, height: Size) -> Result<u32> {
        let made = self.0.extrude(&name, sketch as usize, &amount(&height));
        made.map(|i| i as u32).map_err(err)
    }

    /// Material taken away under a sketch, between two heights over it.
    #[napi]
    pub fn cut(&mut self, name: String, sketch: u32, start: Size, end: Size) -> Result<u32> {
        let (start, end) = (amount(&start), amount(&end));
        let made = self.0.cut(&name, sketch as usize, &start, &end);
        made.map(|i| i as u32).map_err(err)
    }

    /// A hole at each point of a sketch, going down from its plane: through
    /// everything, or so deep.
    #[napi]
    pub fn hole(
        &mut self,
        name: String,
        sketch: u32,
        diameter: Size,
        depth: Option<Size>,
    ) -> Result<u32> {
        let depth = depth.as_ref().map(amount);
        let diameter = amount(&diameter);
        let made = self
            .0
            .hole(&name, sketch as usize, &diameter, depth.as_ref());
        made.map(|i| i as u32).map_err(err)
    }

    /// The two ends of each edge of the part as it was last built:
    /// `[x, y, z, x, y, z]`.
    #[napi]
    pub fn edges(&self) -> Result<Vec<Vec<f64>>> {
        let all = self.0.edges().map_err(err)?;
        Ok(all.into_iter().map(|e| e.to_vec()).collect())
    }

    /// Edges rounded, by their numbers in `edges()`.
    #[napi]
    pub fn fillet(&mut self, name: String, edges: Vec<u32>, radius: Size) -> Result<u32> {
        let made = self.0.fillet(&name, &places(&edges), &amount(&radius));
        made.map(|i| i as u32).map_err(err)
    }

    /// Sheet metal: a wall bent up from each of some edges of a plate. With
    /// `closed`, walls that meet at a corner are brought that near.
    #[napi]
    pub fn flange(
        &mut self,
        name: String,
        edges: Vec<u32>,
        length: Size,
        radius: Size,
        closed: Option<Size>,
    ) -> Result<u32> {
        let closed = closed.as_ref().map(amount);
        let (length, radius) = (amount(&length), amount(&radius));
        let edges = places(&edges);
        let made = self
            .0
            .flange(&name, &edges, &length, &radius, closed.as_ref());
        made.map(|i| i as u32).map_err(err)
    }

    /// Features again in a row: `count` of them, `spacing` apart.
    #[napi]
    pub fn pattern(
        &mut self,
        name: String,
        features: Vec<u32>,
        along: Vec<f64>,
        spacing: Size,
        count: Size,
    ) -> Result<u32> {
        let along = arr(&along, "a direction")?;
        let (spacing, count) = (amount(&spacing), amount(&count));
        let features = places(&features);
        let made = self.0.pattern(&name, &features, along, &spacing, &count);
        made.map(|i| i as u32).map_err(err)
    }

    /// Features again all the way round a line.
    #[napi]
    pub fn pattern_round(
        &mut self,
        name: String,
        features: Vec<u32>,
        about: Vec<f64>,
        axis: Vec<f64>,
        count: Size,
    ) -> Result<u32> {
        let (about, axis) = (arr(&about, "a point")?, arr(&axis, "a direction")?);
        let features = places(&features);
        let made = self
            .0
            .pattern_round(&name, &features, about, axis, &amount(&count));
        made.map(|i| i as u32).map_err(err)
    }

    /// Features again on the other side of a plane.
    #[napi]
    pub fn mirror(&mut self, name: String, features: Vec<u32>, plane: Vec<f64>) -> Result<u32> {
        let plane = arr(&plane, "a plane")?;
        let made = self.0.mirror(&name, &places(&features), &plane);
        made.map(|i| i as u32).map_err(err)
    }

    /// Leaves a feature out of the part, or with `false` puts it back.
    #[napi]
    pub fn suppress(&mut self, feature: u32, yes: Option<bool>) -> Result<()> {
        let done = self.0.suppress(feature as usize, yes.unwrap_or(true));
        done.map_err(err)
    }

    /// Takes a feature out of the list.
    #[napi]
    pub fn remove(&mut self, feature: u32) -> Result<()> {
        self.0.remove(feature as usize).map_err(err)
    }
}

/// A drawing sheet as lines and text.
#[napi(js_name = "Drawing")]
pub struct JsDrawing(flat::FlatDrawing);

#[napi]
impl JsDrawing {
    #[napi]
    pub fn to_svg(&self) -> String {
        self.0.to_svg()
    }

    #[napi]
    pub fn to_dxf(&self) -> String {
        self.0.to_dxf()
    }

    #[napi]
    pub fn to_pdf(&self) -> Uint8Array {
        Uint8Array::new(self.0.to_pdf())
    }

    /// How many lines and how many texts are on it.
    #[napi]
    pub fn counts(&self) -> Vec<u32> {
        self.0.counts().map(|n| n as u32).to_vec()
    }
}

/// A bent sheet laid flat.
#[napi(js_name = "Unfolded")]
pub struct JsUnfolded(flat::Unfolded);

#[napi]
impl JsUnfolded {
    /// Its outline first, then its holes, each as points `[x, y]`.
    #[napi(getter)]
    pub fn outlines(&self) -> Vec<Vec<Vec<f64>>> {
        let one = |o: &Vec<[f64; 2]>| o.iter().map(|p| p.to_vec()).collect();
        self.0.outlines.iter().map(one).collect()
    }

    /// Each bend: the two ends of its line, its angle and its inside radius.
    #[napi(getter)]
    pub fn bends(&self) -> Vec<Vec<f64>> {
        self.0.bends.iter().map(|b| b.to_vec()).collect()
    }

    #[napi(getter)]
    pub fn size(&self) -> Vec<f64> {
        self.0.size.to_vec()
    }

    #[napi(getter)]
    pub fn thickness(&self) -> f64 {
        self.0.thickness
    }

    #[napi(getter)]
    pub fn area(&self) -> f64 {
        self.0.area
    }

    #[napi]
    pub fn to_dxf(&self) -> String {
        self.0.dxf.clone()
    }
}

/// The two halves of a mould, and the pieces that move apart from them.
#[napi(js_name = "Mould")]
pub struct JsMould(flat::FlatMould);

#[napi]
impl JsMould {
    #[napi(getter)]
    pub fn cavity(&self) -> JsSolid {
        JsSolid(self.0.cavity.clone())
    }

    #[napi(getter)]
    pub fn core(&self) -> JsSolid {
        JsSolid(self.0.core.clone())
    }

    /// The pieces that move.
    #[napi]
    pub fn slides(&self) -> Vec<JsSolid> {
        let all = self.0.slides.iter();
        all.map(|s| JsSolid(s.0.clone())).collect()
    }

    /// The way each of them goes.
    #[napi]
    pub fn slide_ways(&self) -> Vec<Vec<f64>> {
        self.0.slides.iter().map(|s| s.1.to_vec()).collect()
    }

    /// Which of them are lifters.
    #[napi]
    pub fn lifters(&self) -> Vec<bool> {
        self.0.slides.iter().map(|s| s.2).collect()
    }

    /// Where the halves meet, along the pull.
    #[napi(getter)]
    pub fn height(&self) -> f64 {
        self.0.height
    }
}

/// How a mould is made.
#[napi(object)]
pub struct MouldWays {
    /// The ways pieces may go out sideways.
    pub slides: Option<Vec<Vec<f64>>>,
    /// The ways pieces of the core may go up leaning.
    pub lifters: Option<Vec<Vec<f64>>>,
}

fn sheet(size: Option<Vec<f64>>) -> Result<[f64; 2]> {
    size.map_or(Ok([420.0, 297.0]), |s| arr(&s, "a sheet's size"))
}

#[napi]
impl JsSolid {
    /// The front, side, top and corner views of it on a sheet, 420 by 297
    /// unless given.
    #[napi]
    pub fn drawing(&self, size: Option<Vec<f64>>, third_angle: Option<bool>) -> Result<JsDrawing> {
        let made = self.0.drawing(sheet(size)?, third_angle.unwrap_or(false));
        Ok(JsDrawing(made))
    }

    /// A solid of bent sheet laid flat, from one of its flat faces. `k` is
    /// where in the thickness the metal keeps its length, 0 to 1; 0.44
    /// unless given.
    #[napi]
    pub fn unfold(&self, face: u32, k: Option<f64>) -> Result<JsUnfolded> {
        let laid = self.0.unfold(face as usize, k.unwrap_or(0.44));
        laid.map(JsUnfolded).map_err(err)
    }

    /// The halves of a mould for it, pulled apart along `pull`, with
    /// `margin` of steel round it.
    #[napi]
    pub fn mould(&self, pull: Vec<f64>, margin: f64, ways: Option<MouldWays>) -> Result<JsMould> {
        let ways = ways.unwrap_or(MouldWays {
            slides: None,
            lifters: None,
        });
        let slides = rows::<3>(&ways.slides.unwrap_or_default(), "a direction")?;
        let lifters = rows::<3>(&ways.lifters.unwrap_or_default(), "a direction")?;
        let pull = arr(&pull, "a direction")?;
        let made = self.0.mould(pull, margin, &slides, &lifters);
        made.map(JsMould).map_err(err)
    }
}

/// Where the mates have the parts.
#[napi(object)]
pub struct Solved {
    /// How many ways it may still move.
    pub freedom: u32,
    /// Where each part is: its origin, then a quaternion `x, y, z, w`.
    pub poses: Vec<Vec<f64>>,
    /// The mates that add nothing.
    pub redundant: Vec<u32>,
}

/// Two parts that are in each other.
#[napi(object)]
pub struct Clash {
    pub a: u32,
    pub b: u32,
    pub depth: f64,
    pub volume: f64,
}

/// A part and how many of it there are.
#[napi(object)]
pub struct PartCount {
    pub name: String,
    pub count: u32,
}

/// Parts held together by mates. Parts and mates go by the order they were
/// added in.
#[napi(js_name = "Assembly")]
pub struct JsAssembly(flat::FlatAssembly);

impl Default for JsAssembly {
    fn default() -> Self {
        Self::new()
    }
}

#[napi]
impl JsAssembly {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self(flat::FlatAssembly::new())
    }

    #[napi(factory)]
    pub fn from_json(text: String) -> Result<Self> {
        flat::FlatAssembly::from_json(&text).map(Self).map_err(err)
    }

    #[napi]
    pub fn to_json(&self) -> String {
        self.0.to_json()
    }

    /// Adds a part: its number.
    #[napi]
    pub fn add(&mut self, name: String, solid: &JsSolid) -> u32 {
        self.0.add(&name, &solid.0) as u32
    }

    #[napi]
    pub fn names(&self) -> Vec<String> {
        self.0.names()
    }

    /// Holds a part where it is, or with `false` lets it go.
    #[napi]
    pub fn fix(&mut self, part: u32, yes: Option<bool>) -> Result<()> {
        let done = self.0.fix(part as usize, yes.unwrap_or(true));
        done.map_err(err)
    }

    /// Puts a part somewhere: its origin, and how it is turned as a
    /// quaternion `[x, y, z, w]`.
    #[napi]
    pub fn place(&mut self, part: u32, origin: Vec<f64>, rotation: Option<Vec<f64>>) -> Result<()> {
        let origin = arr(&origin, "a point")?;
        let turned = match rotation {
            Some(r) => arr(&r, "a quaternion")?,
            None => [0.0, 0.0, 0.0, 1.0],
        };
        self.0.place(part as usize, origin, turned).map_err(err)
    }

    /// A mate between a plane of one part and a plane of another, which
    /// come to face each other: `fastened`, `revolute`, `slider`,
    /// `cylindrical`, `planar`, `ball` or `parallel`. Gives its number.
    #[napi]
    pub fn mate(
        &mut self,
        name: String,
        how: String,
        a: u32,
        on_a: Vec<f64>,
        b: u32,
        on_b: Vec<f64>,
    ) -> Result<u32> {
        let (on_a, on_b) = (arr(&on_a, "a plane")?, arr(&on_b, "a plane")?);
        let made = self
            .0
            .mate(&name, &how, a as usize, &on_a, b as usize, &on_b);
        made.map(|i| i as u32).map_err(err)
    }

    /// The same between a face of one and a face of the other.
    #[napi]
    pub fn mate_faces(
        &mut self,
        name: String,
        how: String,
        a: u32,
        face_a: u32,
        b: u32,
        face_b: u32,
    ) -> Result<u32> {
        let (a, b) = (a as usize, b as usize);
        let (face_a, face_b) = (face_a as usize, face_b as usize);
        let made = self.0.mate_faces(&name, &how, a, face_a, b, face_b);
        made.map(|i| i as u32).map_err(err)
    }

    /// Holds a mate at some place of one of its travels: `x`, `y`, `z`, or
    /// `turn` in radians.
    #[napi]
    pub fn hold(&mut self, mate: u32, along: String, at: Size) -> Result<()> {
        let done = self.0.hold(mate as usize, &along, &amount(&at));
        done.map_err(err)
    }

    /// Moves the parts to where the mates have them, with some numbers set
    /// by name.
    #[napi]
    pub fn solve(&mut self, numbers: Option<HashMap<String, f64>>) -> Result<Solved> {
        let s = self.0.solve(&crate::studio_cad::numbers(numbers));
        let s = s.map_err(err)?;
        Ok(Solved {
            freedom: s.freedom as u32,
            poses: s.poses.iter().map(|p| p.to_vec()).collect(),
            redundant: s.redundant.iter().map(|&m| m as u32).collect(),
        })
    }

    /// Where parts are in each other.
    #[napi]
    pub fn clashes(&self, tolerance: Option<f64>) -> Vec<Clash> {
        let all = self.0.clashes(tolerance.unwrap_or(1e-3));
        let one = |c: (usize, usize, f64, f64)| Clash {
            a: c.0 as u32,
            b: c.1 as u32,
            depth: c.2,
            volume: c.3,
        };
        all.into_iter().map(one).collect()
    }

    /// Each different part and how many of it there are.
    #[napi]
    pub fn parts_list(&self) -> Vec<PartCount> {
        let one = |p: (String, usize)| PartCount {
            name: p.0,
            count: p.1 as u32,
        };
        self.0.parts_list().into_iter().map(one).collect()
    }

    /// The front, side, top and corner views of it on a sheet.
    #[napi]
    pub fn drawing(&self, size: Option<Vec<f64>>, third_angle: Option<bool>) -> Result<JsDrawing> {
        let made = self.0.drawing(sheet(size)?, third_angle.unwrap_or(false));
        Ok(JsDrawing(made))
    }
}

/// A part to be milled from above. Paths are lists of points `[x, y, z]`.
#[napi(js_name = "Milling")]
pub struct JsMilling(flat::FlatMilling);

#[napi]
impl JsMilling {
    /// The part as the machine holds it: the cutter comes down the z of
    /// `setup`, a plane, which is the world's unless given.
    #[napi(constructor)]
    pub fn new(solid: &JsSolid, setup: Option<Vec<f64>>) -> Result<Self> {
        let setup = setup.map(|s| arr::<9>(&s, "a plane")).transpose()?;
        let made = flat::FlatMilling::new(&solid.0, setup.as_ref());
        made.map(Self).map_err(err)
    }

    /// The lowest and the highest corner of the part.
    #[napi]
    pub fn bounds(&self) -> Vec<Vec<f64>> {
        self.0.bounds().iter().map(|c| c.to_vec()).collect()
    }

    /// Clears what is not the part in levels, `down` each and `over` from
    /// one pass to the next.
    #[napi]
    pub fn rough(&self, diameter: f64, down: f64, over: f64, ball: Option<bool>) -> Result<Paths> {
        let made = self.0.rough(diameter, ball.unwrap_or(false), down, over);
        made.map(paths).map_err(err)
    }

    /// The same keeping the width of cut even.
    #[napi]
    pub fn adaptive(
        &self,
        diameter: f64,
        down: f64,
        over: f64,
        ball: Option<bool>,
    ) -> Result<Paths> {
        let made = self.0.adaptive(diameter, ball.unwrap_or(false), down, over);
        made.map(paths).map_err(err)
    }

    /// Round the walls in levels, `down` each.
    #[napi]
    pub fn contour(&self, diameter: f64, down: f64, ball: Option<bool>) -> Result<Paths> {
        let made = self.0.contour(diameter, ball.unwrap_or(false), down);
        made.map(paths).map_err(err)
    }

    /// To and fro over it with a ball, `over` apart and turned by `angle`
    /// from x.
    #[napi]
    pub fn parallel(
        &self,
        diameter: f64,
        over: f64,
        angle: Option<f64>,
        ball: Option<bool>,
    ) -> Result<Paths> {
        let (ball, angle) = (ball.unwrap_or(true), angle.unwrap_or(0.0));
        let made = self.0.parallel(diameter, ball, over, angle);
        made.map(paths).map_err(err)
    }

    /// Each hole of this diameter that is open upwards, drilled `past` its
    /// bottom.
    #[napi]
    pub fn drill(&self, diameter: f64, past: Option<f64>) -> Paths {
        paths(self.0.drill(diameter, past.unwrap_or(0.0)))
    }

    /// A thread cut in each hole that fits it.
    #[napi]
    pub fn thread(
        &self,
        cutter_diameter: f64,
        major: f64,
        pitch: f64,
        depth: Option<f64>,
        left: Option<bool>,
    ) -> Result<Paths> {
        let left = left.unwrap_or(false);
        let made = self.0.thread(cutter_diameter, major, pitch, depth, left);
        made.map(paths).map_err(err)
    }
}

/// Paths as G-code, in millimetres.
#[napi]
pub fn gcode(paths: Paths, feed_rate: f64, safe_z: Option<f64>) -> Result<String> {
    let mut all = Vec::new();
    for path in &paths {
        all.push(rows::<3>(path, "a point of a path")?);
    }
    flat::gcode(&all, feed_rate, safe_z).map_err(err)
}

/// Colours painted on the vertices of a mesh.
#[napi(js_name = "Colors")]
pub struct JsColors {
    inner: flat::FlatColors,
    positions: Vec<f32>,
    indices: Vec<u32>,
}

#[napi]
impl JsColors {
    /// A mesh that is white all over, or has the colours given.
    #[napi(constructor)]
    pub fn new(
        positions: Float32Array,
        indices: Uint32Array,
        colors: Option<Float32Array>,
    ) -> Result<Self> {
        let inner = flat::FlatColors::new(&positions, &indices, colors.as_deref());
        Ok(Self {
            inner: inner.map_err(err)?,
            positions: positions.to_vec(),
            indices: indices.to_vec(),
        })
    }

    /// One dab of a brush at a place on the mesh; `strength` is 0.5 unless
    /// given.
    #[napi]
    pub fn paint(
        &mut self,
        at: Vec<f64>,
        radius: f64,
        color: Vec<f64>,
        strength: Option<f64>,
    ) -> Result<()> {
        let strength = strength.unwrap_or(0.5) as f32;
        let done = self
            .inner
            .paint(f3(&at)?, radius as f32, strength, f3(&color)?);
        done.map_err(err)
    }

    /// The colours now, `r, g, b` for each vertex.
    #[napi]
    pub fn colors(&self) -> Result<Float32Array> {
        let all = self.inner.colors(&self.positions, &self.indices);
        all.map(Float32Array::new).map_err(err)
    }
}

/// The joints each vertex follows and how much.
#[napi(object)]
pub struct JointWeights {
    pub joints: Uint16Array,
    pub weights: Float32Array,
}

/// How much each vertex follows each joint, painted.
#[napi(js_name = "Weights")]
pub struct JsWeights {
    inner: flat::FlatWeights,
    positions: Vec<f32>,
    indices: Vec<u32>,
}

#[napi]
impl JsWeights {
    /// A mesh with the four joints and four weights of each vertex, as
    /// `Skeleton.weigh` gives them.
    #[napi(constructor)]
    pub fn new(
        positions: Float32Array,
        indices: Uint32Array,
        joints: Uint16Array,
        weights: Float32Array,
    ) -> Result<Self> {
        let inner = flat::FlatWeights::new(&positions, &indices, &joints, &weights);
        Ok(Self {
            inner: inner.map_err(err)?,
            positions: positions.to_vec(),
            indices: indices.to_vec(),
        })
    }

    /// One dab: the vertices near a place follow `joint` more, towards
    /// `value` (1 unless given).
    #[napi]
    pub fn paint(
        &mut self,
        at: Vec<f64>,
        radius: f64,
        joint: u32,
        value: Option<f64>,
        strength: Option<f64>,
    ) -> Result<()> {
        let (value, strength) = (value.unwrap_or(1.0) as f32, strength.unwrap_or(0.5) as f32);
        let done = self
            .inner
            .paint(f3(&at)?, radius as f32, strength, joint, value);
        done.map_err(err)
    }

    /// Evens out how much the vertices near a place follow a joint.
    #[napi]
    pub fn smooth(
        &mut self,
        at: Vec<f64>,
        radius: f64,
        joint: u32,
        strength: Option<f64>,
    ) -> Result<()> {
        let strength = strength.unwrap_or(0.5) as f32;
        let done = self.inner.smooth(f3(&at)?, radius as f32, strength, joint);
        done.map_err(err)
    }

    /// Keeps a joint's share as it is while others are painted.
    #[napi]
    pub fn lock(&mut self, joint: u32, on: Option<bool>) {
        self.inner.lock(joint, on.unwrap_or(true));
    }

    /// How much each vertex follows one joint.
    #[napi]
    pub fn shares(&self, joint: u32) -> Float32Array {
        Float32Array::new(self.inner.shares(joint))
    }

    /// The four strongest joints and their weights for each vertex.
    #[napi]
    pub fn weights(&self) -> Result<JointWeights> {
        let all = self.inner.weights(&self.positions, &self.indices);
        let (joints, weights) = all.map_err(err)?;
        Ok(JointWeights {
            joints: Uint16Array::new(joints),
            weights: Float32Array::new(weights),
        })
    }
}

/// How a host's lines are kept.
#[napi(object)]
pub struct HostKeys {
    /// A key from `newKey`: with it the lines are encrypted.
    pub secret: Option<Uint8Array>,
    /// The public keys of those who may come in; anyone with the word
    /// unless given.
    pub only: Option<Vec<Uint8Array>>,
}

/// Someone on an encrypted line.
#[napi(object)]
pub struct Guest {
    pub site: u32,
    pub key: Uint8Array,
}

/// Where designs are shared over a network.
#[napi(js_name = "Host")]
pub struct JsHost(flat::FlatHost);

#[napi]
impl JsHost {
    /// Listens at an address, `"0.0.0.0:7000"` say; port 0 picks a free
    /// one.
    #[napi(constructor)]
    pub fn new(address: String, word: String, keys: Option<HostKeys>) -> Result<Self> {
        let keys = keys.unwrap_or(HostKeys {
            secret: None,
            only: None,
        });
        let host = match keys.secret {
            Some(secret) => {
                let only = keys.only.unwrap_or_default();
                let only: Result<Vec<[u8; 32]>> = only.iter().map(|k| key(k)).collect();
                flat::FlatHost::open_sealed(&address, &word, key(&secret)?, &only?)
            }
            None if keys.only.is_some_and(|o| !o.is_empty()) => {
                return Err(bad("keys are for a host with a secret"));
            }
            None => flat::FlatHost::open(&address, &word),
        };
        host.map(Self).map_err(err)
    }

    #[napi(getter)]
    pub fn address(&self) -> String {
        self.0.address()
    }

    /// Lets others join in on a design, by a name.
    #[napi]
    pub fn share(
        &self,
        name: String,
        design: &JsDesign,
        numbers: Option<HashMap<String, f64>>,
    ) -> Result<()> {
        let numbers = crate::studio_cad::numbers(numbers);
        self.0.share(&name, &design.0, &numbers).map_err(err)
    }

    /// A design with every change so far, for `resume`.
    #[napi]
    pub fn save(&self, name: String) -> Option<String> {
        self.0.save(&name)
    }

    #[napi]
    pub fn resume(&self, name: String, saved: String) -> Result<()> {
        self.0.resume(&name, &saved).map_err(err)
    }

    /// How many are there now.
    #[napi]
    pub fn guests(&self, name: String) -> u32 {
        self.0.guests(&name) as u32
    }

    /// Who is there on encrypted lines.
    #[napi]
    pub fn who(&self, name: String) -> Vec<Guest> {
        let one = |w: (u32, [u8; 32])| Guest {
            site: w.0,
            key: Uint8Array::new(w.1.to_vec()),
        };
        self.0.who(&name).into_iter().map(one).collect()
    }
}

/// How a line to a host is kept.
#[napi(object)]
pub struct MeetingKeys {
    /// One's own key from `newKey`: with it the line is encrypted.
    pub secret: Option<Uint8Array>,
    /// The host's public key: no other host is spoken to.
    pub host: Option<Uint8Array>,
}

/// A design that is shared at a host. Nothing here waits unless `wait` is
/// called, which holds the thread for as long as it is given.
#[napi(js_name = "Meeting")]
pub struct JsMeeting(flat::FlatMeeting);

#[napi]
impl JsMeeting {
    /// Joins in on what a host shares by a name.
    #[napi(constructor)]
    pub fn new(
        address: String,
        word: String,
        name: String,
        keys: Option<MeetingKeys>,
    ) -> Result<Self> {
        let keys = keys.unwrap_or(MeetingKeys {
            secret: None,
            host: None,
        });
        let joined = match keys.secret {
            Some(secret) => {
                let host = keys.host.map(|h| key(&h)).transpose()?;
                flat::FlatMeeting::join_sealed(&address, &word, &name, key(&secret)?, host)
            }
            None if keys.host.is_some() => {
                return Err(bad("a host's key is for a line with a secret"));
            }
            None => flat::FlatMeeting::join(&address, &word, &name),
        };
        joined.map(Self).map_err(err)
    }

    /// One's own number here.
    #[napi(getter)]
    pub fn site(&self) -> u32 {
        self.0.site()
    }

    /// The design as it is here now, to change and give to `setDesign`.
    #[napi]
    pub fn design(&self) -> JsDesign {
        JsDesign(self.0.design())
    }

    /// Puts a changed design in its place: what differs is sent by `sync`.
    #[napi]
    pub fn set_design(&mut self, design: &JsDesign) {
        self.0.set_design(&design.0);
    }

    /// Sets one of the numbers that are shared with the design.
    #[napi]
    pub fn set_number(&mut self, name: String, value: f64) -> Result<()> {
        self.0.set_number(&name, value).map_err(err)
    }

    /// Builds the design with the numbers that are shared.
    #[napi]
    pub fn rebuild(&mut self) -> Result<JsSolid> {
        self.0.rebuild().map(JsSolid).map_err(err)
    }

    /// Sends what was changed here and takes in what the others did,
    /// without waiting: how many changes came.
    #[napi]
    pub fn sync(&mut self) -> Result<u32> {
        self.0.sync().map(|n| n as u32).map_err(err)
    }

    /// The same, waiting so many seconds at most for something to come.
    #[napi]
    pub fn wait(&mut self, seconds: f64) -> Result<u32> {
        self.0.wait(seconds).map(|n| n as u32).map_err(err)
    }

    /// Connects again after the line was lost.
    #[napi]
    pub fn rejoin(&mut self) -> Result<()> {
        self.0.rejoin().map_err(err)
    }
}

/// The two halves of a key.
#[napi(object)]
pub struct KeyPair {
    /// To keep.
    pub secret: Uint8Array,
    /// To give to others.
    pub public: Uint8Array,
}

/// A new key for encrypted lines.
#[napi]
pub fn new_key() -> Result<KeyPair> {
    let (secret, public) = flat::new_key().map_err(err)?;
    Ok(KeyPair {
        secret: Uint8Array::new(secret.to_vec()),
        public: Uint8Array::new(public.to_vec()),
    })
}

/// The public half of a key from its secret half.
#[napi]
pub fn public_key(secret: Uint8Array) -> Result<Uint8Array> {
    let public = flat::public_key(key(&secret)?).map_err(err)?;
    Ok(Uint8Array::new(public.to_vec()))
}
