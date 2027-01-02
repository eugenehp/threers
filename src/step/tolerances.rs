//! Tolerances and datums on the faces of a STEP solid, as AP242 has them.
//!
//! This is what a program can read and act on: which faces, how wide a zone,
//! from which datums.
//!
//! Beside it goes how each is drawn in space, in lines and filled outlines:
//! [`StepTolerances::drawn`]. [`StepTolerances::draw`] makes these for a
//! solid; a file's own are read as they are: polylines, triangles, circles
//! and straight pieces. Letters of a font and other curves are not, and are
//! counted in `skipped`.

use std::collections::{BTreeSet, HashMap};

use super::export::{ExportReport, Writer};
use super::import::{ImportError, ImportReport, Reader};
use super::part21::{parse, Entity, Value};
use crate::brep::Body;
use crate::cad::{CadError, Characteristic, Condition, DimensionStyle, Frame, Strokes, Tolerance};
use crate::nurbs::{v3, V3};

/// What tolerances are measured from.
#[derive(Debug, Clone, PartialEq)]
pub struct StepDatum {
    /// Its letter.
    pub name: String,
    /// By their numbers in [`Body::faces`].
    pub faces: Vec<usize>,
}

/// How far faces may be from true.
#[derive(Debug, Clone, PartialEq)]
pub struct StepTolerance {
    /// None where a file puts it on something that is no face.
    pub faces: Vec<usize>,
    pub tolerance: Tolerance,
}

/// A size that is measured across a face, and how far it may be off.
#[derive(Debug, Clone, PartialEq)]
pub struct StepSize {
    pub faces: Vec<usize>,
    /// What is measured: `diameter`, `radius`, `width`.
    pub of: String,
    pub size: f64,
    /// The least and the most it may be off by: `[-0.1, 0.2]`. `None` where
    /// it does not say.
    pub off: Option<[f64; 2]>,
}

/// The tolerances of a solid.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StepTolerances {
    pub datums: Vec<StepDatum>,
    pub frames: Vec<StepTolerance>,
    pub sizes: Vec<StepSize>,
    /// What a file has besides these, by the name of its entity.
    pub skipped: Vec<(String, usize)>,
    /// How they are drawn in space.
    pub drawn: Vec<StepDrawn>,
}

/// What a drawn note is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepNoted {
    /// By its number in [`StepTolerances::datums`].
    Datum(usize),
    /// In [`StepTolerances::frames`].
    Frame(usize),
    /// In [`StepTolerances::sizes`].
    Size(usize),
    /// Something else of the part.
    Other,
}

/// A note as it is drawn in space.
#[derive(Debug, Clone, PartialEq)]
pub struct StepDrawn {
    pub of: StepNoted,
    /// What it says, for a list of them.
    pub name: String,
    /// The plane it is drawn on, if the file says.
    pub plane: Option<Frame>,
    pub strokes: Strokes,
}

impl StepTolerances {
    /// Draws every datum, frame and size, in place of what was drawn: each
    /// stands on the first of its faces, in letters `height` high, with
    /// figures as `style` writes them.
    ///
    /// ```
    /// use threers::brep::Body;
    /// use threers::cad::{Characteristic, DimensionStyle, Tolerance};
    /// use threers::step::{
    ///     export_toleranced, import_toleranced, StepDatum, StepNoted, StepTolerance,
    ///     StepTolerances,
    /// };
    ///
    /// let body = Body::cuboid([40.0, 30.0, 20.0]);
    /// let mut all = StepTolerances {
    ///     datums: vec![StepDatum { name: "A".into(), faces: vec![0] }],
    ///     frames: vec![StepTolerance {
    ///         faces: vec![2],
    ///         tolerance: Tolerance::new(Characteristic::Perpendicularity, 0.05).datum("A"),
    ///     }],
    ///     ..Default::default()
    /// };
    /// all.draw(&body, 2.0, &DimensionStyle::default())?;
    /// let (text, _) = export_toleranced(&body, "block", 1e-6, &all)?;
    /// let (_, _, read) = import_toleranced(&text, 1e-6).unwrap();
    /// assert_eq!(read.drawn[1].of, StepNoted::Frame(0));
    /// assert_eq!(read.drawn[1].strokes, all.drawn[1].strokes);
    /// # Ok::<(), threers::cad::CadError>(())
    /// ```
    ///
    /// Fails for a face that is not there or that nothing can stand on.
    pub fn draw(
        &mut self,
        body: &Body,
        height: f64,
        style: &DimensionStyle,
    ) -> Result<(), CadError> {
        let spots = crate::cad::note_spots(body);
        let mut on: HashMap<usize, usize> = HashMap::new();
        let mut place = |faces: &[usize]| -> Result<(Frame, V3), CadError> {
            let face = *faces
                .first()
                .ok_or_else(|| CadError("a tolerance or a datum is on no face".into()))?;
            let (at, way) = spots
                .get(face)
                .copied()
                .flatten()
                .ok_or_else(|| CadError(format!("nothing can stand on the face {face}")))?;
            // Each above those that stand there already.
            let n = on.entry(face).or_insert(0);
            let up = (4.0 + 2.8 * *n as f64) * height;
            *n += 1;
            // Along the axis the face is the least turned to.
            let least = (0..3)
                .min_by(|a, b| way[*a].abs().total_cmp(&way[*b].abs()))
                .unwrap_or(0);
            let mut axis = [0.0; 3];
            axis[least] = 1.0;
            let x = v3::sub(axis, v3::scale(way, v3::dot(axis, way)));
            let x = v3::normalize(x).unwrap_or(axis);
            let origin = v3::add(at, v3::scale(way, up));
            Ok((Frame { origin, x, y: way }, at))
        };
        let mut drawn = Vec::new();
        for (i, d) in self.datums.iter().enumerate() {
            let (plane, at) = place(&d.faces)?;
            drawn.push(StepDrawn {
                of: StepNoted::Datum(i),
                name: d.name.clone(),
                plane: Some(plane),
                strokes: Strokes::datum(&d.name, &plane, Some(at), height)?,
            });
        }
        for (i, f) in self.frames.iter().enumerate() {
            let (plane, at) = place(&f.faces)?;
            drawn.push(StepDrawn {
                of: StepNoted::Frame(i),
                name: format!("{:?}", f.tolerance.of),
                plane: Some(plane),
                strokes: Strokes::frame(&f.tolerance, &plane, Some(at), height, style)?,
            });
        }
        for (i, s) in self.sizes.iter().enumerate() {
            let (plane, at) = place(&s.faces)?;
            let says = s.says(style);
            drawn.push(StepDrawn {
                of: StepNoted::Size(i),
                strokes: Strokes::text(&says, &plane, Some(at), height)?,
                name: says,
                plane: Some(plane),
            });
        }
        self.drawn = drawn;
        Ok(())
    }
}

impl StepSize {
    /// As it is written on a drawing: `⌀6 +0.1/-0.05`.
    pub fn says(&self, style: &DimensionStyle) -> String {
        let before = match self.of.as_str() {
            "diameter" => "⌀",
            "radius" => "R",
            _ => "",
        };
        let size = style.length(self.size);
        let signed = |v: f64| {
            let s = style.length(v.abs());
            format!("{}{s}", if v < 0.0 { "-" } else { "+" })
        };
        match self.off {
            None => format!("{before}{size}"),
            Some([lo, hi]) if lo == -hi => format!("{before}{size} ±{}", style.length(hi)),
            Some([lo, hi]) => format!("{before}{size} {}/{}", signed(hi), signed(lo)),
        }
    }
}

fn kinds() -> [(&'static str, Characteristic); 15] {
    use Characteristic::*;
    [
        ("STRAIGHTNESS_TOLERANCE", Straightness),
        ("FLATNESS_TOLERANCE", Flatness),
        ("ROUNDNESS_TOLERANCE", Circularity),
        ("CYLINDRICITY_TOLERANCE", Cylindricity),
        ("LINE_PROFILE_TOLERANCE", LineProfile),
        ("SURFACE_PROFILE_TOLERANCE", SurfaceProfile),
        ("ANGULARITY_TOLERANCE", Angularity),
        ("PERPENDICULARITY_TOLERANCE", Perpendicularity),
        ("PARALLELISM_TOLERANCE", Parallelism),
        ("POSITION_TOLERANCE", Position),
        ("CONCENTRICITY_TOLERANCE", Concentricity),
        ("COAXIALITY_TOLERANCE", Concentricity),
        ("SYMMETRY_TOLERANCE", Symmetry),
        ("CIRCULAR_RUNOUT_TOLERANCE", CircularRunout),
        ("TOTAL_RUNOUT_TOLERANCE", TotalRunout),
    ]
}

const ROUND: &str = "cylindrical or circular";

fn modifier(c: Condition) -> Option<Value> {
    let name = match c {
        Condition::Any => return None,
        Condition::Most => "MAXIMUM_MATERIAL_REQUIREMENT",
        Condition::Least => "LEAST_MATERIAL_REQUIREMENT",
    };
    Some(Value::Enum(name.into()))
}

/// The condition among some modifiers, and whether there are others.
fn condition(v: &[Value]) -> (Condition, bool) {
    let (mut found, mut other) = (Condition::Any, false);
    for m in v {
        let name = match m {
            Value::Enum(e) => Some(e.as_str()),
            Value::Typed(_, a) => match a.first() {
                Some(Value::Enum(e)) => Some(e.as_str()),
                _ => None,
            },
            _ => None,
        };
        match name {
            Some("MAXIMUM_MATERIAL_REQUIREMENT") => found = Condition::Most,
            Some("LEAST_MATERIAL_REQUIREMENT") => found = Condition::Least,
            _ => other = true,
        }
    }
    (found, other)
}

/// As [`export`](super::export), with tolerances on its faces, as AP242.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{Characteristic, Tolerance};
/// use threers::step::{
///     export_toleranced, import_toleranced, StepDatum, StepTolerance, StepTolerances,
/// };
///
/// let body = Body::cuboid([4.0, 3.0, 2.0]);
/// let all = StepTolerances {
///     datums: vec![StepDatum { name: "A".into(), faces: vec![0] }],
///     frames: vec![StepTolerance {
///         faces: vec![2],
///         tolerance: Tolerance::new(Characteristic::Perpendicularity, 0.05).datum("A"),
///     }],
///     ..Default::default()
/// };
/// let (text, _) = export_toleranced(&body, "block", 1e-6, &all)?;
/// let (_, _, read) = import_toleranced(&text, 1e-6).unwrap();
/// assert_eq!(read, all);
/// # Ok::<(), threers::cad::CadError>(())
/// ```
///
/// Fails on a tolerance that means nothing, one from a datum that is not
/// there, and one on a face that the file cannot carry.
pub fn export_toleranced(
    body: &Body,
    name: &str,
    tolerance: f64,
    all: &StepTolerances,
) -> Result<(String, ExportReport), CadError> {
    let n = body.faces().len();
    let fail = |m: String| Err(CadError(m));
    let faces = all.datums.iter().map(|d| &d.faces);
    let faces = faces.chain(all.frames.iter().map(|f| &f.faces));
    for f in faces.chain(all.sizes.iter().map(|s| &s.faces)) {
        if f.is_empty() {
            return fail("a tolerance or a datum is on no face".into());
        }
        if let Some(f) = f.iter().find(|f| **f >= n) {
            return fail(format!("there is no face {f} for a tolerance"));
        }
    }
    for (i, d) in all.datums.iter().enumerate() {
        if d.name.is_empty() || all.datums[..i].iter().any(|o| o.name == d.name) {
            return fail(format!("the datum {:?} says nothing", d.name));
        }
    }
    for f in &all.frames {
        f.tolerance.check().map_err(CadError)?;
        for (d, _) in &f.tolerance.datums {
            for d in d.split('-') {
                if !all.datums.iter().any(|o| o.name == d) {
                    return fail(format!("there is no datum {d:?}"));
                }
            }
        }
    }
    for s in &all.sizes {
        let off = s.off.unwrap_or([0.0; 2]);
        if !(s.size > 0.0 && s.size.is_finite() && off[0] <= off[1] && off[1].is_finite()) {
            return fail(format!("a {} cannot be {} {off:?}", s.of, s.size));
        }
    }
    for d in &all.drawn {
        let there = match d.of {
            StepNoted::Datum(i) => i < all.datums.len(),
            StepNoted::Frame(i) => i < all.frames.len(),
            StepNoted::Size(i) => i < all.sizes.len(),
            StepNoted::Other => true,
        };
        if !there {
            return fail(format!("the note {:?} is of nothing: {:?}", d.name, d.of));
        }
        let lines = d.strokes.lines.iter();
        let rings = d.strokes.filled.iter().flatten();
        let short = lines.clone().any(|l| l.len() < 2) || rings.clone().any(|r| r.len() < 3);
        let none = d.strokes.lines.is_empty() && d.strokes.filled.is_empty();
        if short || none || d.strokes.filled.iter().any(|a| a.is_empty()) {
            return fail(format!("the note {:?} is drawn with nothing", d.name));
        }
        let mut points = lines.chain(rings).flatten().flatten();
        let plane = d.plane.iter().flat_map(|p| [p.origin, p.x, p.y]).flatten();
        if !points.all(|c| c.is_finite()) || !plane.clone().all(|c| c.is_finite()) {
            return fail(format!("the note {:?} is drawn nowhere", d.name));
        }
        if d.plane.is_some_and(|p| v3::normalize(p.normal()).is_none()) {
            return fail(format!("the note {:?} is on no plane", d.name));
        }
    }
    let (text, report, left) = super::export::with_tolerances(body, name, tolerance, all);
    match left.first() {
        Some(f) => fail(format!(
            "the face {f} with a tolerance could not be written"
        )),
        None => Ok((text, report)),
    }
}

/// As [`import`](super::import), with the tolerances on the solid's faces.
pub fn import_toleranced(
    text: &str,
    tolerance: f64,
) -> Result<(Body, ImportReport, StepTolerances), ImportError> {
    let file = parse(text)?;
    let (body, report, ids) = Reader::new(&file, tolerance).solid_with_ids()?;
    let faces: HashMap<u64, usize> = ids.iter().enumerate().map(|(i, f)| (*f, i)).collect();
    let index = file.index();
    let mut pmi = Pmi {
        index,
        faces,
        items: HashMap::new(),
        parts: HashMap::new(),
        features: HashMap::new(),
        unit: 1.0,
        angle: 1.0,
        skipped: HashMap::new(),
    };
    pmi.link(&file.data);
    let all = pmi.read(&file.data);
    Ok((body, report, all))
}

struct Pmi<'a> {
    index: HashMap<u64, &'a Entity>,
    /// From an entity to the face it became.
    faces: HashMap<u64, usize>,
    /// What each aspect of the shape is: entities of its geometry.
    items: HashMap<u64, Vec<u64>>,
    /// The aspects an aspect is made of.
    parts: HashMap<u64, Vec<u64>>,
    /// The features a datum is taken from.
    features: HashMap<u64, Vec<u64>>,
    /// Of the geometry, in metres.
    unit: f64,
    /// Of angles, in radians.
    angle: f64,
    skipped: HashMap<String, usize>,
}

impl<'a> Pmi<'a> {
    fn get(&self, v: &Value) -> Option<&'a Entity> {
        self.index.get(&v.as_ref()?).copied()
    }

    fn link(&mut self, data: &'a [Entity]) {
        for e in data {
            let usage = [
                "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
            ];
            if let Some(a) = usage.iter().find_map(|n| e.part(n))
                && let (Some(of), Some(what)) = (a.get(2).and_then(Value::as_ref), a.get(4))
            {
                let mut ids = Vec::new();
                let mut todo = vec![what];
                while let Some(v) = todo.pop() {
                    match v {
                        Value::Ref(i) => ids.push(*i),
                        Value::List(l) | Value::Typed(_, l) => todo.extend(l),
                        _ => {}
                    }
                }
                self.items.entry(of).or_default().extend(ids);
            }
            let links = [
                "SHAPE_ASPECT_RELATIONSHIP",
                "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP",
            ];
            if let Some(a) = links.iter().find_map(|n| e.part(n))
                && let (Some(from), Some(to)) = (
                    a.get(2).and_then(Value::as_ref),
                    a.get(3).and_then(Value::as_ref),
                )
            {
                let datum = self.index.get(&to).is_some_and(|t| t.is("DATUM"));
                if datum {
                    self.features.entry(to).or_default().push(from);
                } else {
                    self.parts.entry(from).or_default().push(to);
                }
            }
        }
        let units = data
            .iter()
            .filter_map(|e| e.part("GLOBAL_UNIT_ASSIGNED_CONTEXT"));
        let units: Vec<&Entity> = units
            .filter_map(|a| a.first()?.as_list())
            .flatten()
            .filter_map(|u| self.get(u))
            .collect();
        // Degrees are a unit made from radians.
        let angle = units.iter().find(|u| u.is("PLANE_ANGLE_UNIT"));
        let made = angle.and_then(|u| self.get(u.part("CONVERSION_BASED_UNIT")?.get(1)?));
        let by = made.and_then(|m| match m.args.first()? {
            Value::Typed(_, v) => v.first()?.as_real(),
            _ => None,
        });
        if let Some(by) = by.filter(|b| *b > 0.0 && b.is_finite()) {
            self.angle = by;
        }
        let length = units.into_iter().find(|u| u.is("LENGTH_UNIT"));
        if let Some(u) = length.and_then(|u| self.metres(u, 0)) {
            self.unit = u;
        }
    }

    /// A unit of length in metres.
    fn metres(&self, e: &Entity, deep: usize) -> Option<f64> {
        if let Some(a) = e.part("SI_UNIT") {
            let power = match a.first() {
                Some(Value::Enum(p)) => match p.as_str() {
                    "KILO" => 3,
                    "DECI" => -1,
                    "CENTI" => -2,
                    "MILLI" => -3,
                    "MICRO" => -6,
                    "NANO" => -9,
                    _ => return None,
                },
                _ => 0,
            };
            return Some(10f64.powi(power));
        }
        let a = e.part("CONVERSION_BASED_UNIT")?;
        if deep > 4 {
            return None;
        }
        self.length(self.get(a.get(1)?)?, deep + 1)
    }

    /// A length with a unit, in metres.
    fn length(&self, e: &Entity, deep: usize) -> Option<f64> {
        let whole = ["LENGTH_MEASURE_WITH_UNIT", "MEASURE_WITH_UNIT"];
        let a = whole
            .iter()
            .filter_map(|n| e.part(n))
            .find(|a| a.len() == 2)?;
        let size = match &a[0] {
            Value::Typed(n, v) if n.ends_with("LENGTH_MEASURE") => v.first()?.as_real()?,
            _ => return None,
        };
        Some(size * self.metres(self.get(&a[1])?, deep)?)
    }

    /// In the units of the geometry, without what turning there and back adds.
    fn size(&self, v: &Value) -> Option<f64> {
        let v = self.length(self.get(v)?, 0)? / self.unit;
        let short: f64 = format!("{v:.12e}").parse().ok()?;
        Some(short)
    }

    fn faces_of(&self, aspect: u64) -> Vec<usize> {
        let mut out = BTreeSet::new();
        let (mut seen, mut todo) = (BTreeSet::new(), vec![aspect]);
        while let Some(a) = todo.pop() {
            if !seen.insert(a) {
                continue;
            }
            let own = self.items.get(&a).into_iter().flatten();
            out.extend(own.filter_map(|i| self.faces.get(i)));
            todo.extend(self.parts.get(&a).into_iter().flatten());
        }
        out.into_iter().collect()
    }

    fn skip(&mut self, name: &str) {
        *self.skipped.entry(name.into()).or_insert(0) += 1;
    }

    /// The letters of a datum or of a common one.
    fn letters(&self, v: &Value) -> Option<String> {
        match v {
            Value::Ref(_) => {
                let e = self.get(v)?;
                if let Some(a) = e.part("DATUM") {
                    return Some(a.last()?.as_text()?.to_string());
                }
                let inner = ["DATUM_REFERENCE_ELEMENT", "DATUM_REFERENCE_COMPARTMENT"];
                let a = inner.iter().find_map(|n| e.part(n))?;
                self.letters(a.get(4)?)
            }
            Value::List(l) | Value::Typed(_, l) => {
                let all: Option<Vec<String>> = l.iter().map(|v| self.letters(v)).collect();
                all.map(|a| a.join("-"))
            }
            _ => None,
        }
    }

    /// What a tolerance is measured from.
    fn datums(&self, v: &[Value]) -> Option<Vec<(String, Condition)>> {
        let mut out: Vec<(i64, String, Condition)> = Vec::new();
        for s in v {
            let e = self.get(s)?;
            if let Some(a) = e.part("DATUM_SYSTEM") {
                for c in a.get(4)?.as_list()? {
                    let c = self.get(c)?.part("DATUM_REFERENCE_COMPARTMENT")?;
                    let how = c.get(5).and_then(Value::as_list).unwrap_or(&[]);
                    let n = out.len() as i64;
                    out.push((n, self.letters(c.get(4)?)?, condition(how).0));
                }
            } else {
                // As before AP242.
                let a = ["DATUM_REFERENCE", "REFERENCED_MODIFIED_DATUM"];
                let a = a.iter().find_map(|n| e.part(n))?;
                let n = a.first()?.as_int()?;
                let how = match a.get(2) {
                    Some(Value::Enum(m)) if m.starts_with("MAXIMUM") => Condition::Most,
                    Some(Value::Enum(m)) if m.starts_with("LEAST") => Condition::Least,
                    _ => Condition::Any,
                };
                out.push((n, self.letters(a.get(1)?)?, how));
            }
        }
        out.sort_by_key(|o| o.0);
        Some(out.into_iter().map(|(_, d, c)| (d, c)).collect())
    }

    fn frame(&self, e: &Entity, of: Characteristic, own: &str) -> Option<StepTolerance> {
        let a = e.part("GEOMETRIC_TOLERANCE").or_else(|| e.part(own))?;
        let zone = self.size(a.get(2)?)?;
        // On an aspect, or on one that a size is of.
        let on = self.get(a.get(3)?)?;
        let aspect = match on.part("DIMENSIONAL_SIZE") {
            Some(s) => s.first()?.as_ref()?,
            None => on.id,
        };
        let from = e
            .part("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE")
            .and_then(|a| a.first())
            .or_else(|| a.get(4))
            .and_then(Value::as_list);
        let how = e.part("GEOMETRIC_TOLERANCE_WITH_MODIFIERS");
        let how = how.and_then(|a| a.first()).and_then(Value::as_list);
        Some(StepTolerance {
            faces: self.faces_of(aspect),
            tolerance: Tolerance {
                of,
                zone,
                round: false,
                condition: condition(how.unwrap_or(&[])).0,
                datums: self.datums(from.unwrap_or(&[]))?,
            },
        })
    }

    /// The numbers of a point or of a direction.
    fn triple(&self, v: &Value, name: &str) -> Option<V3> {
        let l = self.get(v)?.part(name)?.get(1)?.as_list()?;
        let at = |k: usize| l.get(k).and_then(Value::as_real);
        Some([at(0)?, at(1)?, at(2).unwrap_or(0.0)])
    }

    fn points(&self, v: &Value) -> Vec<V3> {
        let all = v.as_list().unwrap_or(&[]).iter();
        all.filter_map(|p| self.triple(p, "CARTESIAN_POINT"))
            .collect()
    }

    /// The points of a list that triangles and lines are of by number.
    fn listed(&self, v: &Value) -> Vec<V3> {
        let list = self.get(v).and_then(|e| e.part("COORDINATES_LIST"));
        let rows = list.and_then(|a| a.last()).and_then(Value::as_list);
        let row = |r: &Value| {
            let r = r.as_list()?;
            let at = |k: usize| r.get(k).and_then(Value::as_real);
            Some([at(0)?, at(1)?, at(2).unwrap_or(0.0)])
        };
        rows.unwrap_or(&[]).iter().filter_map(row).collect()
    }

    /// The plane of a placement.
    fn plane(&self, v: &Value) -> Option<Frame> {
        let e = self.get(v)?;
        let e = match e.part("PLANE") {
            Some(a) => self.get(a.get(1)?)?,
            None => e,
        };
        let a = e.part("AXIS2_PLACEMENT_3D")?;
        let origin = self.triple(a.get(1)?, "CARTESIAN_POINT")?;
        let way = |k: usize, or: V3| {
            a.get(k)
                .and_then(|d| self.triple(d, "DIRECTION"))
                .unwrap_or(or)
        };
        let z = v3::normalize(way(2, [0.0, 0.0, 1.0]))?;
        let mut x = way(3, [1.0, 0.0, 0.0]);
        let off = v3::dot(x, z);
        if off.abs() > 1e-9 * v3::norm(x) {
            x = v3::normalize(v3::sub(x, v3::scale(z, off)))?;
        }
        Some(Frame {
            origin,
            x,
            y: v3::cross(z, x),
        })
    }

    /// A spline curve, whole.
    fn spline(&self, e: &Entity) -> Option<crate::nurbs::NurbsCurve> {
        let knotted = e.part("B_SPLINE_CURVE_WITH_KNOTS")?;
        let base = e.part("B_SPLINE_CURVE").unwrap_or(knotted);
        let degree = usize::try_from(base.iter().find_map(Value::as_int)?).ok()?;
        let points = self.points(base.iter().find(|v| v.as_list().is_some())?);
        let lists: Vec<&[Value]> = knotted.iter().filter_map(Value::as_list).collect();
        let [.., counts, at] = lists[..] else {
            return None;
        };
        let mut knots = Vec::new();
        for (n, k) in counts.iter().zip(at) {
            let n = usize::try_from(n.as_int()?)
                .ok()
                .filter(|n| *n <= degree + 1)?;
            knots.extend(std::iter::repeat_n(k.as_real()?, n));
        }
        let weights: Option<Vec<f64>> = e.part("RATIONAL_B_SPLINE_CURVE").and_then(|a| {
            let l = a.iter().find_map(Value::as_list)?;
            l.iter().map(Value::as_real).collect()
        });
        crate::nurbs::NurbsCurve::new(degree, knots, &points, weights.as_deref()).ok()
    }

    /// A circle, an ellipse or a spline, a piece of one or of a straight
    /// line, as points.
    fn curve(&self, e: &Entity) -> Option<Vec<V3>> {
        // A circle, or an ellipse: where it is, and half its two widths.
        let circle = |c: &Entity| {
            if let Some(a) = c.part("ELLIPSE") {
                let [.., at, first, second] = a else {
                    return None;
                };
                return Some((self.plane(at)?, [first.as_real()?, second.as_real()?]));
            }
            let a = c.part("CIRCLE")?;
            let r = a.last()?.as_real()?;
            Some((self.plane(a.get(a.len().checked_sub(2)?)?)?, [r, r]))
        };
        let round = |(f, r): (Frame, [f64; 2]), from: f64, to: f64| -> Vec<V3> {
            let n = ((to - from).abs() / (std::f64::consts::TAU / 48.0))
                .ceil()
                .max(1.0) as usize;
            let at = |i: usize| {
                let (sin, cos) = (from + (to - from) * i as f64 / n as f64).sin_cos();
                let off = v3::add(v3::scale(f.x, r[0] * cos), v3::scale(f.y, r[1] * sin));
                v3::add(f.origin, off)
            };
            (0..=n).map(at).collect()
        };
        // A spline from one place along it to another, eight points to
        // each of its pieces.
        let bent = |c: &crate::nurbs::NurbsCurve, from: f64, to: f64| -> Vec<V3> {
            let n = 8 * c.n_control().max(1);
            let at = |i: usize| c.point(from + (to - from) * i as f64 / n as f64);
            (0..=n).map(at).collect()
        };
        if let Some(c) = circle(e) {
            return Some(round(c, 0.0, std::f64::consts::TAU));
        }
        if let Some(c) = self.spline(e) {
            let (from, to) = c.domain();
            return Some(bent(&c, from, to));
        }
        let a = e.part("TRIMMED_CURVE")?;
        let [.., basis, first, second, sense, _] = a else {
            return None;
        };
        let basis = self.get(basis)?;
        // Where it is cut: at a point, or so far along.
        let cut = |v: &Value| {
            let l = v.as_list()?;
            let point = l.iter().find_map(|p| self.triple(p, "CARTESIAN_POINT"));
            let along = l.iter().find_map(|p| match p {
                Value::Typed(n, v) if n == "PARAMETER_VALUE" => v.first()?.as_real(),
                _ => None,
            });
            Some((point, along))
        };
        let (from, to) = (cut(first)?, cut(second)?);
        let forward = !matches!(sense, Value::Enum(s) if s == "F");
        if let Some(l) = basis.part("LINE") {
            let start = self.triple(l.get(1)?, "CARTESIAN_POINT")?;
            let v = self.get(l.get(2)?)?.part("VECTOR")?;
            let way = v3::normalize(self.triple(v.get(1)?, "DIRECTION")?)?;
            let long = v.get(2)?.as_real()?;
            let at = |(p, t): (Option<V3>, Option<f64>)| {
                p.or_else(|| Some(v3::add(start, v3::scale(way, t? * long))))
            };
            return Some(vec![at(from)?, at(to)?]);
        }
        if let Some(c) = self.spline(basis) {
            // By how far along it is cut; whole, if by points alone.
            let (lo, hi) = c.domain();
            let (a, b) = match (from.1, to.1) {
                (Some(a), Some(b)) => (a.clamp(lo, hi), b.clamp(lo, hi)),
                _ => (lo, hi),
            };
            return Some(bent(&c, a, b));
        }
        let (f, r) = circle(basis)?;
        let turn = |(p, t): (Option<V3>, Option<f64>)| {
            let by = t.map(|t| t * self.angle);
            let seen = p.map(|p| {
                let d = v3::sub(p, f.origin);
                (v3::dot(d, f.y) / r[1]).atan2(v3::dot(d, f.x) / r[0])
            });
            by.or(seen)
        };
        let (from, mut to) = (turn(from)?, turn(to)?);
        let whole = std::f64::consts::TAU;
        while forward && to <= from + 1e-12 {
            to += whole;
        }
        while !forward && to >= from - 1e-12 {
            to -= whole;
        }
        if (to - from).abs() > whole + 1e-9 {
            to = from + (to - from).rem_euclid(whole);
        }
        Some(round((f, r), from, to))
    }

    /// What a styled thing is of, if an entity is one.
    fn styled(e: &'a Entity) -> Option<&'a Value> {
        if e.name.is_empty() {
            return e.part("STYLED_ITEM").and_then(|a| a.last());
        }
        let n = e.name.as_str();
        let is = n == "STYLED_ITEM"
            || n == "ANNOTATION_PLANE"
            || (n.contains("ANNOTATION") && n.ends_with("OCCURRENCE"));
        is.then(|| e.args.get(2)).flatten()
    }

    /// What a callout holds, if an entity is one.
    fn held(e: &'a Entity) -> Option<&'a [Value]> {
        let a = match e.part("DRAUGHTING_CALLOUT") {
            Some(a) => a,
            None if e.name.ends_with("_CALLOUT") => &e.args[..],
            None => return None,
        };
        a.iter().rev().find_map(Value::as_list)
    }

    /// The lines and filled areas of something drawn, and the names of what
    /// is drawn otherwise.
    fn gather(&self, v: &Value, out: &mut Strokes, left: &mut Vec<String>, deep: usize) {
        let Some(e) = self.get(v) else { return };
        if deep > 8 {
            return;
        }
        let each = |l: Option<&Value>, out: &mut Strokes, left: &mut Vec<String>| {
            for v in l.and_then(Value::as_list).unwrap_or(&[]) {
                self.gather(v, out, left, deep + 1);
            }
        };
        let numbers = |v: &Value| -> Vec<usize> {
            let l = v.as_list().unwrap_or(&[]).iter();
            l.filter_map(|i| usize::try_from(i.as_int()?).ok())
                .collect()
        };
        let sets = [
            "GEOMETRIC_CURVE_SET",
            "GEOMETRIC_SET",
            "TESSELLATED_GEOMETRIC_SET",
        ];
        if let Some(a) = e.part("POLYLINE") {
            let p = a.last().map(|l| self.points(l)).unwrap_or_default();
            if p.len() > 1 {
                out.lines.push(p);
            }
        } else if let Some(a) = e.part("ANNOTATION_FILL_AREA") {
            let mut area = Vec::new();
            for r in a.last().and_then(Value::as_list).unwrap_or(&[]) {
                let line = self.get(r).and_then(|r| r.part("POLYLINE"));
                let mut p = line.and_then(|a| a.last()).map(|l| self.points(l));
                if let Some(p) = &mut p
                    && p.len() > 1
                    && p.first() == p.last()
                {
                    p.pop();
                }
                match p {
                    Some(p) if p.len() > 2 => area.push(p),
                    _ => left.push("a filled area's curve".into()),
                }
            }
            if !area.is_empty() {
                out.filled.push(area);
            }
        } else if let Some(a) = sets
            .iter()
            .find_map(|n| e.part(n).filter(|a| !a.is_empty()))
        {
            each(a.iter().rev().find(|v| v.as_list().is_some()), out, left);
        } else if let Some(a) = Self::held(e) {
            for v in a {
                self.gather(v, out, left, deep + 1);
            }
        } else if let Some(a) = e.part("TESSELLATED_CURVE_SET")
            && let [_, list, strips] = a
        {
            let at = self.listed(list);
            for s in strips.as_list().unwrap_or(&[]) {
                let p: Vec<V3> = numbers(s)
                    .into_iter()
                    .filter_map(|i| at.get(i.checked_sub(1)?).copied())
                    .collect();
                if p.len() > 1 {
                    out.lines.push(p);
                }
            }
        } else if let Some(a) = e
            .part("COMPLEX_TRIANGULATED_SURFACE_SET")
            .or_else(|| e.part("TRIANGULATED_SURFACE_SET"))
            && a.len() > 5
        {
            let at = self.listed(&a[1]);
            // The points by their numbers, or by the numbers of those.
            let through = numbers(&a[4]);
            let point = |i: usize| {
                let i = i.checked_sub(1)?;
                let i = match through.is_empty() {
                    true => i,
                    false => through.get(i)?.checked_sub(1)?,
                };
                at.get(i).copied()
            };
            let mut three = |t: [usize; 3]| {
                if let (Some(a), Some(b), Some(c)) = (point(t[0]), point(t[1]), point(t[2])) {
                    out.filled.push(vec![vec![a, b, c]]);
                }
            };
            let rows = |v: &Value| -> Vec<Vec<usize>> {
                let l = v.as_list().unwrap_or(&[]).iter();
                l.map(&numbers).collect()
            };
            if e.is("COMPLEX_TRIANGULATED_SURFACE_SET") {
                for s in rows(&a[5]) {
                    for (i, w) in s.windows(3).enumerate() {
                        three(if i % 2 == 0 {
                            [w[0], w[1], w[2]]
                        } else {
                            [w[1], w[0], w[2]]
                        });
                    }
                }
                for f in a.get(6).map(rows).unwrap_or_default() {
                    for w in f.get(1..).unwrap_or(&[]).windows(2) {
                        three([f[0], w[0], w[1]]);
                    }
                }
            } else {
                for t in rows(&a[5]) {
                    if let [a, b, c] = t[..] {
                        three([a, b, c]);
                    }
                }
            }
        } else if let Some(a) = e.part("COMPOSITE_CURVE") {
            for s in a.iter().find_map(Value::as_list).unwrap_or(&[]) {
                let s = self.get(s).and_then(|s| s.part("COMPOSITE_CURVE_SEGMENT"));
                if let Some(v) = s.and_then(|s| s.last()) {
                    self.gather(v, out, left, deep + 1);
                }
            }
        } else if let Some(v) = Self::styled(e) {
            self.gather(v, out, left, deep + 1);
        } else if let Some(a) = e
            .part("TEXT_LITERAL_WITH_EXTENT")
            .or_else(|| e.part("TEXT_LITERAL"))
        {
            // Words: in our letters, not the file's font, at its size.
            let words = a.get(1).and_then(Value::as_text).unwrap_or("");
            let plane = a.get(2).and_then(|v| self.plane(v));
            let size = a.iter().rev().find_map(|v| {
                let e = self.get(v)?.part("PLANAR_EXTENT")?;
                e.last()?.as_real().filter(|h| *h > 0.0)
            });
            let drawn = match (plane, size) {
                // The extent is the whole line's height; ours is the
                // capitals'.
                (Some(plane), Some(size)) if !words.trim().is_empty() => {
                    Strokes::text(words, &plane, None, size / 1.37)
                        .ok()
                        .zip(Some(plane))
                }
                _ => None,
            };
            let Some((mut drawn, plane)) = drawn else {
                left.push("TEXT_LITERAL without a size or a place".into());
                return;
            };
            // It is made about its middle: moved to where it is said to
            // start or to end.
            let aligned = a
                .get(3)
                .and_then(Value::as_text)
                .unwrap_or("")
                .to_lowercase();
            let along = |p: &V3| v3::dot(v3::sub(*p, plane.origin), plane.x);
            let all = || {
                drawn
                    .lines
                    .iter()
                    .chain(drawn.filled.iter().flatten())
                    .flatten()
            };
            let (lo, hi) = all().fold((f64::MAX, f64::MIN), |r, p| {
                (r.0.min(along(p)), r.1.max(along(p)))
            });
            let by = match () {
                () if aligned.contains("left") => -lo,
                () if aligned.contains("right") => -hi,
                () => 0.0,
            };
            let by = v3::scale(plane.x, by);
            let rings = drawn.filled.iter_mut().flatten();
            for p in drawn.lines.iter_mut().chain(rings).flatten() {
                *p = v3::add(*p, by);
            }
            out.lines.extend(drawn.lines);
            out.filled.extend(drawn.filled);
        } else if let Some(p) = self.curve(e) {
            out.lines.push(p);
        } else if e.is("AXIS2_PLACEMENT_3D") || e.is("CARTESIAN_POINT") {
            // Where something is, which is nothing drawn.
        } else {
            let first = e.args.iter().find_map(|a| match a {
                Value::Typed(n, _) => Some(n.as_str()),
                _ => None,
            });
            let name = if e.name.is_empty() {
                first.unwrap_or("")
            } else {
                &e.name
            };
            left.push(name.into());
        }
    }

    /// How the notes are drawn. `of` says what one is a note of.
    fn drawn(&mut self, data: &'a [Entity], of: &dyn Fn(u64) -> StepNoted) -> Vec<StepDrawn> {
        // The plane of each thing that is on one.
        let mut planes: HashMap<u64, Frame> = HashMap::new();
        let mut within: BTreeSet<u64> = BTreeSet::new();
        for e in data {
            if let Some(a) = e.part("ANNOTATION_PLANE")
                && let Some(plane) = Self::styled(e).and_then(|v| self.plane(v))
            {
                let on = a.iter().rev().find_map(Value::as_list).unwrap_or(&[]);
                planes.extend(on.iter().filter_map(Value::as_ref).map(|i| (i, plane)));
            }
            if let Some(a) = Self::held(e) {
                within.extend(a.iter().filter_map(Value::as_ref));
            }
        }
        let mut out = Vec::new();
        let mut used: BTreeSet<u64> = BTreeSet::new();
        let mut one = |s: &mut Self, items: Vec<&'a Value>, what: StepNoted, said: &str| {
            let mut strokes = Strokes::default();
            let mut left = Vec::new();
            for v in &items {
                s.gather(v, &mut strokes, &mut left, 0);
            }
            left.sort();
            left.dedup();
            for l in left {
                s.skip(&format!("drawn as {l}"));
            }
            if strokes.lines.is_empty() && strokes.filled.is_empty() {
                return;
            }
            let entities = items.iter().filter_map(|v| s.get(v));
            let name = entities.clone().find_map(|e| {
                let own = e.part("REPRESENTATION_ITEM").or(Some(&e.args[..]));
                own?.first()?.as_text().filter(|t| !t.is_empty())
            });
            // Its own plane, or that of what it holds.
            let inner = entities.clone().filter_map(Self::held).flatten();
            let ids = items.iter().copied().chain(inner).filter_map(Value::as_ref);
            let plane = ids.filter_map(|i| planes.get(&i)).next().copied();
            out.push(StepDrawn {
                of: what,
                name: name.unwrap_or(said).into(),
                plane,
                strokes,
            });
        };
        let links = [
            "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
            "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER",
        ];
        for e in data {
            let Some(a) = links.iter().find_map(|n| e.part(n)) else {
                continue;
            };
            let (Some(what), Some(item)) = (a.get(2).and_then(Value::as_ref), a.get(4)) else {
                continue;
            };
            let items: Vec<&Value> = match item {
                Value::List(l) | Value::Typed(_, l) => l.iter().collect(),
                v => vec![v],
            };
            used.extend(items.iter().filter_map(|v| v.as_ref()));
            let said = a.first().and_then(Value::as_text).unwrap_or("");
            one(self, items, of(what), said);
        }
        // And those that are of nothing that is said.
        for e in data {
            let model = e.part("DRAUGHTING_MODEL").map(|a| match a.len() {
                0 => e.part("REPRESENTATION").unwrap_or(a),
                _ => a,
            });
            let items = model.and_then(|a| a.get(1)).and_then(Value::as_list);
            for v in items.unwrap_or(&[]) {
                let Some(i) = self.get(v) else { continue };
                // Not the solid with its colour, which is among them too.
                let styled = Self::styled(i).is_some()
                    && (i.name.contains("ANNOTATION") || i.name.is_empty());
                let is = (Self::held(i).is_some() || styled) && !i.is("ANNOTATION_PLANE");
                if is && !used.contains(&i.id) && !within.contains(&i.id) {
                    used.insert(i.id);
                    one(self, vec![v], StepNoted::Other, "");
                }
            }
        }
        out
    }

    fn read(mut self, data: &'a [Entity]) -> StepTolerances {
        let mut out = StepTolerances::default();
        // The entities of the datums, by name, and of the frames and sizes.
        let mut named: Vec<(String, u64)> = Vec::new();
        let (mut framed, mut sized): (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
        // Tolerances with a round zone, and the limits of sizes.
        let mut round: BTreeSet<u64> = BTreeSet::new();
        let mut off: HashMap<u64, [f64; 2]> = HashMap::new();
        let mut value: HashMap<u64, f64> = HashMap::new();
        for e in data {
            if let Some(a) = e.part("TOLERANCE_ZONE")
                && let [.., tolerances, form] = a
            {
                let form = self.get(form).and_then(|f| f.part("TOLERANCE_ZONE_FORM"));
                if form.and_then(|f| f.first()).and_then(Value::as_text) == Some(ROUND) {
                    let all = tolerances.as_list().unwrap_or(&[]);
                    round.extend(all.iter().filter_map(Value::as_ref));
                }
            }
            if let Some([range, of]) = e.part("PLUS_MINUS_TOLERANCE")
                && let Some(of) = of.as_ref()
                && let Some([lo, hi]) = self.get(range).and_then(|r| r.part("TOLERANCE_VALUE"))
                && let (Some(lo), Some(hi)) = (self.size(lo), self.size(hi))
            {
                off.insert(of, [lo, hi]);
            }
            if let Some([of, shape]) = e.part("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION")
                && let Some(of) = of.as_ref()
                && let Some(s) = self
                    .get(shape)
                    .and_then(|s| s.part("SHAPE_DIMENSION_REPRESENTATION"))
            {
                let items = s.get(1).and_then(Value::as_list).unwrap_or(&[]);
                let named = |name: &str| {
                    let is = |v: &&Value| {
                        let item = self.get(v).and_then(|e| e.part("REPRESENTATION_ITEM"));
                        item.and_then(|i| i.first()).and_then(Value::as_text) == Some(name)
                    };
                    items.iter().find(is).and_then(|v| self.size(v))
                };
                let limits = named("lower limit").zip(named("upper limit"));
                let first = || items.iter().find_map(|v| self.size(v));
                let size = named("nominal value");
                let size = size.or_else(|| limits.map(|(lo, hi)| 0.5 * (lo + hi)).or_else(first));
                if let Some(size) = size {
                    value.insert(of, size);
                    if let Some((lo, hi)) = limits {
                        off.insert(of, [lo - size, hi - size]);
                    }
                }
            }
        }
        for e in data {
            if let Some(name) = e
                .part("DATUM")
                .and_then(|a| a.last())
                .and_then(Value::as_text)
            {
                // By its feature, or some files by itself.
                let own = self.features.get(&e.id).into_iter().flatten();
                let own = own.chain(std::iter::once(&e.id));
                let faces: BTreeSet<usize> = own.flat_map(|f| self.faces_of(*f)).collect();
                named.push((name.into(), e.id));
                out.datums.push(StepDatum {
                    name: name.into(),
                    faces: faces.into_iter().collect(),
                });
            }
            if let Some((name, kind)) = kinds().into_iter().find(|(n, _)| e.is(n)) {
                match self.frame(e, kind, name) {
                    Some(mut f) => {
                        f.tolerance.round = round.contains(&e.id);
                        out.frames.push(f);
                        framed.push(e.id);
                    }
                    None => self.skip(name),
                }
            }
            // Or a size that is a datum's feature too.
            let size = e.part("DIMENSIONAL_SIZE");
            if let Some(a) = size.or_else(|| e.part("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE")) {
                let aspect = match size {
                    Some(a) => a.first().and_then(Value::as_ref),
                    None => Some(e.id),
                };
                let of = a.last().and_then(Value::as_text);
                match (aspect, of, value.get(&e.id)) {
                    (Some(aspect), Some(of), Some(size)) => {
                        sized.push(e.id);
                        out.sizes.push(StepSize {
                            faces: self.faces_of(aspect),
                            of: of.into(),
                            size: *size,
                            off: off.get(&e.id).copied(),
                        })
                    }
                    _ => self.skip("DIMENSIONAL_SIZE"),
                }
            }
            for other in ["DIMENSIONAL_LOCATION", "ANGULAR_LOCATION", "ANGULAR_SIZE"] {
                if e.is(other) {
                    self.skip(other);
                }
            }
        }
        out.datums.sort_by(|a, b| a.name.cmp(&b.name));
        let features = self.features.clone();
        let datums = &out.datums;
        let of = |id: u64| {
            let datum = named
                .iter()
                .find(|(_, d)| *d == id || features.get(d).is_some_and(|f| f.contains(&id)));
            if let Some((name, _)) = datum {
                let at = datums.iter().position(|d| d.name == *name);
                return at.map_or(StepNoted::Other, StepNoted::Datum);
            }
            if let Some(i) = framed.iter().position(|f| *f == id) {
                return StepNoted::Frame(i);
            }
            let size = sized.iter().position(|s| *s == id);
            size.map_or(StepNoted::Other, StepNoted::Size)
        };
        out.drawn = self.drawn(data, &of);
        out.skipped = self.skipped.into_iter().collect();
        out.skipped.sort();
        out
    }
}

/// What the entities of the tolerances hang on.
pub(super) struct Base {
    /// The product's shape, its representation and the unit of length.
    pub product: u64,
    pub shape: u64,
    pub unit: u64,
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

fn flag(b: bool) -> Value {
    Value::Enum(if b { "T" } else { "F" }.into())
}

impl Writer {
    /// A part of the shape that is some faces, a datum's or any.
    fn aspect(&mut self, b: &Base, name: &str, datum: bool, faces: &[u64]) -> u64 {
        let own = |kind: &str, w: &mut Writer| {
            w.add(
                kind,
                vec![text(name), text(""), Value::Ref(b.product), flag(true)],
            )
        };
        let link = |w: &mut Writer, aspect: u64, face: u64| {
            w.add(
                "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                vec![
                    text(""),
                    text(""),
                    Value::Ref(aspect),
                    Value::Ref(b.shape),
                    Value::Ref(face),
                ],
            );
        };
        if let [face] = faces {
            let id = own(
                if datum {
                    "DATUM_FEATURE"
                } else {
                    "SHAPE_ASPECT"
                },
                self,
            );
            link(self, id, *face);
            return id;
        }
        let whole = if datum {
            self.complex(vec![
                Value::Typed("COMPOSITE_GROUP_SHAPE_ASPECT".into(), vec![]),
                Value::Typed("COMPOSITE_SHAPE_ASPECT".into(), vec![]),
                Value::Typed("DATUM_FEATURE".into(), vec![]),
                Value::Typed(
                    "SHAPE_ASPECT".into(),
                    vec![
                        text(name),
                        text("multiple elements"),
                        Value::Ref(b.product),
                        flag(true),
                    ],
                ),
            ])
        } else {
            own("COMPOSITE_GROUP_SHAPE_ASPECT", self)
        };
        for f in faces {
            let id = own("SHAPE_ASPECT", self);
            link(self, id, *f);
            self.add(
                "SHAPE_ASPECT_RELATIONSHIP",
                vec![text(""), text(""), Value::Ref(whole), Value::Ref(id)],
            );
        }
        whole
    }

    fn measure(&mut self, b: &Base, v: f64) -> u64 {
        self.add(
            "LENGTH_MEASURE_WITH_UNIT",
            vec![
                Value::Typed("LENGTH_MEASURE".into(), vec![Value::Real(v)]),
                Value::Ref(b.unit),
            ],
        )
    }

    /// Writes them, and says which faces they are on were not.
    pub(super) fn tolerances(&mut self, all: &StepTolerances, b: &Base) -> Vec<usize> {
        let mut left = Vec::new();
        let written = self.written.clone();
        let mut ids = |faces: &[usize]| -> Vec<u64> {
            let mut out = Vec::new();
            for f in faces {
                let own = written.iter().filter(|w| w.0 == *f).map(|w| w.1);
                let n = out.len();
                out.extend(own);
                if out.len() == n {
                    left.push(*f);
                }
            }
            out
        };
        let product = Value::Ref(b.product);
        // What was written for each datum, frame and size.
        let mut noted: [Vec<u64>; 3] = Default::default();
        let mut datums: HashMap<&str, u64> = HashMap::new();
        for d in &all.datums {
            let feature = self.aspect(b, &d.name, true, &ids(&d.faces));
            let datum = self.add(
                "DATUM",
                vec![
                    text(""),
                    text(""),
                    product.clone(),
                    flag(false),
                    text(&d.name),
                ],
            );
            self.add(
                "SHAPE_ASPECT_RELATIONSHIP",
                vec![text(""), text(""), Value::Ref(feature), Value::Ref(datum)],
            );
            datums.insert(&d.name, datum);
            noted[0].push(feature);
        }
        for f in &all.frames {
            let t = &f.tolerance;
            let aspect = self.aspect(b, "", false, &ids(&f.faces));
            let zone = self.measure(b, t.zone);
            let mut compartments = Vec::new();
            for (d, how) in &t.datums {
                let base: Vec<u64> = d
                    .split('-')
                    .filter_map(|d| datums.get(d).copied())
                    .collect();
                let base = match base[..] {
                    [one] => Value::Ref(one),
                    _ => {
                        let each = base.iter().map(|d| {
                            Value::Ref(self.add(
                                "DATUM_REFERENCE_ELEMENT",
                                vec![
                                    text(""),
                                    text(""),
                                    product.clone(),
                                    flag(false),
                                    Value::Ref(*d),
                                    Value::Omitted,
                                ],
                            ))
                        });
                        Value::Typed(
                            "COMMON_DATUM_LIST".into(),
                            vec![Value::List(each.collect())],
                        )
                    }
                };
                let how = modifier(*how).map_or(Value::Omitted, |m| {
                    let m = Value::Typed("SIMPLE_DATUM_REFERENCE_MODIFIER".into(), vec![m]);
                    Value::List(vec![m])
                });
                compartments.push(Value::Ref(self.add(
                    "DATUM_REFERENCE_COMPARTMENT",
                    vec![text(""), text(""), product.clone(), flag(false), base, how],
                )));
            }
            let (kind, _) = kinds()
                .into_iter()
                .find(|k| k.1 == t.of)
                .expect("every characteristic has an entity");
            let own = vec![text(""), text(""), Value::Ref(zone), Value::Ref(aspect)];
            let mut parts = Vec::new();
            if !compartments.is_empty() {
                let system = self.add(
                    "DATUM_SYSTEM",
                    vec![
                        text(""),
                        text(""),
                        product.clone(),
                        flag(false),
                        Value::List(compartments),
                    ],
                );
                parts.push(Value::Typed(
                    "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE".into(),
                    vec![Value::List(vec![Value::Ref(system)])],
                ));
            }
            if let Some(m) = modifier(t.condition) {
                parts.push(Value::Typed(
                    "GEOMETRIC_TOLERANCE_WITH_MODIFIERS".into(),
                    vec![Value::List(vec![m])],
                ));
            }
            let id = if parts.is_empty() {
                self.add(kind, own)
            } else {
                // The parts of one in the order of their names.
                parts.insert(0, Value::Typed("GEOMETRIC_TOLERANCE".into(), own));
                parts.push(Value::Typed(kind.into(), vec![]));
                parts.sort_by_key(|p| match p {
                    Value::Typed(n, _) => n.clone(),
                    _ => String::new(),
                });
                self.complex(parts)
            };
            noted[1].push(id);
            if t.round {
                let form = self.add("TOLERANCE_ZONE_FORM", vec![text(ROUND)]);
                self.add(
                    "TOLERANCE_ZONE",
                    vec![
                        text(""),
                        text(""),
                        product.clone(),
                        flag(false),
                        Value::List(vec![Value::Ref(id)]),
                        Value::Ref(form),
                    ],
                );
            }
        }
        for s in &all.sizes {
            let aspect = self.aspect(b, "", false, &ids(&s.faces));
            let size = self.add("DIMENSIONAL_SIZE", vec![Value::Ref(aspect), text(&s.of)]);
            noted[2].push(size);
            let item = self.complex(vec![
                Value::Typed("LENGTH_MEASURE_WITH_UNIT".into(), vec![]),
                Value::Typed("MEASURE_REPRESENTATION_ITEM".into(), vec![]),
                Value::Typed(
                    "MEASURE_WITH_UNIT".into(),
                    vec![
                        Value::Typed("POSITIVE_LENGTH_MEASURE".into(), vec![Value::Real(s.size)]),
                        Value::Ref(b.unit),
                    ],
                ),
                Value::Typed("REPRESENTATION_ITEM".into(), vec![text("nominal value")]),
            ]);
            let context = self.data_context(b.shape);
            let shape = self.add(
                "SHAPE_DIMENSION_REPRESENTATION",
                vec![text(""), Value::List(vec![Value::Ref(item)]), context],
            );
            self.add(
                "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION",
                vec![Value::Ref(size), Value::Ref(shape)],
            );
            if let Some([lo, hi]) = s.off {
                let (lo, hi) = (self.measure(b, lo), self.measure(b, hi));
                let range = self.add("TOLERANCE_VALUE", vec![Value::Ref(lo), Value::Ref(hi)]);
                self.add(
                    "PLUS_MINUS_TOLERANCE",
                    vec![Value::Ref(range), Value::Ref(size)],
                );
            }
        }
        self.drawn(all, b, &noted);
        left
    }

    /// A line through points, closed or not, and its first point.
    fn polyline(&mut self, points: &[V3], closed: bool) -> (u64, u64) {
        // Each as it is: none is moved onto another that is near.
        let mut ids: Vec<u64> = Vec::new();
        for p in points {
            let at = Value::List(p.iter().map(|x| Value::Real(*x)).collect());
            ids.push(self.add("CARTESIAN_POINT", vec![text(""), at]));
        }
        let first = ids.first().copied().unwrap_or(0);
        if closed {
            ids.push(first);
        }
        let all = Value::List(ids.into_iter().map(Value::Ref).collect());
        (self.add("POLYLINE", vec![text(""), all]), first)
    }

    /// How they are drawn: each note a callout of lines and filled areas, on
    /// its plane, and of what it is.
    fn drawn(&mut self, all: &StepTolerances, b: &Base, noted: &[Vec<u64>; 3]) {
        if all.drawn.is_empty() {
            return;
        }
        let size = all.drawn.iter().filter_map(|d| d.strokes.bounds());
        let size = size.map(|[lo, hi]| v3::norm(v3::sub(hi, lo)));
        let size = size.fold(0.0, f64::max);
        let wide = if size > 0.0 { size / 400.0 } else { 1e-3 };
        let one = |id: u64| Value::List(vec![Value::Ref(id)]);
        let black = self.add("DRAUGHTING_PRE_DEFINED_COLOUR", vec![text("black")]);
        let font = self.add(
            "DRAUGHTING_PRE_DEFINED_CURVE_FONT",
            vec![text("continuous")],
        );
        let wide = Value::Typed("POSITIVE_LENGTH_MEASURE".into(), vec![Value::Real(wide)]);
        let curve = self.add(
            "CURVE_STYLE",
            vec![text(""), Value::Ref(font), wide, Value::Ref(black)],
        );
        let lines = self.add("PRESENTATION_STYLE_ASSIGNMENT", vec![one(curve)]);
        let colour = self.add("FILL_AREA_STYLE_COLOUR", vec![text(""), Value::Ref(black)]);
        let fill = self.add("FILL_AREA_STYLE", vec![text(""), one(colour)]);
        let fills = self.add("PRESENTATION_STYLE_ASSIGNMENT", vec![one(fill)]);
        let mut items = Vec::new();
        let mut callouts = Vec::new();
        for d in &all.drawn {
            let mut parts = Vec::new();
            for l in &d.strokes.lines {
                let (line, _) = self.polyline(l, false);
                parts.push(Value::Ref(self.add(
                    "ANNOTATION_CURVE_OCCURRENCE",
                    vec![text(""), one(lines), Value::Ref(line)],
                )));
            }
            for a in &d.strokes.filled {
                let rings: Vec<(u64, u64)> = a.iter().map(|r| self.polyline(r, true)).collect();
                let start = rings.first().map_or(0, |r| r.1);
                let rings = rings.into_iter().map(|r| Value::Ref(r.0)).collect();
                let area = self.add("ANNOTATION_FILL_AREA", vec![text(""), Value::List(rings)]);
                parts.push(Value::Ref(self.add(
                    "ANNOTATION_FILL_AREA_OCCURRENCE",
                    vec![text(""), one(fills), Value::Ref(area), Value::Ref(start)],
                )));
            }
            let callout = self.add(
                "DRAUGHTING_CALLOUT",
                vec![text(&d.name), Value::List(parts)],
            );
            items.push(Value::Ref(callout));
            if let Some(p) = &d.plane {
                let way = |w: &mut Writer, d: V3| {
                    let d = Value::List(d.iter().map(|x| Value::Real(*x)).collect());
                    Value::Ref(w.add("DIRECTION", vec![text(""), d]))
                };
                let at = Value::List(p.origin.iter().map(|x| Value::Real(*x)).collect());
                let at = self.add("CARTESIAN_POINT", vec![text(""), at]);
                let normal = v3::normalize(p.normal()).unwrap_or([0.0, 0.0, 1.0]);
                let (z, x) = (way(self, normal), way(self, p.x));
                let place = self.add("AXIS2_PLACEMENT_3D", vec![text(""), Value::Ref(at), z, x]);
                let plane = self.add("PLANE", vec![text(""), Value::Ref(place)]);
                items.push(Value::Ref(self.add(
                    "ANNOTATION_PLANE",
                    vec![text(""), one(lines), Value::Ref(plane), one(callout)],
                )));
            }
            let of = match d.of {
                StepNoted::Datum(i) => noted[0].get(i),
                StepNoted::Frame(i) => noted[1].get(i),
                StepNoted::Size(i) => noted[2].get(i),
                StepNoted::Other => None,
            };
            callouts.push((callout, of.copied().unwrap_or(b.product)));
        }
        let context = self.data_context(b.shape);
        let model = self.add(
            "DRAUGHTING_MODEL",
            vec![text(""), Value::List(items), context],
        );
        for (callout, of) in callouts {
            self.add(
                "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
                vec![
                    text("PMI representation to presentation link"),
                    text(""),
                    Value::Ref(of),
                    Value::Ref(model),
                    Value::Ref(callout),
                ],
            );
        }
    }

    /// The context of a representation that was written.
    fn data_context(&self, shape: u64) -> Value {
        let e = self.data.iter().find(|e| e.id == shape);
        e.and_then(|e| e.args.get(2))
            .cloned()
            .unwrap_or(Value::Omitted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> StepTolerances {
        StepTolerances {
            datums: vec![
                StepDatum {
                    name: "A".into(),
                    faces: vec![0],
                },
                StepDatum {
                    name: "B".into(),
                    faces: vec![2, 3],
                },
                StepDatum {
                    name: "C".into(),
                    faces: vec![4],
                },
            ],
            frames: vec![
                StepTolerance {
                    faces: vec![0],
                    tolerance: Tolerance::new(Characteristic::Flatness, 0.02),
                },
                StepTolerance {
                    faces: vec![1, 5],
                    tolerance: Tolerance::new(Characteristic::Position, 0.1)
                        .around()
                        .at(Condition::Most)
                        .datum("A")
                        .datum_at("B", Condition::Least),
                },
                StepTolerance {
                    faces: vec![4],
                    tolerance: Tolerance::new(Characteristic::TotalRunout, 0.3).datum("A-C"),
                },
            ],
            sizes: vec![StepSize {
                faces: vec![1],
                of: "diameter".into(),
                size: 6.0,
                off: Some([-0.05, 0.1]),
            }],
            skipped: vec![],
            drawn: vec![],
        }
    }

    #[test]
    fn tolerances_come_back_as_they_went() {
        let body = Body::cuboid([4.0, 3.0, 2.0]);
        let (text, report) = export_toleranced(&body, "b", 1e-6, &all()).unwrap();
        assert!(report.is_exact() && text.contains("AP242"));
        let (_, read, back) = import_toleranced(&text, 1e-6).unwrap();
        assert!(read.is_complete());
        assert_eq!(back, all());
        // Without them it is the file it was.
        assert!(super::super::export(&body, "b", 1e-6)
            .0
            .contains("AUTOMOTIVE_DESIGN"));
        // In another unit the figures are as large as the solid's.
        let text = text.replace("SI_UNIT($,.METRE.)", "SI_UNIT(.MILLI.,.METRE.)");
        assert_eq!(import_toleranced(&text, 1e-6).unwrap().2, all());
    }

    #[test]
    fn what_means_nothing_is_not_written() {
        let body = Body::cuboid([4.0, 3.0, 2.0]);
        let fails = |change: &dyn Fn(&mut StepTolerances), says: &str| {
            let mut t = all();
            change(&mut t);
            let e = export_toleranced(&body, "b", 1e-6, &t).unwrap_err().0;
            assert!(e.contains(says), "{e}");
        };
        fails(&|t| t.frames[0].faces = vec![6], "no face 6");
        fails(&|t| t.frames[0].faces = vec![], "no face");
        fails(&|t| t.frames[0].tolerance.zone = 0.0, "zone");
        fails(&|t| t.datums.truncate(2), "no datum \"C\"");
        fails(&|t| t.sizes[0].off = Some([1.0, 0.0]), "diameter");
    }

    #[test]
    fn what_is_drawn_comes_back_as_it_went() {
        let body = Body::cuboid([40.0, 30.0, 20.0]);
        let mut t = all();
        let style = DimensionStyle::default();
        t.draw(&body, 2.0, &style).unwrap();
        assert_eq!(t.drawn.len(), 7);
        assert_eq!(t.drawn[6].name, "⌀6 +0.1/-0.05");
        // Each stands off its face, and two on one face above each other.
        let mid = |d: &StepDrawn| {
            let [lo, hi] = d.strokes.bounds().unwrap();
            v3::scale(v3::add(lo, hi), 0.5)
        };
        for d in &t.drawn {
            let [lo, hi] = d.strokes.bounds().unwrap();
            let out = (0..3).any(|k| {
                hi[k] > [20.0, 15.0, 10.0][k] + 5.0 || lo[k] < -[20.0, 15.0, 10.0][k] - 5.0
            });
            assert!(out, "{} {lo:?} {hi:?}", d.name);
            let p = d.plane.unwrap();
            assert!(v3::dot(p.x, p.y).abs() < 1e-12);
        }
        // The datum A and the flatness are both on the face 0.
        assert!(v3::norm(v3::sub(mid(&t.drawn[0]), mid(&t.drawn[3]))) > 4.0);
        // A note of nothing that is said, too.
        t.drawn.push(StepDrawn {
            of: StepNoted::Other,
            name: "see the drawing".into(),
            plane: None,
            strokes: Strokes::text("X", &Frame::XY, None, 1.0).unwrap(),
        });
        let (text, _) = export_toleranced(&body, "b", 1e-6, &t).unwrap();
        assert_eq!(text.matches("DRAUGHTING_CALLOUT(").count(), 8);
        assert_eq!(text.matches("ANNOTATION_PLANE(").count(), 7);
        let (_, _, back) = import_toleranced(&text, 1e-6).unwrap();
        assert_eq!(back.skipped, vec![]);
        assert_eq!(back.drawn.len(), 8);
        for (a, b) in back.drawn.iter().zip(&t.drawn) {
            assert_eq!((a.of, &a.name, &a.strokes), (b.of, &b.name, &b.strokes));
            match (a.plane, b.plane) {
                (Some(a), Some(b)) => {
                    let near = |a: V3, b: V3| v3::norm(v3::sub(a, b)) < 1e-12;
                    assert!(a.origin == b.origin && near(a.x, b.x) && near(a.y, b.y));
                }
                (p, q) => assert!(p.is_none() && q.is_none(), "{} {p:?} {q:?}", a.name),
            }
        }
        // The rest is as it was without them.
        let mut bare = back.clone();
        bare.drawn.clear();
        assert_eq!(bare, all());

        let fails = |change: &dyn Fn(&mut StepTolerances), says: &str| {
            let mut t = t.clone();
            change(&mut t);
            let e = export_toleranced(&body, "b", 1e-6, &t).unwrap_err().0;
            assert!(e.contains(says), "{e}");
        };
        fails(&|t| t.drawn[0].of = StepNoted::Frame(9), "of nothing");
        fails(&|t| t.drawn[0].strokes = Strokes::default(), "with nothing");
        fails(&|t| t.drawn[0].strokes.lines[0][0][1] = f64::NAN, "nowhere");
        fails(
            &|t| t.drawn[0].plane.as_mut().unwrap().y = [0.0; 3],
            "no plane",
        );
        let mut none = all();
        none.frames[0].faces = vec![9];
        assert!(none.draw(&body, 2.0, &style).is_err());
    }

    /// As other programs write them: in triangles and lines by number, in
    /// sets of curves, and in letters, which are left.
    #[test]
    fn notes_of_other_programs_are_read() {
        let body = Body::cuboid([4.0, 3.0, 2.0]);
        let mut t = all();
        t.sizes.clear();
        let (text, _) = export_toleranced(&body, "b", 1e-6, &t).unwrap();
        let flat = text.find("FLATNESS_TOLERANCE").unwrap();
        let id = text[..flat].rfind('#').unwrap();
        let flat = text[id..flat].trim_end_matches('=').to_string();
        let more = format!(
            "#9000=COORDINATES_LIST('',4,((0.,0.,5.),(1.,0.,5.),(1.,1.,5.),(0.,1.,5.)));
#9001=TESSELLATED_CURVE_SET('',#9000,((1,2,3),(3,4)));
#9002=COMPLEX_TRIANGULATED_SURFACE_SET('',#9000,4,((0.,0.,1.)),(),((1,2,4,3)),((1,2,3,4)));
#9003=TESSELLATED_GEOMETRIC_SET('',(#9001,#9002));
#9004=TESSELLATED_ANNOTATION_OCCURRENCE('flat',(),#9003);
#9005=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',{flat},#9020,#9004);
#9006=CARTESIAN_POINT('',(0.,0.,6.));
#9007=CARTESIAN_POINT('',(2.,0.,6.));
#9008=POLYLINE('',(#9006,#9007));
#9009=GEOMETRIC_CURVE_SET('',(#9008,#9010,#9021,#9022,#9040,#9046));
#9021=TRIMMED_CURVE('',#9010,(PARAMETER_VALUE(90.)),(PARAMETER_VALUE(0.)),.F.,.PARAMETER.);
#9022=ELLIPSE('',#9013,2.,1.);
#9010=CIRCLE('',#9013,1.);
#9011=ANNOTATION_OCCURRENCE('loose',(),#9009);
#9012=CARTESIAN_POINT('',(0.,0.,5.));
#9013=AXIS2_PLACEMENT_3D('',#9012,$,$);
#9014=PLANE('',#9013);
#9015=ANNOTATION_PLANE('',(),#9014,(#9004));
#9016=ANNOTATION_TEXT_OCCURRENCE('words',(),#9017);
#9017=TEXT_LITERAL('','0.02',#9013,'',.RIGHT.,#9018);
#9018=DRAUGHTING_PRE_DEFINED_TEXT_FONT('');
#9040=B_SPLINE_CURVE_WITH_KNOTS('',2,(#9041,#9042,#9043),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#9041=CARTESIAN_POINT('',(0.,0.,5.));
#9042=CARTESIAN_POINT('',(1.,2.,5.));
#9043=CARTESIAN_POINT('',(2.,0.,5.));
#9044=CARTESIAN_POINT('',(1.,0.,5.));
#9045=CARTESIAN_POINT('',(0.,1.,5.));
#9046=TRIMMED_CURVE('',#9022,(#9044),(#9045),.T.,.CARTESIAN.);
#9050=ANNOTATION_TEXT_OCCURRENCE('sized',(),#9051);
#9051=TEXT_LITERAL_WITH_EXTENT('','0.02',#9013,'baseline left',.RIGHT.,#9018,#9052);
#9052=PLANAR_EXTENT('',8.,2.74);
#9020=DRAUGHTING_MODEL('',(#9004,#9011,#9015,#9016,#9050),$);
ENDSEC;"
        );
        let end = text.rfind("ENDSEC;").unwrap();
        let text = format!("{}{more}{}", &text[..end], &text[end + 7..]);
        // Its angles are in degrees.
        let radian = text.find("PLANE_ANGLE_UNIT()").unwrap();
        let start = text[..radian].rfind('#').unwrap();
        let stop = radian + text[radian..].find(";").unwrap();
        let id = text[start..radian].split('=').next().unwrap().to_string();
        let degree = format!(
            "{id}=(CONVERSION_BASED_UNIT('DEGREE',#9031)NAMED_UNIT(*)PLANE_ANGLE_UNIT());
#9030=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#9031=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.017453292519943295),#9030)"
        );
        let text = format!("{}{degree}{}", &text[..start], &text[stop..]);
        let (_, _, back) = import_toleranced(&text, 1e-6).unwrap();
        assert_eq!(back.drawn.len(), 3, "{:?}", back.skipped);
        let d = &back.drawn[0];
        assert_eq!((d.of, d.name.as_str()), (StepNoted::Frame(0), "flat"));
        assert_eq!(d.plane.unwrap().origin, [0.0, 0.0, 5.0]);
        assert_eq!(d.plane.unwrap().y, [0.0, 1.0, 0.0]);
        // Two lines; two triangles of a strip and two of a fan.
        assert_eq!((d.strokes.lines.len(), d.strokes.filled.len()), (2, 4));
        assert_eq!(d.strokes.lines[1], [[1.0, 1.0, 5.0], [0.0, 1.0, 5.0]]);
        let d = &back.drawn[1];
        assert_eq!((d.of, d.name.as_str()), (StepNoted::Other, "loose"));
        assert_eq!(d.strokes.lines[0], [[0.0, 0.0, 6.0], [2.0, 0.0, 6.0]]);
        // A whole circle, and a quarter of one that is given in degrees.
        let (ring, arc) = (&d.strokes.lines[1], &d.strokes.lines[2]);
        assert_eq!((ring.len(), arc.len()), (49, 13));
        let near = |a: V3, b: V3| v3::norm(v3::sub(a, b)) < 1e-12;
        assert!(near(ring[12], [0.0, 1.0, 5.0]) && near(ring[48], [1.0, 0.0, 5.0]));
        assert!(near(arc[0], [0.0, 1.0, 5.0]) && near(arc[12], [1.0, 0.0, 5.0]));
        // An ellipse twice as long as wide, whole and a quarter of it, and
        // a spline, which is a parabola through (1, 1).
        let (oval, part, bent) = (
            &d.strokes.lines[3],
            &d.strokes.lines[5],
            &d.strokes.lines[4],
        );
        assert!(near(oval[0], [2.0, 0.0, 5.0]) && near(oval[12], [0.0, 1.0, 5.0]));
        assert_eq!(part.len(), 13);
        assert!(near(part[0], [2.0, 0.0, 5.0]) && near(part[12], [0.0, 1.0, 5.0]));
        assert!(near(bent[0], [0.0, 0.0, 5.0]) && near(bent[bent.len() / 2], [1.0, 1.0, 5.0]));
        // Words with a size are drawn, in letters 2 high that start at the
        // plane's origin; those without are counted.
        let d = &back.drawn[2];
        assert_eq!(d.name, "sized");
        assert!(d.strokes.filled.len() >= 4, "{}", d.strokes.filled.len());
        let [lo, hi] = d.strokes.bounds().unwrap();
        assert!(
            lo[0].abs() < 1e-9 && hi[0] > 3.0 && hi[0] < 8.0,
            "{lo:?} {hi:?}"
        );
        assert!(
            (hi[1] - lo[1] - 2.0).abs() < 0.3 && (lo[2] - 5.0).abs() < 1e-9,
            "{lo:?} {hi:?}"
        );
        let left: Vec<&str> = back.skipped.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(left, ["drawn as TEXT_LITERAL without a size or a place"]);
    }

    /// Against files of parts whose drawings are known: set `THREERS_PMI` to
    /// the folder of NIST's test cases.
    #[test]
    fn known_parts_are_read() {
        let Ok(dir) = std::env::var("THREERS_PMI") else {
            return;
        };
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
        files.sort_by_key(|f| f.path());
        for f in files {
            let path = f.path();
            if path.extension().is_none_or(|e| e != "stp") {
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let Ok((body, _, t)) = import_toleranced(&text, 1e-3) else {
                // One of them has no solid, only the tolerances.
                println!("{}: no solid", path.display());
                continue;
            };
            let none = t.frames.iter().filter(|f| f.faces.is_empty()).count();
            let bare = t.datums.iter().filter(|d| d.faces.is_empty()).count();
            println!(
                "{}: {} faces, {} frames ({none} on no face), {} datums ({bare} bare), {} sizes, {:?}",
                path.file_name().unwrap().to_string_lossy(),
                body.faces().len(),
                t.frames.len(),
                t.datums.len(),
                t.sizes.len(),
                t.skipped
            );
            let of = |n: StepNoted| t.drawn.iter().filter(|d| d.of == n).count();
            let linked = t.drawn.len() - of(StepNoted::Other);
            let length: f64 = t.drawn.iter().map(|d| d.strokes.length()).sum();
            let planes = t.drawn.iter().filter(|d| d.plane.is_some()).count();
            println!(
                "   drawn: {} ({linked} of something here, {planes} on a plane), {length:.1} long",
                t.drawn.len()
            );
            for f in &t.frames {
                println!("   {:?} {:?}", f.faces, f.tolerance);
            }
            assert!(!t.frames.is_empty() && !t.datums.is_empty());
            for f in &t.frames {
                f.tolerance.check().unwrap_or_else(|e| println!("   ! {e}"));
            }
        }
    }
}
