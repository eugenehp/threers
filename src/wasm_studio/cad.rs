//! Parts made step by step, assemblies, drawing sheets, sheet metal, moulds,
//! milling paths and painting for the browser, through [`crate::flat`].
//!
//! ```js
//! const d = new Design(0.001);
//! const s = d.sketch("outline", { outlines: [[[0, 0], [40, 0], [40, 30], [0, 30]]] });
//! d.extrude("block", s, "thick");
//! const part = d.rebuild(["thick"], new Float64Array([5]));
//! console.log(part.volume(), part.drawing().toSvg().length);
//! ```
//!
//! A size is a number or a formula of named numbers, `"2 * thick"`. A plane
//! is nine numbers: a point on it, its x and its y. Sharing a design over a
//! network is not here: a page cannot listen, and the line is plain TCP.

use super::{err, f3, Design, Solid};
use crate::flat;
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::prelude::*;

fn bad(why: &str) -> JsError {
    JsError::new(why)
}

fn arr<const N: usize>(a: &[f64], what: &str) -> Result<[f64; N], JsError> {
    let n = a.len();
    a.try_into()
        .map_err(|_| bad(&format!("{what} is {N} numbers, and {n} were given")))
}

/// A list of lists of `N` numbers; nothing where there is none.
fn rows<const N: usize>(all: &JsValue, what: &str) -> Result<Vec<[f64; N]>, JsError> {
    if all.is_undefined() || all.is_null() {
        return Ok(Vec::new());
    }
    if !Array::is_array(all) {
        return Err(bad(&format!("{what}s come as a list")));
    }
    let mut out = Vec::new();
    for one in Array::from(all).iter() {
        let mut row = Vec::new();
        for v in Array::from(&one).iter() {
            row.push(
                v.as_f64()
                    .ok_or_else(|| bad(&format!("{what} is numbers")))?,
            );
        }
        out.push(arr(&row, what)?);
    }
    Ok(out)
}

fn field(of: &JsValue, name: &str) -> JsValue {
    Reflect::get(of, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

fn set(on: &Object, name: &str, value: JsValue) {
    let _ = Reflect::set(on, &JsValue::from_str(name), &value);
}

fn numbers_of(list: &[f64]) -> JsValue {
    list.iter()
        .map(|&v| JsValue::from_f64(v))
        .collect::<Array>()
        .into()
}

fn lists<const N: usize>(all: &[[f64; N]]) -> Array {
    all.iter().map(|r| numbers_of(r)).collect()
}

const XY: [f64; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn amount(size: &JsValue) -> Result<flat::Amount, JsError> {
    if let Some(n) = size.as_f64() {
        Ok(flat::Amount::Number(n))
    } else if let Some(f) = size.as_string() {
        Ok(flat::Amount::Formula(f))
    } else {
        Err(bad("a size is a number or a formula"))
    }
}

fn maybe(size: &JsValue) -> Result<Option<flat::Amount>, JsError> {
    if size.is_undefined() || size.is_null() {
        return Ok(None);
    }
    amount(size).map(Some)
}

fn places(all: &[u32]) -> Vec<usize> {
    all.iter().map(|&i| i as usize).collect()
}

fn named(names: Vec<String>, values: &[f64]) -> Result<Vec<(String, f64)>, JsError> {
    if names.len() != values.len() {
        return Err(bad("there is a value for each name"));
    }
    Ok(names.into_iter().zip(values.iter().copied()).collect())
}

fn paths(all: Vec<Vec<[f64; 3]>>) -> Array {
    all.iter().map(|p| JsValue::from(lists(p))).collect()
}

fn sheet(size: Option<Vec<f64>>) -> Result<[f64; 2], JsError> {
    size.map_or(Ok([420.0, 297.0]), |s| arr(&s, "a sheet's size"))
}

#[wasm_bindgen]
impl Design {
    /// An empty one. `tolerance` is how near two points are one; 0.001
    /// unless given.
    #[wasm_bindgen(constructor)]
    pub fn new(tolerance: Option<f64>) -> Result<Design, JsError> {
        let made = flat::Design::new(tolerance.unwrap_or(1e-3));
        made.map(Design).map_err(err)
    }

    /// A sketch on a plane, from `{ outlines, circles, points, plane }`:
    /// closed outlines through points `[x, y]`, circles as `[x, y, radius]`,
    /// points, which holes are made at, and the plane, the world's x and y
    /// unless given. Gives its place among the features.
    pub fn sketch(&mut self, name: &str, shapes: JsValue) -> Result<u32, JsError> {
        let mut outlines = Vec::new();
        let given = field(&shapes, "outlines");
        if Array::is_array(&given) {
            for outline in Array::from(&given).iter() {
                outlines.push(rows::<2>(&outline, "a point of a sketch")?);
            }
        }
        let circles = rows::<3>(&field(&shapes, "circles"), "a circle")?;
        let points = rows::<2>(&field(&shapes, "points"), "a point of a sketch")?;
        let on = field(&shapes, "plane");
        let on = if on.is_undefined() || on.is_null() {
            XY
        } else {
            rows::<9>(&Array::of1(&on), "a plane")?[0]
        };
        let made = self.0.sketch(name, &on, &outlines, &circles, &points);
        made.map(|i| i as u32).map_err(err)
    }

    /// Material from a sketch, so far out of its plane.
    pub fn extrude(&mut self, name: &str, sketch: u32, height: JsValue) -> Result<u32, JsError> {
        let made = self.0.extrude(name, sketch as usize, &amount(&height)?);
        made.map(|i| i as u32).map_err(err)
    }

    /// Material taken away under a sketch, between two heights over it.
    pub fn cut(
        &mut self,
        name: &str,
        sketch: u32,
        start: JsValue,
        end: JsValue,
    ) -> Result<u32, JsError> {
        let (start, end) = (amount(&start)?, amount(&end)?);
        let made = self.0.cut(name, sketch as usize, &start, &end);
        made.map(|i| i as u32).map_err(err)
    }

    /// A hole at each point of a sketch, going down from its plane: through
    /// everything, or so deep.
    pub fn hole(
        &mut self,
        name: &str,
        sketch: u32,
        diameter: JsValue,
        depth: JsValue,
    ) -> Result<u32, JsError> {
        let (diameter, depth) = (amount(&diameter)?, maybe(&depth)?);
        let made = self
            .0
            .hole(name, sketch as usize, &diameter, depth.as_ref());
        made.map(|i| i as u32).map_err(err)
    }

    /// The two ends of each edge of the part as it was last built:
    /// `[x, y, z, x, y, z]`.
    pub fn edges(&self) -> Result<Array, JsError> {
        self.0.edges().map(|all| lists(&all)).map_err(err)
    }

    /// Edges rounded, by their numbers in `edges()`.
    pub fn fillet(&mut self, name: &str, edges: &[u32], radius: JsValue) -> Result<u32, JsError> {
        let made = self.0.fillet(name, &places(edges), &amount(&radius)?);
        made.map(|i| i as u32).map_err(err)
    }

    /// Sheet metal: a wall bent up from each of some edges of a plate. With
    /// `closed`, walls that meet at a corner are brought that near.
    pub fn flange(
        &mut self,
        name: &str,
        edges: &[u32],
        length: JsValue,
        radius: JsValue,
        closed: JsValue,
    ) -> Result<u32, JsError> {
        let (length, radius, closed) = (amount(&length)?, amount(&radius)?, maybe(&closed)?);
        let edges = places(edges);
        let made = self
            .0
            .flange(name, &edges, &length, &radius, closed.as_ref());
        made.map(|i| i as u32).map_err(err)
    }

    /// Features again in a row: `count` of them, `spacing` apart.
    pub fn pattern(
        &mut self,
        name: &str,
        features: &[u32],
        along: &[f64],
        spacing: JsValue,
        count: JsValue,
    ) -> Result<u32, JsError> {
        let along = arr(along, "a direction")?;
        let (spacing, count) = (amount(&spacing)?, amount(&count)?);
        let features = places(features);
        let made = self.0.pattern(name, &features, along, &spacing, &count);
        made.map(|i| i as u32).map_err(err)
    }

    /// Features again all the way round a line.
    #[wasm_bindgen(js_name = patternRound)]
    pub fn pattern_round(
        &mut self,
        name: &str,
        features: &[u32],
        about: &[f64],
        axis: &[f64],
        count: JsValue,
    ) -> Result<u32, JsError> {
        let (about, axis) = (arr(about, "a point")?, arr(axis, "a direction")?);
        let features = places(features);
        let made = self
            .0
            .pattern_round(name, &features, about, axis, &amount(&count)?);
        made.map(|i| i as u32).map_err(err)
    }

    /// Features again on the other side of a plane.
    pub fn mirror(&mut self, name: &str, features: &[u32], plane: &[f64]) -> Result<u32, JsError> {
        let plane = arr(plane, "a plane")?;
        let made = self.0.mirror(name, &places(features), &plane);
        made.map(|i| i as u32).map_err(err)
    }

    /// Leaves a feature out of the part, or with `false` puts it back.
    pub fn suppress(&mut self, feature: u32, yes: Option<bool>) -> Result<(), JsError> {
        let done = self.0.suppress(feature as usize, yes.unwrap_or(true));
        done.map_err(err)
    }

    /// Takes a feature out of the list.
    pub fn remove(&mut self, feature: u32) -> Result<(), JsError> {
        self.0.remove(feature as usize).map_err(err)
    }
}

/// A drawing sheet as lines and text.
#[wasm_bindgen]
pub struct Drawing(flat::FlatDrawing);

#[wasm_bindgen]
impl Drawing {
    #[wasm_bindgen(js_name = toSvg)]
    pub fn to_svg(&self) -> String {
        self.0.to_svg()
    }

    #[wasm_bindgen(js_name = toDxf)]
    pub fn to_dxf(&self) -> String {
        self.0.to_dxf()
    }

    #[wasm_bindgen(js_name = toPdf)]
    pub fn to_pdf(&self) -> Vec<u8> {
        self.0.to_pdf()
    }

    /// How many lines and how many texts are on it.
    pub fn counts(&self) -> Vec<u32> {
        self.0.counts().map(|n| n as u32).to_vec()
    }
}

/// A bent sheet laid flat.
#[wasm_bindgen]
pub struct Unfolded(flat::Unfolded);

#[wasm_bindgen]
impl Unfolded {
    /// Its outline first, then its holes, each as points `[x, y]`.
    #[wasm_bindgen(getter)]
    pub fn outlines(&self) -> Array {
        let all = self.0.outlines.iter();
        all.map(|o| JsValue::from(lists(o))).collect()
    }

    /// Each bend: the two ends of its line, its angle and its inside radius.
    #[wasm_bindgen(getter)]
    pub fn bends(&self) -> Array {
        lists(&self.0.bends)
    }

    #[wasm_bindgen(getter)]
    pub fn size(&self) -> Vec<f64> {
        self.0.size.to_vec()
    }

    #[wasm_bindgen(getter)]
    pub fn thickness(&self) -> f64 {
        self.0.thickness
    }

    #[wasm_bindgen(getter)]
    pub fn area(&self) -> f64 {
        self.0.area
    }

    #[wasm_bindgen(js_name = toDxf)]
    pub fn to_dxf(&self) -> String {
        self.0.dxf.clone()
    }
}

/// The two halves of a mould, and the pieces that move apart from them.
#[wasm_bindgen]
pub struct Mould(flat::FlatMould);

#[wasm_bindgen]
impl Mould {
    #[wasm_bindgen(getter)]
    pub fn cavity(&self) -> Solid {
        Solid(self.0.cavity.clone())
    }

    #[wasm_bindgen(getter)]
    pub fn core(&self) -> Solid {
        Solid(self.0.core.clone())
    }

    /// The pieces that move.
    pub fn slides(&self) -> Vec<Solid> {
        let all = self.0.slides.iter();
        all.map(|s| Solid(s.0.clone())).collect()
    }

    /// The way each of them goes.
    #[wasm_bindgen(js_name = slideWays)]
    pub fn slide_ways(&self) -> Array {
        self.0.slides.iter().map(|s| numbers_of(&s.1)).collect()
    }

    /// Which of them are lifters.
    pub fn lifters(&self) -> Array {
        let all = self.0.slides.iter();
        all.map(|s| JsValue::from_bool(s.2)).collect()
    }

    /// Where the halves meet, along the pull.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> f64 {
        self.0.height
    }
}

#[wasm_bindgen]
impl Solid {
    /// The front, side, top and corner views of it on a sheet, 420 by 297
    /// unless given.
    pub fn drawing(
        &self,
        size: Option<Vec<f64>>,
        third_angle: Option<bool>,
    ) -> Result<Drawing, JsError> {
        let made = self.0.drawing(sheet(size)?, third_angle.unwrap_or(false));
        Ok(Drawing(made))
    }

    /// A solid of bent sheet laid flat, from one of its flat faces. `k` is
    /// where in the thickness the metal keeps its length, 0 to 1; 0.44
    /// unless given.
    pub fn unfold(&self, face: u32, k: Option<f64>) -> Result<Unfolded, JsError> {
        let laid = self.0.unfold(face as usize, k.unwrap_or(0.44));
        laid.map(Unfolded).map_err(err)
    }

    /// The halves of a mould for it, pulled apart along `pull`, with
    /// `margin` of steel round it. `ways` may be `{ slides, lifters }`: the
    /// ways pieces may go out sideways, and the ways pieces of the core may
    /// go up leaning.
    pub fn mould(&self, pull: &[f64], margin: f64, ways: JsValue) -> Result<Mould, JsError> {
        let slides = rows::<3>(&field(&ways, "slides"), "a direction")?;
        let lifters = rows::<3>(&field(&ways, "lifters"), "a direction")?;
        let pull = arr(pull, "a direction")?;
        let made = self.0.mould(pull, margin, &slides, &lifters);
        made.map(Mould).map_err(err)
    }
}

/// Parts held together by mates. Parts and mates go by the order they were
/// added in.
#[wasm_bindgen]
pub struct Assembly(flat::FlatAssembly);

impl Default for Assembly {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl Assembly {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Assembly {
        Assembly(flat::FlatAssembly::new())
    }

    #[wasm_bindgen(js_name = fromJson)]
    pub fn from_json(text: &str) -> Result<Assembly, JsError> {
        flat::FlatAssembly::from_json(text)
            .map(Assembly)
            .map_err(err)
    }

    #[wasm_bindgen(js_name = toJson)]
    pub fn to_json(&self) -> String {
        self.0.to_json()
    }

    /// Adds a part: its number.
    pub fn add(&mut self, name: &str, solid: &Solid) -> u32 {
        self.0.add(name, &solid.0) as u32
    }

    pub fn names(&self) -> Vec<String> {
        self.0.names()
    }

    /// Holds a part where it is, or with `false` lets it go.
    pub fn fix(&mut self, part: u32, yes: Option<bool>) -> Result<(), JsError> {
        let done = self.0.fix(part as usize, yes.unwrap_or(true));
        done.map_err(err)
    }

    /// Puts a part somewhere: its origin, and how it is turned as a
    /// quaternion `[x, y, z, w]`.
    pub fn place(
        &mut self,
        part: u32,
        origin: &[f64],
        rotation: Option<Vec<f64>>,
    ) -> Result<(), JsError> {
        let origin = arr(origin, "a point")?;
        let turned = match rotation {
            Some(r) => arr(&r, "a quaternion")?,
            None => [0.0, 0.0, 0.0, 1.0],
        };
        self.0.place(part as usize, origin, turned).map_err(err)
    }

    /// A mate between a plane of one part and a plane of another, which
    /// come to face each other: `fastened`, `revolute`, `slider`,
    /// `cylindrical`, `planar`, `ball` or `parallel`. Gives its number.
    pub fn mate(
        &mut self,
        name: &str,
        how: &str,
        a: u32,
        on_a: &[f64],
        b: u32,
        on_b: &[f64],
    ) -> Result<u32, JsError> {
        let (on_a, on_b) = (arr(on_a, "a plane")?, arr(on_b, "a plane")?);
        let made = self.0.mate(name, how, a as usize, &on_a, b as usize, &on_b);
        made.map(|i| i as u32).map_err(err)
    }

    /// The same between a face of one and a face of the other.
    #[wasm_bindgen(js_name = mateFaces)]
    pub fn mate_faces(
        &mut self,
        name: &str,
        how: &str,
        a: u32,
        face_a: u32,
        b: u32,
        face_b: u32,
    ) -> Result<u32, JsError> {
        let (a, b) = (a as usize, b as usize);
        let (face_a, face_b) = (face_a as usize, face_b as usize);
        let made = self.0.mate_faces(name, how, a, face_a, b, face_b);
        made.map(|i| i as u32).map_err(err)
    }

    /// Holds a mate at some place of one of its travels: `x`, `y`, `z`, or
    /// `turn` in radians.
    pub fn hold(&mut self, mate: u32, along: &str, at: JsValue) -> Result<(), JsError> {
        let done = self.0.hold(mate as usize, along, &amount(&at)?);
        done.map_err(err)
    }

    /// Moves the parts to where the mates have them, with some numbers set:
    /// their names, and a value for each. Gives `{ freedom, poses,
    /// redundant }`: how many ways it may still move, where each part is
    /// (its origin, then a quaternion `x, y, z, w`), and the mates that add
    /// nothing.
    pub fn solve(
        &mut self,
        names: Option<Vec<String>>,
        values: Option<Vec<f64>>,
    ) -> Result<Object, JsError> {
        let numbers = named(names.unwrap_or_default(), &values.unwrap_or_default())?;
        let s = self.0.solve(&numbers).map_err(err)?;
        let out = Object::new();
        set(&out, "freedom", JsValue::from_f64(s.freedom as f64));
        set(&out, "poses", lists(&s.poses).into());
        let redundant: Vec<f64> = s.redundant.iter().map(|&m| m as f64).collect();
        set(&out, "redundant", numbers_of(&redundant));
        Ok(out)
    }

    /// Where parts are in each other, each as `{ a, b, depth, volume }`.
    pub fn clashes(&self, tolerance: Option<f64>) -> Array {
        let all = self.0.clashes(tolerance.unwrap_or(1e-3));
        let one = |c: (usize, usize, f64, f64)| {
            let out = Object::new();
            set(&out, "a", JsValue::from_f64(c.0 as f64));
            set(&out, "b", JsValue::from_f64(c.1 as f64));
            set(&out, "depth", JsValue::from_f64(c.2));
            set(&out, "volume", JsValue::from_f64(c.3));
            JsValue::from(out)
        };
        all.into_iter().map(one).collect()
    }

    /// Each different part and how many of it there are, as `{ name,
    /// count }`.
    #[wasm_bindgen(js_name = partsList)]
    pub fn parts_list(&self) -> Array {
        let one = |p: (String, usize)| {
            let out = Object::new();
            set(&out, "name", JsValue::from_str(&p.0));
            set(&out, "count", JsValue::from_f64(p.1 as f64));
            JsValue::from(out)
        };
        self.0.parts_list().into_iter().map(one).collect()
    }

    /// The front, side, top and corner views of it on a sheet.
    pub fn drawing(
        &self,
        size: Option<Vec<f64>>,
        third_angle: Option<bool>,
    ) -> Result<Drawing, JsError> {
        let made = self.0.drawing(sheet(size)?, third_angle.unwrap_or(false));
        Ok(Drawing(made))
    }
}

/// A part to be milled from above. Paths are lists of points `[x, y, z]`.
#[wasm_bindgen]
pub struct Milling(flat::FlatMilling);

#[wasm_bindgen]
impl Milling {
    /// The part as the machine holds it: the cutter comes down the z of
    /// `setup`, a plane, which is the world's unless given.
    #[wasm_bindgen(constructor)]
    pub fn new(solid: &Solid, setup: Option<Vec<f64>>) -> Result<Milling, JsError> {
        let setup = setup.map(|s| arr::<9>(&s, "a plane")).transpose()?;
        let made = flat::FlatMilling::new(&solid.0, setup.as_ref());
        made.map(Milling).map_err(err)
    }

    /// The lowest and the highest corner of the part.
    pub fn bounds(&self) -> Array {
        lists(&self.0.bounds())
    }

    /// Clears what is not the part in levels, `down` each and `over` from
    /// one pass to the next.
    pub fn rough(
        &self,
        diameter: f64,
        down: f64,
        over: f64,
        ball: Option<bool>,
    ) -> Result<Array, JsError> {
        let made = self.0.rough(diameter, ball.unwrap_or(false), down, over);
        made.map(paths).map_err(err)
    }

    /// The same keeping the width of cut even.
    pub fn adaptive(
        &self,
        diameter: f64,
        down: f64,
        over: f64,
        ball: Option<bool>,
    ) -> Result<Array, JsError> {
        let made = self.0.adaptive(diameter, ball.unwrap_or(false), down, over);
        made.map(paths).map_err(err)
    }

    /// Round the walls in levels, `down` each.
    pub fn contour(&self, diameter: f64, down: f64, ball: Option<bool>) -> Result<Array, JsError> {
        let made = self.0.contour(diameter, ball.unwrap_or(false), down);
        made.map(paths).map_err(err)
    }

    /// To and fro over it with a ball, `over` apart and turned by `angle`
    /// from x.
    pub fn parallel(
        &self,
        diameter: f64,
        over: f64,
        angle: Option<f64>,
        ball: Option<bool>,
    ) -> Result<Array, JsError> {
        let (ball, angle) = (ball.unwrap_or(true), angle.unwrap_or(0.0));
        let made = self.0.parallel(diameter, ball, over, angle);
        made.map(paths).map_err(err)
    }

    /// Each hole of this diameter that is open upwards, drilled `past` its
    /// bottom.
    pub fn drill(&self, diameter: f64, past: Option<f64>) -> Array {
        paths(self.0.drill(diameter, past.unwrap_or(0.0)))
    }

    /// A thread cut in each hole that fits it.
    pub fn thread(
        &self,
        cutter_diameter: f64,
        major: f64,
        pitch: f64,
        depth: Option<f64>,
        left: Option<bool>,
    ) -> Result<Array, JsError> {
        let left = left.unwrap_or(false);
        let made = self.0.thread(cutter_diameter, major, pitch, depth, left);
        made.map(paths).map_err(err)
    }
}

/// Paths as G-code, in millimetres.
#[wasm_bindgen]
pub fn gcode(paths: JsValue, feed_rate: f64, safe_z: Option<f64>) -> Result<String, JsError> {
    if !Array::is_array(&paths) {
        return Err(bad("paths come as a list"));
    }
    let mut all = Vec::new();
    for path in Array::from(&paths).iter() {
        all.push(rows::<3>(&path, "a point of a path")?);
    }
    flat::gcode(&all, feed_rate, safe_z).map_err(err)
}

/// Colours painted on the vertices of a mesh.
#[wasm_bindgen]
pub struct Colors {
    inner: flat::FlatColors,
    positions: Vec<f32>,
    indices: Vec<u32>,
}

#[wasm_bindgen]
impl Colors {
    /// A mesh that is white all over, or has the colours given.
    #[wasm_bindgen(constructor)]
    pub fn new(
        positions: Vec<f32>,
        indices: Vec<u32>,
        colors: Option<Vec<f32>>,
    ) -> Result<Colors, JsError> {
        let inner = flat::FlatColors::new(&positions, &indices, colors.as_deref());
        Ok(Colors {
            inner: inner.map_err(err)?,
            positions,
            indices,
        })
    }

    /// One dab of a brush at a place on the mesh; `strength` is 0.5 unless
    /// given.
    pub fn paint(
        &mut self,
        at: &[f64],
        radius: f64,
        color: &[f64],
        strength: Option<f64>,
    ) -> Result<(), JsError> {
        let strength = strength.unwrap_or(0.5) as f32;
        let done = self
            .inner
            .paint(f3(at)?, radius as f32, strength, f3(color)?);
        done.map_err(err)
    }

    /// The colours now, `r, g, b` for each vertex.
    pub fn colors(&self) -> Result<Vec<f32>, JsError> {
        let all = self.inner.colors(&self.positions, &self.indices);
        all.map_err(err)
    }
}

/// How much each vertex follows each joint, painted.
#[wasm_bindgen]
pub struct Weights {
    inner: flat::FlatWeights,
    positions: Vec<f32>,
    indices: Vec<u32>,
}

#[wasm_bindgen]
impl Weights {
    /// A mesh with the four joints and four weights of each vertex, as
    /// `Skeleton.weigh` gives them.
    #[wasm_bindgen(constructor)]
    pub fn new(
        positions: Vec<f32>,
        indices: Vec<u32>,
        joints: &[u16],
        weights: &[f32],
    ) -> Result<Weights, JsError> {
        let inner = flat::FlatWeights::new(&positions, &indices, joints, weights);
        Ok(Weights {
            inner: inner.map_err(err)?,
            positions,
            indices,
        })
    }

    /// One dab: the vertices near a place follow `joint` more, towards
    /// `value` (1 unless given).
    pub fn paint(
        &mut self,
        at: &[f64],
        radius: f64,
        joint: u32,
        value: Option<f64>,
        strength: Option<f64>,
    ) -> Result<(), JsError> {
        let (value, strength) = (value.unwrap_or(1.0) as f32, strength.unwrap_or(0.5) as f32);
        let done = self
            .inner
            .paint(f3(at)?, radius as f32, strength, joint, value);
        done.map_err(err)
    }

    /// Evens out how much the vertices near a place follow a joint.
    pub fn smooth(
        &mut self,
        at: &[f64],
        radius: f64,
        joint: u32,
        strength: Option<f64>,
    ) -> Result<(), JsError> {
        let strength = strength.unwrap_or(0.5) as f32;
        let done = self.inner.smooth(f3(at)?, radius as f32, strength, joint);
        done.map_err(err)
    }

    /// Keeps a joint's share as it is while others are painted.
    pub fn lock(&mut self, joint: u32, on: Option<bool>) {
        self.inner.lock(joint, on.unwrap_or(true));
    }

    /// How much each vertex follows one joint.
    pub fn shares(&self, joint: u32) -> Vec<f32> {
        self.inner.shares(joint)
    }

    /// The four strongest joints and their weights for each vertex, as
    /// `{ joints, weights }`.
    pub fn weights(&self) -> Result<Object, JsError> {
        let all = self.inner.weights(&self.positions, &self.indices);
        let (joints, weights) = all.map_err(err)?;
        let out = Object::new();
        set(
            &out,
            "joints",
            js_sys::Uint16Array::from(&joints[..]).into(),
        );
        set(
            &out,
            "weights",
            js_sys::Float32Array::from(&weights[..]).into(),
        );
        Ok(out)
    }
}
