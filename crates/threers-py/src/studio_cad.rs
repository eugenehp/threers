//! Parts made step by step, assemblies, drawing sheets, sheet metal, moulds,
//! milling paths, painting and designs shared over a network, through
//! `threers::flat`.
//!
//! ```python
//! import threers
//! d = threers.Design(0.001)
//! s = d.sketch("outline", outlines=[[(0, 0), (40, 0), (40, 30), (0, 30)]])
//! d.extrude("block", s, "thick")
//! part = d.rebuild({"thick": 5})
//! print(part.volume(), part.drawing().to_svg()[:40])
//! ```
//!
//! A size is a number or a formula of named numbers, `"2 * thick"`. A plane
//! is nine numbers: a point on it, its x and its y.

use crate::studio::{PyDesign, PySolid};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::collections::BTreeMap;
use threers::flat;

fn err(e: flat::FlatError) -> PyErr {
    PyValueError::new_err(e.to_string())
}

#[derive(FromPyObject)]
pub(crate) enum Size {
    Number(f64),
    Formula(String),
}

impl Size {
    pub(crate) fn amount(&self) -> flat::Amount {
        match self {
            Size::Number(n) => flat::Amount::Number(*n),
            Size::Formula(f) => flat::Amount::Formula(f.clone()),
        }
    }
}

pub(crate) const XY: [f64; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

pub(crate) fn numbers(given: Option<BTreeMap<String, f64>>) -> Vec<(String, f64)> {
    given.unwrap_or_default().into_iter().collect()
}

fn key(bytes: &[u8]) -> PyResult<[u8; 32]> {
    bytes
        .try_into()
        .map_err(|_| PyValueError::new_err("a key is 32 bytes"))
}

type Paths = Vec<Vec<[f64; 3]>>;

/// A drawing sheet as lines and text.
#[pyclass(name = "Drawing", unsendable)]
pub struct PyDrawing(pub(crate) flat::FlatDrawing);

#[pymethods]
impl PyDrawing {
    fn to_svg(&self) -> String {
        self.0.to_svg()
    }

    fn to_dxf(&self) -> String {
        self.0.to_dxf()
    }

    fn to_pdf<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.0.to_pdf())
    }

    /// How many lines and how many texts are on it.
    fn counts(&self) -> (usize, usize) {
        let [lines, texts] = self.0.counts();
        (lines, texts)
    }
}

/// A bent sheet laid flat.
#[pyclass(name = "Unfolded", unsendable)]
pub struct PyUnfolded(pub(crate) flat::Unfolded);

#[pymethods]
impl PyUnfolded {
    /// Its outline first, then its holes, each as points.
    #[getter]
    fn outlines(&self) -> Vec<Vec<[f64; 2]>> {
        self.0.outlines.clone()
    }

    /// Each bend: the two ends of its line, its angle and its inside radius.
    #[getter]
    fn bends(&self) -> Vec<[f64; 6]> {
        self.0.bends.clone()
    }

    #[getter]
    fn size(&self) -> [f64; 2] {
        self.0.size
    }

    #[getter]
    fn thickness(&self) -> f64 {
        self.0.thickness
    }

    #[getter]
    fn area(&self) -> f64 {
        self.0.area
    }

    fn to_dxf(&self) -> String {
        self.0.dxf.clone()
    }
}

/// The two halves of a mould, and the pieces that move apart from them.
#[pyclass(name = "Mould", unsendable)]
pub struct PyMould(pub(crate) flat::FlatMould);

#[pymethods]
impl PyMould {
    #[getter]
    fn cavity(&self) -> PySolid {
        PySolid(self.0.cavity.clone())
    }

    #[getter]
    fn core(&self) -> PySolid {
        PySolid(self.0.core.clone())
    }

    /// Each piece that moves, the way it goes, and whether it is a lifter.
    #[getter]
    fn slides(&self) -> Vec<(PySolid, [f64; 3], bool)> {
        let one = |s: &(flat::Solid, [f64; 3], bool)| (PySolid(s.0.clone()), s.1, s.2);
        self.0.slides.iter().map(one).collect()
    }

    /// Where the halves meet, along the pull.
    #[getter]
    fn height(&self) -> f64 {
        self.0.height
    }
}

/// Parts held together by mates. Parts and mates go by the order they were
/// added in.
#[pyclass(name = "Assembly", unsendable)]
pub struct PyAssembly(flat::FlatAssembly);

#[pymethods]
impl PyAssembly {
    #[new]
    fn new() -> Self {
        Self(flat::FlatAssembly::new())
    }

    #[staticmethod]
    fn from_json(text: &str) -> PyResult<Self> {
        flat::FlatAssembly::from_json(text).map(Self).map_err(err)
    }

    fn to_json(&self) -> String {
        self.0.to_json()
    }

    /// Adds a part: its number.
    fn add(&mut self, name: &str, solid: &PySolid) -> usize {
        self.0.add(name, &solid.0)
    }

    fn names(&self) -> Vec<String> {
        self.0.names()
    }

    /// Holds a part where it is, or lets it go.
    #[pyo3(signature = (part, yes=true))]
    fn fix(&mut self, part: usize, yes: bool) -> PyResult<()> {
        self.0.fix(part, yes).map_err(err)
    }

    /// Puts a part somewhere: its origin, and how it is turned as a
    /// quaternion `x, y, z, w`.
    #[pyo3(signature = (part, origin, rotation=[0.0, 0.0, 0.0, 1.0]))]
    fn place(&mut self, part: usize, origin: [f64; 3], rotation: [f64; 4]) -> PyResult<()> {
        self.0.place(part, origin, rotation).map_err(err)
    }

    /// A mate between a plane of one part and a plane of another, which
    /// come to face each other: `fastened`, `revolute`, `slider`,
    /// `cylindrical`, `planar`, `ball` or `parallel`. Gives its number.
    fn mate(
        &mut self,
        name: &str,
        how: &str,
        a: usize,
        on_a: [f64; 9],
        b: usize,
        on_b: [f64; 9],
    ) -> PyResult<usize> {
        self.0.mate(name, how, a, &on_a, b, &on_b).map_err(err)
    }

    /// The same between a face of one and a face of the other.
    fn mate_faces(
        &mut self,
        name: &str,
        how: &str,
        a: usize,
        face_a: usize,
        b: usize,
        face_b: usize,
    ) -> PyResult<usize> {
        let made = self.0.mate_faces(name, how, a, face_a, b, face_b);
        made.map_err(err)
    }

    /// Holds a mate at some place of one of its travels: `x`, `y`, `z`, or
    /// `turn` in radians.
    fn hold(&mut self, mate: usize, along: &str, at: Size) -> PyResult<()> {
        self.0.hold(mate, along, &at.amount()).map_err(err)
    }

    /// Moves the parts to where the mates have them: how many ways it may
    /// still move, where each part is (origin and quaternion, seven
    /// numbers), and the mates that add nothing.
    #[pyo3(signature = (numbers=None))]
    fn solve(
        &mut self,
        numbers: Option<BTreeMap<String, f64>>,
    ) -> PyResult<(usize, Vec<[f64; 7]>, Vec<usize>)> {
        let s = self.0.solve(&crate::studio_cad::numbers(numbers));
        s.map(|s| (s.freedom, s.poses, s.redundant)).map_err(err)
    }

    /// Where parts are in each other: the two parts, how deep, and the
    /// volume they share.
    #[pyo3(signature = (tolerance=0.001))]
    fn clashes(&self, tolerance: f64) -> Vec<(usize, usize, f64, f64)> {
        self.0.clashes(tolerance)
    }

    /// Each different part and how many of it there are.
    fn parts_list(&self) -> Vec<(String, usize)> {
        self.0.parts_list()
    }

    /// The front, side, top and corner views of it on a sheet.
    #[pyo3(signature = (size=[420.0, 297.0], third_angle=false))]
    fn drawing(&self, size: [f64; 2], third_angle: bool) -> PyDrawing {
        PyDrawing(self.0.drawing(size, third_angle))
    }
}

/// A part to be milled from above. Paths are lists of points `(x, y, z)`.
#[pyclass(name = "Milling", unsendable)]
pub struct PyMilling(flat::FlatMilling);

#[pymethods]
impl PyMilling {
    /// The part as the machine holds it: the cutter comes down the z of
    /// `setup`, a plane, which is the world's unless given.
    #[new]
    #[pyo3(signature = (solid, setup=None))]
    fn new(solid: &PySolid, setup: Option<[f64; 9]>) -> PyResult<Self> {
        let made = flat::FlatMilling::new(&solid.0, setup.as_ref());
        made.map(Self).map_err(err)
    }

    fn bounds(&self) -> [[f64; 3]; 2] {
        self.0.bounds()
    }

    /// Clears what is not the part in levels, `down` each and `over` from
    /// one pass to the next.
    #[pyo3(signature = (diameter, down, over, ball=false))]
    fn rough(&self, diameter: f64, down: f64, over: f64, ball: bool) -> PyResult<Paths> {
        self.0.rough(diameter, ball, down, over).map_err(err)
    }

    /// The same keeping the width of cut even.
    #[pyo3(signature = (diameter, down, over, ball=false))]
    fn adaptive(&self, diameter: f64, down: f64, over: f64, ball: bool) -> PyResult<Paths> {
        self.0.adaptive(diameter, ball, down, over).map_err(err)
    }

    /// Round the walls in levels, `down` each.
    #[pyo3(signature = (diameter, down, ball=false))]
    fn contour(&self, diameter: f64, down: f64, ball: bool) -> PyResult<Paths> {
        self.0.contour(diameter, ball, down).map_err(err)
    }

    /// To and fro over it, `over` apart and turned by `angle` from x.
    #[pyo3(signature = (diameter, over, angle=0.0, ball=true))]
    fn parallel(&self, diameter: f64, over: f64, angle: f64, ball: bool) -> PyResult<Paths> {
        self.0.parallel(diameter, ball, over, angle).map_err(err)
    }

    /// Each hole of this diameter that is open upwards, drilled `past` its
    /// bottom.
    #[pyo3(signature = (diameter, past=0.0))]
    fn drill(&self, diameter: f64, past: f64) -> Paths {
        self.0.drill(diameter, past)
    }

    /// A thread cut in each hole that fits it.
    #[pyo3(signature = (cutter_diameter, major, pitch, depth=None, left=false))]
    fn thread(
        &self,
        cutter_diameter: f64,
        major: f64,
        pitch: f64,
        depth: Option<f64>,
        left: bool,
    ) -> PyResult<Paths> {
        let made = self.0.thread(cutter_diameter, major, pitch, depth, left);
        made.map_err(err)
    }
}

/// Paths as G-code, in millimetres.
#[pyfunction]
#[pyo3(signature = (paths, feed_rate, safe_z=None))]
fn gcode(paths: Paths, feed_rate: f64, safe_z: Option<f64>) -> PyResult<String> {
    flat::gcode(&paths, feed_rate, safe_z).map_err(err)
}

/// Colours painted on the vertices of a mesh.
#[pyclass(name = "Colors", unsendable)]
pub struct PyColors {
    inner: flat::FlatColors,
    positions: Vec<f32>,
    indices: Vec<u32>,
}

#[pymethods]
impl PyColors {
    /// A mesh that is white all over, or has the colours given.
    #[new]
    #[pyo3(signature = (positions, indices, colors=None))]
    fn new(positions: Vec<f32>, indices: Vec<u32>, colors: Option<Vec<f32>>) -> PyResult<Self> {
        let inner = flat::FlatColors::new(&positions, &indices, colors.as_deref());
        Ok(Self {
            inner: inner.map_err(err)?,
            positions,
            indices,
        })
    }

    /// One dab of a brush at a place on the mesh.
    #[pyo3(signature = (at, radius, color, strength=0.5))]
    fn paint(&mut self, at: [f32; 3], radius: f32, color: [f32; 3], strength: f32) -> PyResult<()> {
        self.inner.paint(at, radius, strength, color).map_err(err)
    }

    /// The colours now, `r, g, b` for each vertex.
    fn colors(&self) -> PyResult<Vec<f32>> {
        self.inner
            .colors(&self.positions, &self.indices)
            .map_err(err)
    }
}

/// How much each vertex follows each joint, painted.
#[pyclass(name = "Weights", unsendable)]
pub struct PyWeights {
    inner: flat::FlatWeights,
    positions: Vec<f32>,
    indices: Vec<u32>,
}

#[pymethods]
impl PyWeights {
    /// A mesh with the four joints and four weights of each vertex, as
    /// `Skeleton.weigh` gives them.
    #[new]
    fn new(
        positions: Vec<f32>,
        indices: Vec<u32>,
        joints: Vec<u16>,
        weights: Vec<f32>,
    ) -> PyResult<Self> {
        let inner = flat::FlatWeights::new(&positions, &indices, &joints, &weights);
        Ok(Self {
            inner: inner.map_err(err)?,
            positions,
            indices,
        })
    }

    /// One dab: the vertices near a place follow `joint` more, towards
    /// `value`.
    #[pyo3(signature = (at, radius, joint, value=1.0, strength=0.5))]
    fn paint(
        &mut self,
        at: [f32; 3],
        radius: f32,
        joint: u32,
        value: f32,
        strength: f32,
    ) -> PyResult<()> {
        let done = self.inner.paint(at, radius, strength, joint, value);
        done.map_err(err)
    }

    /// Evens out how much the vertices near a place follow a joint.
    #[pyo3(signature = (at, radius, joint, strength=0.5))]
    fn smooth(&mut self, at: [f32; 3], radius: f32, joint: u32, strength: f32) -> PyResult<()> {
        self.inner.smooth(at, radius, strength, joint).map_err(err)
    }

    /// Keeps a joint's share as it is while others are painted.
    #[pyo3(signature = (joint, on=true))]
    fn lock(&mut self, joint: u32, on: bool) {
        self.inner.lock(joint, on);
    }

    /// How much each vertex follows one joint.
    fn shares(&self, joint: u32) -> Vec<f32> {
        self.inner.shares(joint)
    }

    /// The four strongest joints and their weights for each vertex.
    fn weights(&self) -> PyResult<(Vec<u16>, Vec<f32>)> {
        let all = self.inner.weights(&self.positions, &self.indices);
        all.map_err(err)
    }
}

/// Where designs are shared over a network.
#[pyclass(name = "Host", unsendable)]
pub struct PyHost(flat::FlatHost);

#[pymethods]
impl PyHost {
    /// Listens at an address, `"0.0.0.0:7000"` say; port 0 picks a free
    /// one. With `secret`, a key from `new_key`, its lines are encrypted,
    /// and `only` are the public keys of those who may come in.
    #[new]
    #[pyo3(signature = (address, word, secret=None, only=vec![]))]
    fn new(
        address: &str,
        word: &str,
        secret: Option<Vec<u8>>,
        only: Vec<Vec<u8>>,
    ) -> PyResult<Self> {
        let host = match secret {
            Some(secret) => {
                let only: PyResult<Vec<[u8; 32]>> = only.iter().map(|k| key(k)).collect();
                flat::FlatHost::open_sealed(address, word, key(&secret)?, &only?)
            }
            None if !only.is_empty() => {
                return Err(PyValueError::new_err("keys are for a host with a secret"));
            }
            None => flat::FlatHost::open(address, word),
        };
        host.map(Self).map_err(err)
    }

    #[getter]
    fn address(&self) -> String {
        self.0.address()
    }

    /// Lets others join in on a design, by a name.
    #[pyo3(signature = (name, design, numbers=None))]
    fn share(
        &self,
        name: &str,
        design: &PyDesign,
        numbers: Option<BTreeMap<String, f64>>,
    ) -> PyResult<()> {
        let numbers = crate::studio_cad::numbers(numbers);
        self.0.share(name, &design.0, &numbers).map_err(err)
    }

    /// A design with every change so far, for `resume`.
    fn save(&self, name: &str) -> Option<String> {
        self.0.save(name)
    }

    fn resume(&self, name: &str, saved: &str) -> PyResult<()> {
        self.0.resume(name, saved).map_err(err)
    }

    /// How many are there now.
    fn guests(&self, name: &str) -> usize {
        self.0.guests(name)
    }

    /// Who is there on encrypted lines: each one's number and public key.
    fn who<'py>(&self, py: Python<'py>, name: &str) -> Vec<(u32, Bound<'py, PyBytes>)> {
        let all = self.0.who(name);
        all.iter().map(|w| (w.0, PyBytes::new(py, &w.1))).collect()
    }
}

/// A design that is shared at a host.
#[pyclass(name = "Meeting", unsendable)]
pub struct PyMeeting(flat::FlatMeeting);

#[pymethods]
impl PyMeeting {
    /// Joins in on what a host shares by a name. With `secret`, on an
    /// encrypted line as the one with that key; with `host` too, only the
    /// host with that public key is spoken to.
    #[new]
    #[pyo3(signature = (address, word, name, secret=None, host=None))]
    fn new(
        address: &str,
        word: &str,
        name: &str,
        secret: Option<Vec<u8>>,
        host: Option<Vec<u8>>,
    ) -> PyResult<Self> {
        let joined = match secret {
            Some(secret) => {
                let host = host.map(|h| key(&h)).transpose()?;
                flat::FlatMeeting::join_sealed(address, word, name, key(&secret)?, host)
            }
            None if host.is_some() => {
                return Err(PyValueError::new_err(
                    "a host's key is for a line with a secret",
                ));
            }
            None => flat::FlatMeeting::join(address, word, name),
        };
        joined.map(Self).map_err(err)
    }

    /// One's own number here.
    #[getter]
    fn site(&self) -> u32 {
        self.0.site()
    }

    /// The design as it is here now, to change and give to `set_design`.
    fn design(&self) -> PyDesign {
        PyDesign(self.0.design())
    }

    /// Puts a changed design in its place: what differs is sent by `sync`.
    fn set_design(&mut self, design: &PyDesign) {
        self.0.set_design(&design.0);
    }

    /// Sets one of the numbers that are shared with the design.
    fn set_number(&mut self, name: &str, value: f64) -> PyResult<()> {
        self.0.set_number(name, value).map_err(err)
    }

    /// Builds the design with the numbers that are shared.
    fn rebuild(&mut self) -> PyResult<PySolid> {
        self.0.rebuild().map(PySolid).map_err(err)
    }

    /// Sends what was changed here and takes in what the others did,
    /// without waiting: how many changes came.
    fn sync(&mut self) -> PyResult<usize> {
        self.0.sync().map_err(err)
    }

    /// The same, waiting so many seconds at most for something to come.
    fn wait(&mut self, seconds: f64) -> PyResult<usize> {
        self.0.wait(seconds).map_err(err)
    }

    /// Connects again after the line was lost.
    fn rejoin(&mut self) -> PyResult<()> {
        self.0.rejoin().map_err(err)
    }
}

/// A new key for encrypted lines: its secret half, to keep, and its public
/// half, to give to others.
#[pyfunction]
fn new_key<'py>(py: Python<'py>) -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>)> {
    let (secret, public) = flat::new_key().map_err(err)?;
    Ok((PyBytes::new(py, &secret), PyBytes::new(py, &public)))
}

/// The public half of a key from its secret half.
#[pyfunction]
fn public_key<'py>(py: Python<'py>, secret: Vec<u8>) -> PyResult<Bound<'py, PyBytes>> {
    let public = flat::public_key(key(&secret)?).map_err(err)?;
    Ok(PyBytes::new(py, &public))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyDrawing>()?;
    m.add_class::<PyUnfolded>()?;
    m.add_class::<PyMould>()?;
    m.add_class::<PyAssembly>()?;
    m.add_class::<PyMilling>()?;
    m.add_class::<PyColors>()?;
    m.add_class::<PyWeights>()?;
    m.add_class::<PyHost>()?;
    m.add_class::<PyMeeting>()?;
    m.add_function(wrap_pyfunction!(gcode, m)?)?;
    m.add_function(wrap_pyfunction!(new_key, m)?)?;
    m.add_function(wrap_pyfunction!(public_key, m)?)?;
    Ok(())
}
