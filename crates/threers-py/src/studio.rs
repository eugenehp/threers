//! Solids and their files, skeletons, bent pictures, sculpting and fire,
//! through `threers::flat`.
//!
//! ```python
//! import threers
//! plate = threers.Solid.cuboid((40, 30, 5))
//! hole = threers.Solid.cylinder((0, 0, -5), (0, 0, 1), 6, 10)
//! part = plate.subtract(hole)
//! print(part.volume(), len(part.to_step("plate")))
//! ```
//!
//! Meshes are flat lists: `x, y, z` for each vertex and three indices for
//! each triangle. Pictures are RGBA `bytes`.

use crate::studio_cad::{PyDrawing, PyMould, PyUnfolded, Size, XY};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use threers::flat;

fn err(e: flat::FlatError) -> PyErr {
    PyValueError::new_err(e.to_string())
}

type Mesh = (Vec<f32>, Vec<f32>, Vec<u32>);

fn mesh(m: flat::FlatMesh) -> Mesh {
    (m.positions, m.normals, m.indices)
}

/// A skeleton, each joint after its parent.
#[pyclass(name = "Skeleton", unsendable)]
pub struct PySkeleton(flat::Skeleton);

#[pymethods]
impl PySkeleton {
    /// From names, the number of each joint's parent or -1, and `x, y, z`
    /// for each joint.
    #[new]
    #[pyo3(signature = (names, parents, positions, ends=None))]
    fn new(
        names: Vec<String>,
        parents: Vec<i32>,
        positions: Vec<f64>,
        ends: Option<Vec<f64>>,
    ) -> Self {
        let ends = ends.unwrap_or_else(|| vec![f64::NAN; positions.len()]);
        Self(flat::Skeleton {
            names,
            parents,
            positions,
            ends,
        })
    }

    /// A skeleton for the mesh of a figure with a head, two arms and two
    /// legs. With `fingers`, five of three joints on each hand; with `fists`
    /// too, a hand whose fingers are not found gets none, where the figure
    /// would be refused.
    #[staticmethod]
    #[pyo3(signature = (positions, indices, up=[0.0, 1.0, 0.0], front=None, cells=96, fingers=false, fists=false))]
    fn fit(
        positions: Vec<f32>,
        indices: Vec<u32>,
        up: [f64; 3],
        front: Option<[f64; 3]>,
        cells: usize,
        fingers: bool,
        fists: bool,
    ) -> PyResult<Self> {
        let options = flat::RigOptions {
            up,
            front,
            cells,
            fingers,
            fists,
        };
        flat::Skeleton::fit(&positions, &indices, &options)
            .map(Self)
            .map_err(err)
    }

    #[getter]
    fn names(&self) -> Vec<String> {
        self.0.names.clone()
    }

    #[getter]
    fn parents(&self) -> Vec<i32> {
        self.0.parents.clone()
    }

    /// `x, y, z` for each joint.
    #[getter]
    fn positions(&self) -> Vec<f64> {
        self.0.positions.clone()
    }

    /// Where the bone of a joint without children ends; NaN where nowhere.
    #[getter]
    fn ends(&self) -> Vec<f64> {
        self.0.ends.clone()
    }

    /// Four joints and four weights for each vertex of a mesh.
    fn weigh(&self, positions: Vec<f32>, indices: Vec<u32>) -> PyResult<(Vec<u16>, Vec<f32>)> {
        self.0.weigh(&positions, &indices).map_err(err)
    }
}

/// An RGBA picture bent by pins.
#[pyclass(name = "Puppet", unsendable)]
pub struct PyPuppet(flat::FlatPuppet);

#[pymethods]
impl PyPuppet {
    /// Of a picture, in triangles about `spacing` pixels wide.
    #[new]
    fn new(width: u32, height: u32, image: &[u8], spacing: f64) -> PyResult<Self> {
        flat::FlatPuppet::new(width, height, image, spacing)
            .map(Self)
            .map_err(err)
    }

    /// Sticks a pin in at a pixel, and gives its number.
    fn pin(&mut self, x: f64, y: f64) -> usize {
        self.0.pin(x, y)
    }

    /// Moves a pin, and with an `angle` turns what is round it by radians.
    #[pyo3(signature = (pin, x, y, angle=None))]
    fn move_pin(&mut self, pin: usize, x: f64, y: f64, angle: Option<f64>) -> PyResult<()> {
        self.0.move_pin(pin, x, y, angle).map_err(err)
    }

    /// The picture as its pins have it now.
    fn draw<'py>(&mut self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.0.draw())
    }

    /// Where the points of its triangles are, `x, y` each, and the triangles.
    fn mesh(&mut self) -> (Vec<f64>, Vec<u32>) {
        self.0.mesh()
    }
}

/// Fire and smoke in a box of cells.
#[pyclass(name = "Fire", unsendable)]
pub struct PyFire(flat::FlatFire);

#[pymethods]
impl PyFire {
    /// In a box from `lo` to `hi`, in cells of a size. An `explosion` burns
    /// much faster.
    #[new]
    #[pyo3(signature = (lo, hi, cell, explosion=false))]
    fn new(lo: [f32; 3], hi: [f32; 3], cell: f32, explosion: bool) -> PyResult<Self> {
        flat::FlatFire::new(lo, hi, cell, explosion)
            .map(Self)
            .map_err(err)
    }

    /// How many cells it has along x, y and z.
    #[getter]
    fn cells(&self) -> [usize; 3] {
        self.0.cells()
    }

    /// Puts burning fuel in a ball for `time` seconds.
    fn feed_fuel(&mut self, center: [f32; 3], radius: f32, fuel: f32, time: f32) {
        self.0.feed_fuel(center, radius, fuel, time);
    }

    /// Puts smoke of a temperature in a ball for `time` seconds.
    fn feed_smoke(
        &mut self,
        center: [f32; 3],
        radius: f32,
        soot: f32,
        temperature: f32,
        time: f32,
    ) {
        self.0.feed_smoke(center, radius, soot, temperature, time);
    }

    /// Makes a ball solid: the gas goes round it.
    fn block(&mut self, center: [f32; 3], radius: f32) {
        self.0.block(center, radius);
    }

    fn step(&mut self, time: f32) {
        self.0.step(time);
    }

    #[getter]
    fn hottest(&self) -> f32 {
        self.0.hottest()
    }

    #[getter]
    fn fuel_left(&self) -> f32 {
        self.0.fuel_left()
    }

    /// The temperature of each cell, x fastest.
    fn temperature(&self) -> Vec<f32> {
        self.0.temperature()
    }

    /// The soot in each cell, x fastest.
    fn soot(&self) -> Vec<f32> {
        self.0.soot()
    }
}

/// A mesh shaped with a brush.
#[pyclass(name = "Sculpt", unsendable)]
pub struct PySculpt(flat::FlatSculpt);

#[pymethods]
impl PySculpt {
    #[new]
    fn new(positions: Vec<f32>, indices: Vec<u32>) -> PyResult<Self> {
        flat::FlatSculpt::new(&positions, &indices)
            .map(Self)
            .map_err(err)
    }

    /// The tools there are.
    #[staticmethod]
    fn tools() -> Vec<&'static str> {
        flat::FlatSculpt::TOOLS.to_vec()
    }

    /// One stroke of a tool through places on the mesh, `x, y, z` each.
    #[pyo3(signature = (tool, radius, strength, places, invert=false))]
    fn stroke(
        &mut self,
        tool: &str,
        radius: f32,
        strength: f32,
        places: Vec<f32>,
        invert: bool,
    ) -> PyResult<()> {
        self.0
            .stroke(tool, radius, strength, invert, &places)
            .map_err(err)
    }

    fn undo(&mut self) -> bool {
        self.0.undo()
    }

    fn redo(&mut self) -> bool {
        self.0.redo()
    }

    /// `(positions, normals, indices)`.
    fn mesh(&self) -> Mesh {
        mesh(self.0.mesh())
    }
}

/// A curved surface laid flat.
#[pyclass(name = "FlatPattern", unsendable)]
pub struct PyFlatPattern(flat::FlatPattern);

#[pymethods]
impl PyFlatPattern {
    /// `x, y` for each point.
    #[getter]
    fn points(&self) -> Vec<f64> {
        self.0.points.clone()
    }

    #[getter]
    fn triangles(&self) -> Vec<u32> {
        self.0.triangles.clone()
    }

    /// The vertex of the surface that each point is.
    #[getter]
    fn source(&self) -> Vec<u32> {
        self.0.from.clone()
    }

    /// The least and the most that it is longer than the surface anywhere.
    #[getter]
    fn stretch(&self) -> (f64, f64) {
        (self.0.stretch[0], self.0.stretch[1])
    }

    /// To cut it out, as SVG.
    #[getter]
    fn svg(&self) -> String {
        self.0.svg.clone()
    }
}

/// Lays a surface of triangles flat, to cut from a sheet.
#[pyfunction]
fn flatten_mesh(positions: Vec<f32>, indices: Vec<u32>) -> PyResult<PyFlatPattern> {
    flat::flatten(&positions, &indices)
        .map(PyFlatPattern)
        .map_err(err)
}

/// A mesh of about `quads` four-sided faces in place of one of triangles:
/// its positions, how many corners each face has, and the corners.
#[pyfunction]
fn quad_remesh(
    positions: Vec<f32>,
    indices: Vec<u32>,
    quads: usize,
) -> PyResult<(Vec<f32>, Vec<u32>, Vec<u32>)> {
    flat::quad_remesh(&positions, &indices, quads).map_err(err)
}

/// A solid with exact faces.
#[pyclass(name = "Solid", unsendable)]
pub struct PySolid(pub(crate) flat::Solid);

fn solids(all: Vec<flat::Solid>) -> Vec<PySolid> {
    all.into_iter().map(PySolid).collect()
}

#[pymethods]
impl PySolid {
    /// A box of a size, its middle at the origin.
    #[staticmethod]
    fn cuboid(size: [f64; 3]) -> Self {
        Self(flat::Solid::cuboid(size))
    }

    #[staticmethod]
    fn cylinder(base: [f64; 3], axis: [f64; 3], radius: f64, height: f64) -> Self {
        Self(flat::Solid::cylinder(base, axis, radius, height))
    }

    #[staticmethod]
    fn cone(base: [f64; 3], axis: [f64; 3], radius: f64, height: f64) -> Self {
        Self(flat::Solid::cone(base, axis, radius, height))
    }

    #[staticmethod]
    fn sphere(center: [f64; 3], radius: f64) -> Self {
        Self(flat::Solid::sphere(center, radius))
    }

    #[staticmethod]
    fn torus(center: [f64; 3], axis: [f64; 3], major: f64, minor: f64) -> Self {
        Self(flat::Solid::torus(center, axis, major, minor))
    }

    /// The solid of a STEP file.
    #[staticmethod]
    #[pyo3(signature = (text, tolerance=1e-6))]
    fn from_step(text: &str, tolerance: f64) -> PyResult<Self> {
        flat::Solid::from_step(text, tolerance)
            .map(Self)
            .map_err(err)
    }

    /// The solids of an ACIS file, text or binary (SAT, SAB).
    #[staticmethod]
    #[pyo3(signature = (data, tolerance=1e-6))]
    fn from_sat(data: &[u8], tolerance: f64) -> PyResult<Vec<PySolid>> {
        flat::Solid::from_sat(data, tolerance)
            .map(solids)
            .map_err(err)
    }

    /// The bodies of an IGES file.
    #[staticmethod]
    #[pyo3(signature = (text, tolerance=1e-6))]
    fn from_iges(text: &str, tolerance: f64) -> PyResult<Vec<PySolid>> {
        flat::Solid::from_iges(text, tolerance)
            .map(solids)
            .map_err(err)
    }

    /// The same somewhere else.
    fn moved(&self, by: [f64; 3]) -> PyResult<PySolid> {
        self.0.moved(by).map(PySolid).map_err(err)
    }

    fn union(&self, other: &PySolid) -> PyResult<PySolid> {
        self.0.union(&other.0).map(PySolid).map_err(err)
    }

    fn subtract(&self, other: &PySolid) -> PyResult<PySolid> {
        self.0.subtract(&other.0).map(PySolid).map_err(err)
    }

    fn intersect(&self, other: &PySolid) -> PyResult<PySolid> {
        self.0.intersect(&other.0).map(PySolid).map_err(err)
    }

    #[getter]
    fn face_count(&self) -> usize {
        self.0.face_count()
    }

    fn volume(&self) -> PyResult<f64> {
        self.0.volume().map_err(err)
    }

    fn area(&self) -> PyResult<f64> {
        self.0.area().map_err(err)
    }

    /// Where its weight is, if it is of one stuff.
    fn center(&self) -> PyResult<[f64; 3]> {
        self.0.center().map_err(err)
    }

    /// `((min x, min y, min z), (max x, max y, max z))`.
    fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let [lo, hi] = self.0.bounds();
        (lo, hi)
    }

    /// Triangles no further than `tolerance` from it, as `(positions,
    /// normals, indices)`.
    fn mesh(&self, tolerance: f64) -> PyResult<Mesh> {
        self.0.mesh(tolerance).map(mesh).map_err(err)
    }

    /// As a STEP file.
    #[pyo3(signature = (name="part"))]
    fn to_step(&self, name: &str) -> PyResult<String> {
        self.0.to_step(name).map_err(err)
    }

    /// As an ACIS file of text (SAT).
    fn to_sat(&self) -> PyResult<String> {
        self.0.to_sat().map_err(err)
    }

    /// The front, side, top and corner views of it on a sheet.
    #[pyo3(signature = (size=[420.0, 297.0], third_angle=false))]
    fn drawing(&self, size: [f64; 2], third_angle: bool) -> PyDrawing {
        PyDrawing(self.0.drawing(size, third_angle))
    }

    /// A solid of bent sheet laid flat, from one of its flat faces. `k` is
    /// where in the thickness the metal keeps its length, 0 to 1.
    #[pyo3(signature = (face, k=0.44))]
    fn unfold(&self, face: usize, k: f64) -> PyResult<PyUnfolded> {
        self.0.unfold(face, k).map(PyUnfolded).map_err(err)
    }

    /// The halves of a mould for it, pulled apart along `pull`, with
    /// `margin` of steel round it. `slides` are the ways pieces may go out
    /// sideways, and `lifters` the ways pieces of the core may go up
    /// leaning.
    #[pyo3(signature = (pull, margin, slides=vec![], lifters=vec![]))]
    fn mould(
        &self,
        pull: [f64; 3],
        margin: f64,
        slides: Vec<[f64; 3]>,
        lifters: Vec<[f64; 3]>,
    ) -> PyResult<PyMould> {
        let made = self.0.mould(pull, margin, &slides, &lifters);
        made.map(PyMould).map_err(err)
    }
}

/// A part as the list of what made it, from its JSON.
#[pyclass(name = "Design", unsendable)]
pub struct PyDesign(pub(crate) flat::Design);

#[pymethods]
impl PyDesign {
    #[staticmethod]
    fn from_json(text: &str) -> PyResult<Self> {
        flat::Design::from_json(text).map(Self).map_err(err)
    }

    fn to_json(&self) -> String {
        self.0.to_json()
    }

    /// The names of its features, in order.
    fn features(&self) -> Vec<String> {
        self.0.features()
    }

    /// Builds it, with some numbers set by name: `{"width": 40}`.
    #[pyo3(signature = (numbers=None))]
    fn rebuild(
        &mut self,
        numbers: Option<std::collections::BTreeMap<String, f64>>,
    ) -> PyResult<PySolid> {
        let numbers: Vec<(String, f64)> = numbers.unwrap_or_default().into_iter().collect();
        self.0.rebuild(&numbers).map(PySolid).map_err(err)
    }

    /// An empty one. `tolerance` is how near two points are one.
    #[new]
    #[pyo3(signature = (tolerance=0.001))]
    fn new(tolerance: f64) -> PyResult<Self> {
        flat::Design::new(tolerance).map(Self).map_err(err)
    }

    /// A sketch on a plane: closed outlines through points, circles as
    /// `(x, y, radius)`, and points, which holes are made at. Gives its
    /// place among the features.
    #[pyo3(signature = (name, outlines=vec![], circles=vec![], points=vec![], plane=XY))]
    fn sketch(
        &mut self,
        name: &str,
        outlines: Vec<Vec<[f64; 2]>>,
        circles: Vec<[f64; 3]>,
        points: Vec<[f64; 2]>,
        plane: [f64; 9],
    ) -> PyResult<usize> {
        let made = self.0.sketch(name, &plane, &outlines, &circles, &points);
        made.map_err(err)
    }

    /// Material from a sketch, so far out of its plane.
    fn extrude(&mut self, name: &str, sketch: usize, height: Size) -> PyResult<usize> {
        self.0.extrude(name, sketch, &height.amount()).map_err(err)
    }

    /// Material taken away under a sketch, between two heights over it.
    fn cut(&mut self, name: &str, sketch: usize, start: Size, end: Size) -> PyResult<usize> {
        let made = self.0.cut(name, sketch, &start.amount(), &end.amount());
        made.map_err(err)
    }

    /// A hole at each point of a sketch, going down from its plane: through
    /// everything, or so deep.
    #[pyo3(signature = (name, sketch, diameter, depth=None))]
    fn hole(
        &mut self,
        name: &str,
        sketch: usize,
        diameter: Size,
        depth: Option<Size>,
    ) -> PyResult<usize> {
        let depth = depth.map(|d| d.amount());
        let made = self
            .0
            .hole(name, sketch, &diameter.amount(), depth.as_ref());
        made.map_err(err)
    }

    /// The two ends of each edge of the part as it was last built.
    fn edges(&self) -> PyResult<Vec<[f64; 6]>> {
        self.0.edges().map_err(err)
    }

    /// Edges rounded, by their numbers in `edges()`.
    fn fillet(&mut self, name: &str, edges: Vec<usize>, radius: Size) -> PyResult<usize> {
        self.0.fillet(name, &edges, &radius.amount()).map_err(err)
    }

    /// Sheet metal: a wall bent up from each of some edges of a plate. With
    /// `closed`, walls that meet at a corner are brought that near.
    #[pyo3(signature = (name, edges, length, radius, closed=None))]
    fn flange(
        &mut self,
        name: &str,
        edges: Vec<usize>,
        length: Size,
        radius: Size,
        closed: Option<Size>,
    ) -> PyResult<usize> {
        let closed = closed.map(|c| c.amount());
        let (length, radius) = (length.amount(), radius.amount());
        let made = self
            .0
            .flange(name, &edges, &length, &radius, closed.as_ref());
        made.map_err(err)
    }

    /// Features again in a row: `count` of them, `spacing` apart.
    fn pattern(
        &mut self,
        name: &str,
        features: Vec<usize>,
        along: [f64; 3],
        spacing: Size,
        count: Size,
    ) -> PyResult<usize> {
        let (spacing, count) = (spacing.amount(), count.amount());
        let made = self.0.pattern(name, &features, along, &spacing, &count);
        made.map_err(err)
    }

    /// Features again all the way round a line.
    fn pattern_round(
        &mut self,
        name: &str,
        features: Vec<usize>,
        about: [f64; 3],
        axis: [f64; 3],
        count: Size,
    ) -> PyResult<usize> {
        let made = self
            .0
            .pattern_round(name, &features, about, axis, &count.amount());
        made.map_err(err)
    }

    /// Features again on the other side of a plane.
    fn mirror(&mut self, name: &str, features: Vec<usize>, plane: [f64; 9]) -> PyResult<usize> {
        self.0.mirror(name, &features, &plane).map_err(err)
    }

    /// Leaves a feature out of the part, or puts it back.
    #[pyo3(signature = (feature, yes=true))]
    fn suppress(&mut self, feature: usize, yes: bool) -> PyResult<()> {
        self.0.suppress(feature, yes).map_err(err)
    }

    /// Takes a feature out of the list.
    fn remove(&mut self, feature: usize) -> PyResult<()> {
        self.0.remove(feature).map_err(err)
    }
}

/// An AutoCAD drawing.
#[pyclass(name = "Dwg", unsendable)]
pub struct PyDwg(flat::Dwg);

#[pymethods]
impl PyDwg {
    /// Reads a `.dwg` of AutoCAD 2000 or later.
    #[staticmethod]
    fn read(data: &[u8]) -> PyResult<Self> {
        flat::Dwg::read(data).map(Self).map_err(err)
    }

    /// The year of its format.
    #[getter]
    fn version(&self) -> u16 {
        self.0.version()
    }

    fn layers(&self) -> Vec<String> {
        self.0.layers()
    }

    fn blocks(&self) -> Vec<String> {
        self.0.blocks()
    }

    /// How many things are in model space, and how many on its sheets.
    fn counts(&self) -> (usize, usize) {
        let [model, paper] = self.0.counts();
        (model, paper)
    }

    /// What was not read, and how many of each.
    fn skipped(&self) -> Vec<(String, usize)> {
        self.0.skipped()
    }

    /// As a file of AutoCAD 2000, and what could not be written in it.
    fn write<'py>(&self, py: Python<'py>) -> PyResult<(Bound<'py, PyBytes>, Vec<(String, usize)>)> {
        let (data, left) = self.0.write().map_err(err)?;
        Ok((PyBytes::new(py, &data), left))
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PySkeleton>()?;
    m.add_class::<PyPuppet>()?;
    m.add_class::<PyFire>()?;
    m.add_class::<PySculpt>()?;
    m.add_class::<PyFlatPattern>()?;
    m.add_class::<PySolid>()?;
    m.add_class::<PyDesign>()?;
    m.add_class::<PyDwg>()?;
    m.add_function(wrap_pyfunction!(flatten_mesh, m)?)?;
    m.add_function(wrap_pyfunction!(quad_remesh, m)?)?;
    crate::studio_cad::register(m)?;
    Ok(())
}
