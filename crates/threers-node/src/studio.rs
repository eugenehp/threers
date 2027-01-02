//! Solids and their files, skeletons, bent pictures, sculpting and fire,
//! through `threers::flat`.
//!
//! ```js
//! const { Solid, rigFit } = require("threers-node");
//! const plate = Solid.cuboid([40, 30, 5]);
//! const hole = Solid.cylinder([0, 0, -5], [0, 0, 1], 6, 10);
//! const part = plate.subtract(hole);
//! console.log(part.volume(), part.toStep("plate").length);
//! ```

use napi::bindgen_prelude::*;
use napi_derive::napi;
use threers::flat;

fn err(e: flat::FlatError) -> Error {
    Error::new(Status::InvalidArg, e.to_string())
}

fn v3(a: &[f64]) -> Result<[f64; 3]> {
    match a {
        [x, y, z] => Ok([*x, *y, *z]),
        _ => Err(Error::new(Status::InvalidArg, "expected [x, y, z]")),
    }
}

fn f3(a: &[f64]) -> Result<[f32; 3]> {
    Ok(v3(a)?.map(|c| c as f32))
}

/// A mesh: `x, y, z` for each vertex, and three indices for each triangle.
#[napi(object)]
pub struct MeshArrays {
    pub positions: Float32Array,
    /// Empty where the mesh has none.
    pub normals: Float32Array,
    pub indices: Uint32Array,
}

fn mesh(m: flat::FlatMesh) -> MeshArrays {
    MeshArrays {
        positions: Float32Array::new(m.positions),
        normals: Float32Array::new(m.normals),
        indices: Uint32Array::new(m.indices),
    }
}

// ---------------------------------------------------------------- rigging

/// How `rigFit` looks at a mesh.
#[napi(object)]
#[derive(Default)]
pub struct RigFitOptions {
    /// Which way is up: `[0, 1, 0]` unless given.
    pub up: Option<Vec<f64>>,
    /// Which way the figure looks; by its feet unless given.
    pub front: Option<Vec<f64>>,
    /// How many cells high it is taken to be, 24 to 400: 96 unless given.
    pub cells: Option<u32>,
    /// Five fingers of three joints on each hand.
    pub fingers: Option<bool>,
    /// With `fingers`: a hand whose fingers are not found, as a fist, gets
    /// none, where the figure would be refused.
    pub fists: Option<bool>,
}

/// A skeleton, each joint after its parent.
#[napi(object)]
pub struct SkeletonArrays {
    pub names: Vec<String>,
    /// The number of each joint's parent, or -1.
    pub parents: Vec<i32>,
    /// `x, y, z` for each joint.
    pub positions: Float64Array,
    /// Where the bone of a joint without children ends; NaN where nowhere.
    pub ends: Float64Array,
}

/// Four joints and four weights for each vertex.
#[napi(object)]
pub struct SkinWeights {
    pub joints: Uint16Array,
    pub weights: Float32Array,
}

/// A skeleton for the mesh of a figure with a head, two arms and two legs.
#[napi]
pub fn rig_fit(
    positions: Float32Array,
    indices: Uint32Array,
    options: Option<RigFitOptions>,
) -> Result<SkeletonArrays> {
    let o = options.unwrap_or_default();
    let mut with = flat::RigOptions::default();
    if let Some(up) = &o.up {
        with.up = v3(up)?;
    }
    if let Some(front) = &o.front {
        with.front = Some(v3(front)?);
    }
    with.cells = o.cells.map_or(with.cells, |c| c as usize);
    with.fingers = o.fingers.unwrap_or(false);
    with.fists = o.fists.unwrap_or(false);
    let s = flat::Skeleton::fit(&positions, &indices, &with).map_err(err)?;
    Ok(SkeletonArrays {
        names: s.names,
        parents: s.parents,
        positions: Float64Array::new(s.positions),
        ends: Float64Array::new(s.ends),
    })
}

/// How much each vertex of a mesh follows the joints of a skeleton.
#[napi]
pub fn rig_weigh(
    skeleton: SkeletonArrays,
    positions: Float32Array,
    indices: Uint32Array,
) -> Result<SkinWeights> {
    let s = flat::Skeleton {
        names: skeleton.names,
        parents: skeleton.parents,
        positions: skeleton.positions.to_vec(),
        ends: skeleton.ends.to_vec(),
    };
    let (joints, weights) = s.weigh(&positions, &indices).map_err(err)?;
    Ok(SkinWeights {
        joints: Uint16Array::new(joints),
        weights: Float32Array::new(weights),
    })
}

// ------------------------------------------------------------------- warp

/// An RGBA picture bent by pins.
#[napi(js_name = "Puppet")]
pub struct JsPuppet(flat::FlatPuppet);

/// Where the points of a puppet's triangles are: `x, y` for each.
#[napi(object)]
pub struct PuppetMesh {
    pub points: Float64Array,
    pub triangles: Uint32Array,
}

#[napi]
impl JsPuppet {
    /// Of a picture, in triangles about `spacing` pixels wide.
    #[napi(constructor)]
    pub fn new(width: u32, height: u32, image: Uint8Array, spacing: f64) -> Result<Self> {
        flat::FlatPuppet::new(width, height, &image, spacing)
            .map(Self)
            .map_err(err)
    }

    /// Sticks a pin in at a pixel, and gives its number.
    #[napi]
    pub fn pin(&mut self, x: f64, y: f64) -> u32 {
        self.0.pin(x, y) as u32
    }

    /// Moves a pin, and with an `angle` turns what is round it by radians.
    #[napi]
    pub fn move_pin(&mut self, pin: u32, x: f64, y: f64, angle: Option<f64>) -> Result<()> {
        self.0.move_pin(pin as usize, x, y, angle).map_err(err)
    }

    /// The picture as its pins have it now.
    #[napi]
    pub fn draw(&mut self) -> Uint8Array {
        Uint8Array::new(self.0.draw())
    }

    #[napi]
    pub fn mesh(&mut self) -> PuppetMesh {
        let (points, triangles) = self.0.mesh();
        PuppetMesh {
            points: Float64Array::new(points),
            triangles: Uint32Array::new(triangles),
        }
    }
}

// ------------------------------------------------------------------- fire

/// Fire and smoke in a box of cells.
#[napi(js_name = "Fire")]
pub struct JsFire(flat::FlatFire);

#[napi]
impl JsFire {
    /// In a box from `lo` to `hi`, in cells of a size. An `explosion` burns
    /// much faster.
    #[napi(constructor)]
    pub fn new(lo: Vec<f64>, hi: Vec<f64>, cell: f64, explosion: Option<bool>) -> Result<Self> {
        flat::FlatFire::new(f3(&lo)?, f3(&hi)?, cell as f32, explosion.unwrap_or(false))
            .map(Self)
            .map_err(err)
    }

    /// How many cells it has along x, y and z.
    #[napi(getter)]
    pub fn cells(&self) -> Vec<u32> {
        self.0.cells().map(|c| c as u32).to_vec()
    }

    /// Puts burning fuel in a ball for `time` seconds.
    #[napi]
    pub fn feed_fuel(&mut self, center: Vec<f64>, radius: f64, fuel: f64, time: f64) -> Result<()> {
        self.0
            .feed_fuel(f3(&center)?, radius as f32, fuel as f32, time as f32);
        Ok(())
    }

    /// Puts smoke of a temperature in a ball for `time` seconds.
    #[napi]
    pub fn feed_smoke(
        &mut self,
        center: Vec<f64>,
        radius: f64,
        soot: f64,
        temperature: f64,
        time: f64,
    ) -> Result<()> {
        let (soot, hot) = (soot as f32, temperature as f32);
        self.0
            .feed_smoke(f3(&center)?, radius as f32, soot, hot, time as f32);
        Ok(())
    }

    /// Makes a ball solid: the gas goes round it.
    #[napi]
    pub fn block(&mut self, center: Vec<f64>, radius: f64) -> Result<()> {
        self.0.block(f3(&center)?, radius as f32);
        Ok(())
    }

    #[napi]
    pub fn step(&mut self, time: f64) {
        self.0.step(time as f32);
    }

    #[napi(getter)]
    pub fn hottest(&self) -> f64 {
        f64::from(self.0.hottest())
    }

    #[napi(getter)]
    pub fn fuel_left(&self) -> f64 {
        f64::from(self.0.fuel_left())
    }

    /// The temperature of each cell, x fastest.
    #[napi]
    pub fn temperature(&self) -> Float32Array {
        Float32Array::new(self.0.temperature())
    }

    /// The soot in each cell, x fastest.
    #[napi]
    pub fn soot(&self) -> Float32Array {
        Float32Array::new(self.0.soot())
    }
}

// ----------------------------------------------------------------- sculpt

/// A mesh shaped with a brush.
#[napi(js_name = "Sculpt")]
pub struct JsSculpt(flat::FlatSculpt);

#[napi]
impl JsSculpt {
    #[napi(constructor)]
    pub fn new(positions: Float32Array, indices: Uint32Array) -> Result<Self> {
        flat::FlatSculpt::new(&positions, &indices)
            .map(Self)
            .map_err(err)
    }

    /// The tools there are.
    #[napi]
    pub fn tools() -> Vec<String> {
        flat::FlatSculpt::TOOLS.map(String::from).to_vec()
    }

    /// One stroke of a tool through places on the mesh, `x, y, z` each.
    #[napi]
    pub fn stroke(
        &mut self,
        tool: String,
        radius: f64,
        strength: f64,
        places: Float32Array,
        invert: Option<bool>,
    ) -> Result<()> {
        let invert = invert.unwrap_or(false);
        self.0
            .stroke(&tool, radius as f32, strength as f32, invert, &places)
            .map_err(err)
    }

    #[napi]
    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    #[napi]
    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    #[napi]
    pub fn mesh(&self) -> MeshArrays {
        mesh(self.0.mesh())
    }
}

// ---------------------------------------------------------------- flatten

/// A curved surface laid flat.
#[napi(object)]
pub struct FlatPattern {
    /// `x, y` for each point.
    pub points: Float64Array,
    pub triangles: Uint32Array,
    /// The vertex of the surface that each point is.
    pub from: Uint32Array,
    /// The least and the most that it is longer than the surface anywhere.
    pub stretch: Vec<f64>,
    /// To cut it out, as SVG.
    pub svg: String,
}

/// Lays a surface of triangles flat, to cut from a sheet.
#[napi]
pub fn flatten_mesh(positions: Float32Array, indices: Uint32Array) -> Result<FlatPattern> {
    let p = flat::flatten(&positions, &indices).map_err(err)?;
    Ok(FlatPattern {
        points: Float64Array::new(p.points),
        triangles: Uint32Array::new(p.triangles),
        from: Uint32Array::new(p.from),
        stretch: p.stretch.to_vec(),
        svg: p.svg,
    })
}

/// A mesh of faces with four sides, mostly.
#[napi(object)]
pub struct QuadMesh {
    pub positions: Float32Array,
    /// How many corners each face has.
    pub counts: Uint32Array,
    /// The corners of the faces, one face after another.
    pub corners: Uint32Array,
}

/// A mesh of about `quads` four-sided faces in place of one of triangles.
#[napi]
pub fn quad_remesh(positions: Float32Array, indices: Uint32Array, quads: u32) -> Result<QuadMesh> {
    let (p, counts, corners) =
        flat::quad_remesh(&positions, &indices, quads as usize).map_err(err)?;
    Ok(QuadMesh {
        positions: Float32Array::new(p),
        counts: Uint32Array::new(counts),
        corners: Uint32Array::new(corners),
    })
}

// ----------------------------------------------------------------- solids

/// A solid with exact faces.
#[napi(js_name = "Solid")]
pub struct JsSolid(pub(crate) flat::Solid);

#[napi]
impl JsSolid {
    /// A box of a size, its middle at the origin.
    #[napi(factory)]
    pub fn cuboid(size: Vec<f64>) -> Result<Self> {
        Ok(Self(flat::Solid::cuboid(v3(&size)?)))
    }

    #[napi(factory)]
    pub fn cylinder(base: Vec<f64>, axis: Vec<f64>, radius: f64, height: f64) -> Result<Self> {
        let s = flat::Solid::cylinder(v3(&base)?, v3(&axis)?, radius, height);
        Ok(Self(s))
    }

    #[napi(factory)]
    pub fn cone(base: Vec<f64>, axis: Vec<f64>, radius: f64, height: f64) -> Result<Self> {
        Ok(Self(flat::Solid::cone(
            v3(&base)?,
            v3(&axis)?,
            radius,
            height,
        )))
    }

    #[napi(factory)]
    pub fn sphere(center: Vec<f64>, radius: f64) -> Result<Self> {
        Ok(Self(flat::Solid::sphere(v3(&center)?, radius)))
    }

    #[napi(factory)]
    pub fn torus(center: Vec<f64>, axis: Vec<f64>, major: f64, minor: f64) -> Result<Self> {
        let s = flat::Solid::torus(v3(&center)?, v3(&axis)?, major, minor);
        Ok(Self(s))
    }

    /// The solid of a STEP file.
    #[napi(factory)]
    pub fn from_step(text: String, tolerance: Option<f64>) -> Result<Self> {
        flat::Solid::from_step(&text, tolerance.unwrap_or(1e-6))
            .map(Self)
            .map_err(err)
    }

    /// The solids of an ACIS file, text or binary (SAT, SAB).
    #[napi]
    pub fn from_sat(data: Uint8Array, tolerance: Option<f64>) -> Result<Vec<JsSolid>> {
        let all = flat::Solid::from_sat(&data, tolerance.unwrap_or(1e-6)).map_err(err)?;
        Ok(all.into_iter().map(JsSolid).collect())
    }

    /// The bodies of an IGES file.
    #[napi]
    pub fn from_iges(text: String, tolerance: Option<f64>) -> Result<Vec<JsSolid>> {
        let all = flat::Solid::from_iges(&text, tolerance.unwrap_or(1e-6)).map_err(err)?;
        Ok(all.into_iter().map(JsSolid).collect())
    }

    /// The same somewhere else.
    #[napi]
    pub fn moved(&self, by: Vec<f64>) -> Result<JsSolid> {
        self.0.moved(v3(&by)?).map(JsSolid).map_err(err)
    }

    #[napi]
    pub fn union(&self, other: &JsSolid) -> Result<JsSolid> {
        self.0.union(&other.0).map(JsSolid).map_err(err)
    }

    #[napi]
    pub fn subtract(&self, other: &JsSolid) -> Result<JsSolid> {
        self.0.subtract(&other.0).map(JsSolid).map_err(err)
    }

    #[napi]
    pub fn intersect(&self, other: &JsSolid) -> Result<JsSolid> {
        self.0.intersect(&other.0).map(JsSolid).map_err(err)
    }

    #[napi(getter)]
    pub fn face_count(&self) -> u32 {
        self.0.face_count() as u32
    }

    #[napi]
    pub fn volume(&self) -> Result<f64> {
        self.0.volume().map_err(err)
    }

    #[napi]
    pub fn area(&self) -> Result<f64> {
        self.0.area().map_err(err)
    }

    /// Where its weight is, if it is of one stuff.
    #[napi]
    pub fn center(&self) -> Result<Vec<f64>> {
        self.0.center().map(|c| c.to_vec()).map_err(err)
    }

    /// `[min x, min y, min z, max x, max y, max z]`.
    #[napi]
    pub fn bounds(&self) -> Vec<f64> {
        self.0.bounds().concat()
    }

    /// Triangles no further than `tolerance` from it.
    #[napi]
    pub fn mesh(&self, tolerance: f64) -> Result<MeshArrays> {
        self.0.mesh(tolerance).map(mesh).map_err(err)
    }

    /// As a STEP file.
    #[napi]
    pub fn to_step(&self, name: Option<String>) -> Result<String> {
        self.0
            .to_step(name.as_deref().unwrap_or("part"))
            .map_err(err)
    }

    /// As an ACIS file of text (SAT).
    #[napi]
    pub fn to_sat(&self) -> Result<String> {
        self.0.to_sat().map_err(err)
    }
}

/// A part as the list of what made it, from its JSON.
#[napi(js_name = "Design")]
pub struct JsDesign(pub(crate) flat::Design);

#[napi]
impl JsDesign {
    #[napi(factory)]
    pub fn from_json(text: String) -> Result<Self> {
        flat::Design::from_json(&text).map(Self).map_err(err)
    }

    #[napi]
    pub fn to_json(&self) -> String {
        self.0.to_json()
    }

    /// The names of its features, in order.
    #[napi]
    pub fn features(&self) -> Vec<String> {
        self.0.features()
    }

    /// Builds it, with some numbers set by name: `{ width: 40 }`.
    #[napi]
    pub fn rebuild(
        &mut self,
        numbers: Option<std::collections::HashMap<String, f64>>,
    ) -> Result<JsSolid> {
        let mut numbers: Vec<(String, f64)> = numbers.unwrap_or_default().into_iter().collect();
        numbers.sort_by(|a, b| a.0.cmp(&b.0));
        self.0.rebuild(&numbers).map(JsSolid).map_err(err)
    }
}

// -------------------------------------------------------------------- dwg

/// An AutoCAD drawing.
#[napi(js_name = "Dwg")]
pub struct JsDwg(flat::Dwg);

/// A count of something by its name.
#[napi(object)]
pub struct Counted {
    pub name: String,
    pub count: u32,
}

/// A drawing as a file, and what could not be written in it.
#[napi(object)]
pub struct DwgWritten {
    pub data: Uint8Array,
    pub left: Vec<Counted>,
}

fn counted(all: Vec<(String, usize)>) -> Vec<Counted> {
    let one = |(name, count): (String, usize)| Counted {
        name,
        count: count as u32,
    };
    all.into_iter().map(one).collect()
}

#[napi]
impl JsDwg {
    /// Reads a `.dwg` of AutoCAD 2000 or later.
    #[napi(factory)]
    pub fn read(data: Uint8Array) -> Result<Self> {
        flat::Dwg::read(&data).map(Self).map_err(err)
    }

    /// The year of its format.
    #[napi(getter)]
    pub fn version(&self) -> u32 {
        u32::from(self.0.version())
    }

    #[napi]
    pub fn layers(&self) -> Vec<String> {
        self.0.layers()
    }

    #[napi]
    pub fn blocks(&self) -> Vec<String> {
        self.0.blocks()
    }

    /// How many things are in model space, and how many on its sheets.
    #[napi]
    pub fn counts(&self) -> Vec<u32> {
        self.0.counts().map(|c| c as u32).to_vec()
    }

    /// What was not read, and how many of each.
    #[napi]
    pub fn skipped(&self) -> Vec<Counted> {
        counted(self.0.skipped())
    }

    /// As a file of AutoCAD 2000.
    #[napi]
    pub fn write(&self) -> Result<DwgWritten> {
        let (data, left) = self.0.write().map_err(err)?;
        Ok(DwgWritten {
            data: Uint8Array::new(data),
            left: counted(left),
        })
    }
}
