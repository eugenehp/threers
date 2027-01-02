//! Solids and their files, skeletons, bent pictures, sculpting and fire for
//! the browser: [`crate::flat`] with camelCase names and typed arrays.
//!
//! ```js
//! import init, { Solid, rigFit } from "./pkg/threers.js";
//! await init();
//! const plate = Solid.cuboid([40, 30, 5]);
//! const hole = Solid.cylinder([0, 0, -5], [0, 0, 1], 6, 10);
//! const part = plate.subtract(hole);
//! console.log(part.volume(), part.toStep("plate").length);
//! ```
//!
//! Points are `[x, y, z]` arrays. Meshes are a `Float32Array` of `x, y, z`
//! for each vertex and a `Uint32Array` of three indices for each triangle;
//! pictures are RGBA in a `Uint8Array`.

use crate::flat;
use wasm_bindgen::prelude::*;

mod cad;
pub use cad::*;

fn err(e: flat::FlatError) -> JsError {
    JsError::new(&e.to_string())
}

fn v3(a: &[f64]) -> Result<[f64; 3], JsError> {
    match a {
        [x, y, z] => Ok([*x, *y, *z]),
        _ => Err(JsError::new("expected [x, y, z]")),
    }
}

fn f3(a: &[f64]) -> Result<[f32; 3], JsError> {
    Ok(v3(a)?.map(|c| c as f32))
}

/// A mesh as arrays.
#[wasm_bindgen]
pub struct MeshArrays(flat::FlatMesh);

#[wasm_bindgen]
impl MeshArrays {
    /// `x, y, z` for each vertex.
    #[wasm_bindgen(getter)]
    pub fn positions(&self) -> Vec<f32> {
        self.0.positions.clone()
    }

    /// Empty where the mesh has none.
    #[wasm_bindgen(getter)]
    pub fn normals(&self) -> Vec<f32> {
        self.0.normals.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn indices(&self) -> Vec<u32> {
        self.0.indices.clone()
    }
}

/// A skeleton, each joint after its parent.
#[wasm_bindgen]
pub struct Skeleton(flat::Skeleton);

/// Four joints and four weights for each vertex.
#[wasm_bindgen]
pub struct SkinWeights(Vec<u16>, Vec<f32>);

#[wasm_bindgen]
impl SkinWeights {
    #[wasm_bindgen(getter)]
    pub fn joints(&self) -> Vec<u16> {
        self.0.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn weights(&self) -> Vec<f32> {
        self.1.clone()
    }
}

#[wasm_bindgen]
impl Skeleton {
    /// From names, the number of each joint's parent or -1, and `x, y, z`
    /// for each joint.
    #[wasm_bindgen(constructor)]
    pub fn new(names: Vec<String>, parents: &[i32], positions: &[f64]) -> Skeleton {
        Skeleton(flat::Skeleton {
            names,
            parents: parents.to_vec(),
            positions: positions.to_vec(),
            ends: vec![f64::NAN; positions.len()],
        })
    }

    #[wasm_bindgen(getter)]
    pub fn names(&self) -> Vec<String> {
        self.0.names.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn parents(&self) -> Vec<i32> {
        self.0.parents.clone()
    }

    /// `x, y, z` for each joint.
    #[wasm_bindgen(getter)]
    pub fn positions(&self) -> Vec<f64> {
        self.0.positions.clone()
    }

    /// Where the bone of a joint without children ends; NaN where nowhere.
    #[wasm_bindgen(getter)]
    pub fn ends(&self) -> Vec<f64> {
        self.0.ends.clone()
    }

    /// How much each vertex of a mesh follows its joints.
    pub fn weigh(&self, positions: &[f32], indices: &[u32]) -> Result<SkinWeights, JsError> {
        let (joints, weights) = self.0.weigh(positions, indices).map_err(err)?;
        Ok(SkinWeights(joints, weights))
    }
}

/// A skeleton for the mesh of a figure with a head, two arms and two legs.
/// `up` is `[0, 1, 0]` and `cells` 96 unless given; `front` goes by its
/// feet. With `fingers`, five of three joints on each hand; with `fists`
/// too, a hand whose fingers are not found gets none, where the figure would
/// be refused.
#[wasm_bindgen(js_name = rigFit)]
pub fn rig_fit(
    positions: &[f32],
    indices: &[u32],
    up: Option<Vec<f64>>,
    front: Option<Vec<f64>>,
    cells: Option<u32>,
    fingers: Option<bool>,
    fists: Option<bool>,
) -> Result<Skeleton, JsError> {
    let mut with = flat::RigOptions::default();
    if let Some(up) = &up {
        with.up = v3(up)?;
    }
    if let Some(front) = &front {
        with.front = Some(v3(front)?);
    }
    with.cells = cells.map_or(with.cells, |c| c as usize);
    with.fingers = fingers.unwrap_or(false);
    with.fists = fists.unwrap_or(false);
    flat::Skeleton::fit(positions, indices, &with)
        .map(Skeleton)
        .map_err(err)
}

/// An RGBA picture bent by pins.
#[wasm_bindgen]
pub struct Puppet(flat::FlatPuppet);

#[wasm_bindgen]
impl Puppet {
    /// Of a picture, in triangles about `spacing` pixels wide.
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32, image: &[u8], spacing: f64) -> Result<Puppet, JsError> {
        flat::FlatPuppet::new(width, height, image, spacing)
            .map(Puppet)
            .map_err(err)
    }

    /// Sticks a pin in at a pixel, and gives its number.
    pub fn pin(&mut self, x: f64, y: f64) -> u32 {
        self.0.pin(x, y) as u32
    }

    /// Moves a pin, and with an `angle` turns what is round it by radians.
    #[wasm_bindgen(js_name = movePin)]
    pub fn move_pin(
        &mut self,
        pin: u32,
        x: f64,
        y: f64,
        angle: Option<f64>,
    ) -> Result<(), JsError> {
        self.0.move_pin(pin as usize, x, y, angle).map_err(err)
    }

    /// The picture as its pins have it now.
    pub fn draw(&mut self) -> Vec<u8> {
        self.0.draw()
    }

    /// Where the points of its triangles are now, `x, y` each.
    pub fn points(&mut self) -> Vec<f64> {
        self.0.mesh().0
    }

    pub fn triangles(&mut self) -> Vec<u32> {
        self.0.mesh().1
    }
}

/// Fire and smoke in a box of cells.
#[wasm_bindgen]
pub struct Fire(flat::FlatFire);

#[wasm_bindgen]
impl Fire {
    /// In a box from `lo` to `hi`, in cells of a size. An `explosion` burns
    /// much faster.
    #[wasm_bindgen(constructor)]
    pub fn new(
        lo: &[f64],
        hi: &[f64],
        cell: f32,
        explosion: Option<bool>,
    ) -> Result<Fire, JsError> {
        flat::FlatFire::new(f3(lo)?, f3(hi)?, cell, explosion.unwrap_or(false))
            .map(Fire)
            .map_err(err)
    }

    /// How many cells it has along x, y and z.
    #[wasm_bindgen(getter)]
    pub fn cells(&self) -> Vec<u32> {
        self.0.cells().map(|c| c as u32).to_vec()
    }

    /// Puts burning fuel in a ball for `time` seconds.
    #[wasm_bindgen(js_name = feedFuel)]
    pub fn feed_fuel(
        &mut self,
        center: &[f64],
        radius: f32,
        fuel: f32,
        time: f32,
    ) -> Result<(), JsError> {
        self.0.feed_fuel(f3(center)?, radius, fuel, time);
        Ok(())
    }

    /// Puts smoke of a temperature in a ball for `time` seconds.
    #[wasm_bindgen(js_name = feedSmoke)]
    pub fn feed_smoke(
        &mut self,
        center: &[f64],
        radius: f32,
        soot: f32,
        temperature: f32,
        time: f32,
    ) -> Result<(), JsError> {
        self.0
            .feed_smoke(f3(center)?, radius, soot, temperature, time);
        Ok(())
    }

    /// Makes a ball solid: the gas goes round it.
    pub fn block(&mut self, center: &[f64], radius: f32) -> Result<(), JsError> {
        self.0.block(f3(center)?, radius);
        Ok(())
    }

    pub fn step(&mut self, time: f32) {
        self.0.step(time);
    }

    #[wasm_bindgen(getter)]
    pub fn hottest(&self) -> f32 {
        self.0.hottest()
    }

    #[wasm_bindgen(getter, js_name = fuelLeft)]
    pub fn fuel_left(&self) -> f32 {
        self.0.fuel_left()
    }

    /// The temperature of each cell, x fastest.
    pub fn temperature(&self) -> Vec<f32> {
        self.0.temperature()
    }

    /// The soot in each cell, x fastest.
    pub fn soot(&self) -> Vec<f32> {
        self.0.soot()
    }
}

/// A mesh shaped with a brush.
#[wasm_bindgen]
pub struct Sculpt(flat::FlatSculpt);

#[wasm_bindgen]
impl Sculpt {
    #[wasm_bindgen(constructor)]
    pub fn new(positions: &[f32], indices: &[u32]) -> Result<Sculpt, JsError> {
        flat::FlatSculpt::new(positions, indices)
            .map(Sculpt)
            .map_err(err)
    }

    /// The tools there are.
    pub fn tools() -> Vec<String> {
        flat::FlatSculpt::TOOLS.map(String::from).to_vec()
    }

    /// One stroke of a tool through places on the mesh, `x, y, z` each.
    pub fn stroke(
        &mut self,
        tool: &str,
        radius: f32,
        strength: f32,
        places: &[f32],
        invert: Option<bool>,
    ) -> Result<(), JsError> {
        let invert = invert.unwrap_or(false);
        self.0
            .stroke(tool, radius, strength, invert, places)
            .map_err(err)
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    pub fn mesh(&self) -> MeshArrays {
        MeshArrays(self.0.mesh())
    }
}

/// A curved surface laid flat.
#[wasm_bindgen]
pub struct FlatPattern(flat::FlatPattern);

#[wasm_bindgen]
impl FlatPattern {
    /// `x, y` for each point.
    #[wasm_bindgen(getter)]
    pub fn points(&self) -> Vec<f64> {
        self.0.points.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn triangles(&self) -> Vec<u32> {
        self.0.triangles.clone()
    }

    /// The vertex of the surface that each point is.
    #[wasm_bindgen(getter)]
    pub fn from(&self) -> Vec<u32> {
        self.0.from.clone()
    }

    /// The least and the most that it is longer than the surface anywhere.
    #[wasm_bindgen(getter)]
    pub fn stretch(&self) -> Vec<f64> {
        self.0.stretch.to_vec()
    }

    /// To cut it out, as SVG.
    #[wasm_bindgen(getter)]
    pub fn svg(&self) -> String {
        self.0.svg.clone()
    }
}

/// Lays a surface of triangles flat, to cut from a sheet.
#[wasm_bindgen(js_name = flattenMesh)]
pub fn flatten_mesh(positions: &[f32], indices: &[u32]) -> Result<FlatPattern, JsError> {
    flat::flatten(positions, indices)
        .map(FlatPattern)
        .map_err(err)
}

/// A mesh of faces with four sides, mostly.
#[wasm_bindgen]
pub struct QuadMesh(Vec<f32>, Vec<u32>, Vec<u32>);

#[wasm_bindgen]
impl QuadMesh {
    #[wasm_bindgen(getter)]
    pub fn positions(&self) -> Vec<f32> {
        self.0.clone()
    }

    /// How many corners each face has.
    #[wasm_bindgen(getter)]
    pub fn counts(&self) -> Vec<u32> {
        self.1.clone()
    }

    /// The corners of the faces, one face after another.
    #[wasm_bindgen(getter)]
    pub fn corners(&self) -> Vec<u32> {
        self.2.clone()
    }
}

/// A mesh of about `quads` four-sided faces in place of one of triangles.
#[wasm_bindgen(js_name = quadRemesh)]
pub fn quad_remesh(positions: &[f32], indices: &[u32], quads: u32) -> Result<QuadMesh, JsError> {
    let (p, counts, corners) =
        flat::quad_remesh(positions, indices, quads as usize).map_err(err)?;
    Ok(QuadMesh(p, counts, corners))
}

/// A solid with exact faces.
#[wasm_bindgen]
pub struct Solid(flat::Solid);

/// Several solids, as a file may hold.
#[wasm_bindgen]
pub struct Solids(Vec<flat::Solid>);

#[wasm_bindgen]
impl Solids {
    #[wasm_bindgen(getter)]
    pub fn length(&self) -> u32 {
        self.0.len() as u32
    }

    /// One of them by its number.
    pub fn get(&self, index: u32) -> Result<Solid, JsError> {
        match self.0.get(index as usize) {
            Some(s) => Ok(Solid(s.clone())),
            None => Err(JsError::new(&format!("there is no solid {index}"))),
        }
    }
}

#[wasm_bindgen]
impl Solid {
    /// A box of a size, its middle at the origin.
    pub fn cuboid(size: &[f64]) -> Result<Solid, JsError> {
        Ok(Solid(flat::Solid::cuboid(v3(size)?)))
    }

    pub fn cylinder(
        base: &[f64],
        axis: &[f64],
        radius: f64,
        height: f64,
    ) -> Result<Solid, JsError> {
        let s = flat::Solid::cylinder(v3(base)?, v3(axis)?, radius, height);
        Ok(Solid(s))
    }

    pub fn cone(base: &[f64], axis: &[f64], radius: f64, height: f64) -> Result<Solid, JsError> {
        Ok(Solid(flat::Solid::cone(
            v3(base)?,
            v3(axis)?,
            radius,
            height,
        )))
    }

    pub fn sphere(center: &[f64], radius: f64) -> Result<Solid, JsError> {
        Ok(Solid(flat::Solid::sphere(v3(center)?, radius)))
    }

    pub fn torus(center: &[f64], axis: &[f64], major: f64, minor: f64) -> Result<Solid, JsError> {
        let s = flat::Solid::torus(v3(center)?, v3(axis)?, major, minor);
        Ok(Solid(s))
    }

    /// The solid of a STEP file.
    #[wasm_bindgen(js_name = fromStep)]
    pub fn from_step(text: &str, tolerance: Option<f64>) -> Result<Solid, JsError> {
        flat::Solid::from_step(text, tolerance.unwrap_or(1e-6))
            .map(Solid)
            .map_err(err)
    }

    /// The solids of an ACIS file, text or binary (SAT, SAB).
    #[wasm_bindgen(js_name = fromSat)]
    pub fn from_sat(data: &[u8], tolerance: Option<f64>) -> Result<Solids, JsError> {
        flat::Solid::from_sat(data, tolerance.unwrap_or(1e-6))
            .map(Solids)
            .map_err(err)
    }

    /// The bodies of an IGES file.
    #[wasm_bindgen(js_name = fromIges)]
    pub fn from_iges(text: &str, tolerance: Option<f64>) -> Result<Solids, JsError> {
        flat::Solid::from_iges(text, tolerance.unwrap_or(1e-6))
            .map(Solids)
            .map_err(err)
    }

    /// The same somewhere else.
    pub fn moved(&self, by: &[f64]) -> Result<Solid, JsError> {
        self.0.moved(v3(by)?).map(Solid).map_err(err)
    }

    pub fn union(&self, other: &Solid) -> Result<Solid, JsError> {
        self.0.union(&other.0).map(Solid).map_err(err)
    }

    pub fn subtract(&self, other: &Solid) -> Result<Solid, JsError> {
        self.0.subtract(&other.0).map(Solid).map_err(err)
    }

    pub fn intersect(&self, other: &Solid) -> Result<Solid, JsError> {
        self.0.intersect(&other.0).map(Solid).map_err(err)
    }

    #[wasm_bindgen(getter, js_name = faceCount)]
    pub fn face_count(&self) -> u32 {
        self.0.face_count() as u32
    }

    pub fn volume(&self) -> Result<f64, JsError> {
        self.0.volume().map_err(err)
    }

    pub fn area(&self) -> Result<f64, JsError> {
        self.0.area().map_err(err)
    }

    /// Where its weight is, if it is of one stuff.
    pub fn center(&self) -> Result<Vec<f64>, JsError> {
        self.0.center().map(|c| c.to_vec()).map_err(err)
    }

    /// `[min x, min y, min z, max x, max y, max z]`.
    pub fn bounds(&self) -> Vec<f64> {
        self.0.bounds().concat()
    }

    /// Triangles no further than `tolerance` from it.
    pub fn mesh(&self, tolerance: f64) -> Result<MeshArrays, JsError> {
        self.0.mesh(tolerance).map(MeshArrays).map_err(err)
    }

    /// As a STEP file.
    #[wasm_bindgen(js_name = toStep)]
    pub fn to_step(&self, name: Option<String>) -> Result<String, JsError> {
        self.0
            .to_step(name.as_deref().unwrap_or("part"))
            .map_err(err)
    }

    /// As an ACIS file of text (SAT).
    #[wasm_bindgen(js_name = toSat)]
    pub fn to_sat(&self) -> Result<String, JsError> {
        self.0.to_sat().map_err(err)
    }
}

/// A part as the list of what made it, from its JSON.
#[wasm_bindgen]
pub struct Design(flat::Design);

#[wasm_bindgen]
impl Design {
    #[wasm_bindgen(js_name = fromJson)]
    pub fn from_json(text: &str) -> Result<Design, JsError> {
        flat::Design::from_json(text).map(Design).map_err(err)
    }

    #[wasm_bindgen(js_name = toJson)]
    pub fn to_json(&self) -> String {
        self.0.to_json()
    }

    /// The names of its features, in order.
    pub fn features(&self) -> Vec<String> {
        self.0.features()
    }

    /// Builds it, with some numbers set: their names, and a value for each.
    pub fn rebuild(&mut self, names: Vec<String>, values: &[f64]) -> Result<Solid, JsError> {
        if names.len() != values.len() {
            return Err(JsError::new("there is a value for each name"));
        }
        let numbers: Vec<(String, f64)> = names.into_iter().zip(values.iter().copied()).collect();
        self.0.rebuild(&numbers).map(Solid).map_err(err)
    }
}

/// An AutoCAD drawing.
#[wasm_bindgen]
pub struct Dwg(flat::Dwg);

#[wasm_bindgen]
impl Dwg {
    /// Reads a `.dwg` of AutoCAD 2000 or later.
    pub fn read(data: &[u8]) -> Result<Dwg, JsError> {
        flat::Dwg::read(data).map(Dwg).map_err(err)
    }

    /// The year of its format.
    #[wasm_bindgen(getter)]
    pub fn version(&self) -> u32 {
        u32::from(self.0.version())
    }

    pub fn layers(&self) -> Vec<String> {
        self.0.layers()
    }

    pub fn blocks(&self) -> Vec<String> {
        self.0.blocks()
    }

    /// How many things are in model space, and how many on its sheets.
    pub fn counts(&self) -> Vec<u32> {
        self.0.counts().map(|c| c as u32).to_vec()
    }

    /// What was not read, as `name: count` lines.
    pub fn skipped(&self) -> Vec<String> {
        let all = self.0.skipped().into_iter();
        all.map(|(name, n)| format!("{name}: {n}")).collect()
    }

    /// As a file of AutoCAD 2000. Fails if something cannot be written in
    /// one: see `left`.
    pub fn write(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.0.write().map_err(err)?.0)
    }

    /// What `write` leaves out, as `name: count` lines.
    pub fn left(&self) -> Result<Vec<String>, JsError> {
        let (_, left) = self.0.write().map_err(err)?;
        Ok(left
            .into_iter()
            .map(|(name, n)| format!("{name}: {n}"))
            .collect())
    }
}
