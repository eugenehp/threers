//! The rest of [`cad`](crate::cad) with plain numbers: parts made step by
//! step, assemblies, drawing sheets, sheet metal laid flat, moulds and
//! milling paths.

use super::{fail, Design, FlatError, Out, Solid};
use crate::brep::Body;
use crate::cad::{
    mould, unfold, Angle, Assembly, ComponentId, Corners, Cutter, Dim, Feature, FeatureId, Flange,
    Frame, Hole, Layout, Mate, MateId, MateKind, Milling, MouldOptions, Part, Pose, Roughing, Row,
    Sheet, Shown, Sketch, Travel,
};
use crate::exporters::{write_dxf, write_gcode, write_svg, GcodeOptions, GcodePath};
use crate::Params;

/// A size: a number, or a formula of named numbers as text, `"2 * width"`.
#[derive(Debug, Clone, PartialEq)]
pub enum Amount {
    Number(f64),
    Formula(String),
}

impl Amount {
    fn dim(&self) -> Dim {
        match self {
            Amount::Number(n) => Dim::from(*n),
            Amount::Formula(f) => Dim::from(f.as_str()),
        }
    }
}

impl From<f64> for Amount {
    fn from(n: f64) -> Amount {
        Amount::Number(n)
    }
}

impl From<&str> for Amount {
    fn from(f: &str) -> Amount {
        Amount::Formula(f.into())
    }
}

/// A plane from nine numbers: a point on it, and its x and y. They are made
/// square to each other and one long.
fn frame(plane: &[f64; 9]) -> Out<Frame> {
    let at = |k: usize| [plane[k], plane[k + 1], plane[k + 2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |v: [f64; 3]| {
        let l = dot(v, v).sqrt();
        (l > 1e-12 && l.is_finite()).then(|| v.map(|c| c / l))
    };
    let Some(x) = unit(at(3)) else {
        return fail("a plane's x has to point somewhere");
    };
    let y = at(6);
    let off = dot(y, x);
    let y = [0, 1, 2].map(|k| y[k] - off * x[k]);
    let Some(y) = unit(y) else {
        return fail("a plane's y has to point away from its x");
    };
    if plane.iter().any(|c| !c.is_finite()) {
        return fail("a plane is nine numbers");
    }
    Ok(Frame {
        origin: at(0),
        x,
        y,
    })
}

fn params(numbers: &[(String, f64)]) -> Out<Params> {
    let mut params = Params::new();
    for (name, value) in numbers {
        if let Err(e) = params.set(name, *value) {
            return fail(format!("{name}: {e}"));
        }
    }
    Ok(params)
}

// ---------------------------------------------------------------- features

impl Design {
    /// An empty one. `tolerance` is how near two points are one, 0.001 say
    /// for a part in millimetres.
    pub fn new(tolerance: f64) -> Out<Design> {
        if !(tolerance > 0.0 && tolerance.is_finite()) {
            return fail("a tolerance is more than nothing");
        }
        Ok(Design::wrap(crate::cad::History::new(tolerance)))
    }

    fn id(&self, feature: usize) -> Out<FeatureId> {
        match self.history().features().nth(feature) {
            Some(f) => Ok(f.0),
            None => fail(format!("there is no feature {feature}")),
        }
    }

    fn ids(&self, features: &[usize]) -> Out<Vec<FeatureId>> {
        features.iter().map(|f| self.id(*f)).collect()
    }

    fn add(&mut self, name: &str, feature: Feature) -> usize {
        self.history_mut().add(name, feature);
        self.history().len() - 1
    }

    /// The part as it was last built.
    fn part(&self) -> Out<&Part> {
        let last = self.history().features().last().map(|f| f.0);
        match last.and_then(|id| self.history().after(id)) {
            Some(part) => Ok(part),
            None => fail("it has not been built: rebuild it first"),
        }
    }

    /// A sketch on a plane (a point on it, its x and its y): closed outlines
    /// through points, circles as `[x, y, radius]`, and single points, which
    /// holes are made at. Gives its place among the features.
    pub fn sketch(
        &mut self,
        name: &str,
        plane: &[f64; 9],
        outlines: &[Vec<[f64; 2]>],
        circles: &[[f64; 3]],
        points: &[[f64; 2]],
    ) -> Out<usize> {
        let on = frame(plane)?;
        let mut s = Sketch::new();
        for o in outlines {
            if o.len() < 3 {
                return fail("an outline goes through three points or more");
            }
            s.polygon(o);
        }
        for c in circles {
            if !(c[2] > 0.0) {
                return fail("a circle has a radius");
            }
            let middle = s.point([c[0], c[1]]);
            s.circle(middle, c[2]);
        }
        for p in points {
            s.point(*p);
        }
        Ok(self.add(name, Feature::sketch(s, on)))
    }

    /// Material from a sketch, so far out of its plane.
    pub fn extrude(&mut self, name: &str, sketch: usize, height: &Amount) -> Out<usize> {
        let sketch = self.id(sketch)?;
        Ok(self.add(name, Feature::extrude(sketch, height.dim())))
    }

    /// Material taken away under a sketch, between two heights over its
    /// plane.
    pub fn cut(&mut self, name: &str, sketch: usize, from: &Amount, to: &Amount) -> Out<usize> {
        let sketch = self.id(sketch)?;
        Ok(self.add(name, Feature::cut(sketch, from.dim(), to.dim())))
    }

    /// A hole at each point of a sketch: through everything, or so deep.
    pub fn hole(
        &mut self,
        name: &str,
        sketch: usize,
        diameter: &Amount,
        depth: Option<&Amount>,
    ) -> Out<usize> {
        let sketch = self.id(sketch)?;
        let hole = match depth {
            Some(depth) => Hole::blind(diameter.dim(), depth.dim()),
            None => Hole::through(diameter.dim()),
        };
        Ok(self.add(name, Feature::hole(sketch, hole)))
    }

    /// The ends of each edge of the part as it was last built, six numbers
    /// for each: what [`fillet`](Self::fillet) and [`flange`](Self::flange)
    /// take the numbers of.
    pub fn edges(&self) -> Out<Vec<[f64; 6]>> {
        let body = &self.part()?.body;
        let at = body.vertices();
        let edges = body.edges().iter().map(|e| {
            let (a, b) = (at[e.vertices[0]], at[e.vertices[1]]);
            [a[0], a[1], a[2], b[0], b[1], b[2]]
        });
        Ok(edges.collect())
    }

    fn edge_refs(&self, edges: &[usize]) -> Out<Vec<crate::cad::EdgeRef>> {
        let part = self.part()?;
        let named = |e: &usize| match part.edge_ref(*e) {
            Some(r) => Ok(r),
            None => fail(format!("there is no edge {e}")),
        };
        edges.iter().map(named).collect()
    }

    /// Edges rounded, by their numbers in [`edges`](Self::edges).
    pub fn fillet(&mut self, name: &str, edges: &[usize], radius: &Amount) -> Out<usize> {
        let edges = self.edge_refs(edges)?;
        Ok(self.add(name, Feature::fillet(edges, radius.dim())))
    }

    /// Sheet metal: a wall bent up from each of some edges of a plate.
    pub fn flange(
        &mut self,
        name: &str,
        edges: &[usize],
        length: &Amount,
        radius: &Amount,
        closed: Option<&Amount>,
    ) -> Out<usize> {
        let edges = self.edge_refs(edges)?;
        let mut flange = Flange::new(edges, length.dim(), radius.dim());
        if let Some(gap) = closed {
            flange = flange.corners(Corners::Meet { gap: gap.dim() });
        }
        Ok(self.add(name, Feature::Flange(flange)))
    }

    /// Features again in a row: `count` of them, `spacing` apart `along`.
    pub fn pattern(
        &mut self,
        name: &str,
        features: &[usize],
        along: [f64; 3],
        spacing: &Amount,
        count: &Amount,
    ) -> Out<usize> {
        let features = self.ids(features)?;
        let row = Row::new(along, spacing.dim(), count.dim());
        Ok(self.add(name, Feature::pattern(features, Layout::Grid(vec![row]))))
    }

    /// Features again all the way round a line, `count` of them.
    pub fn pattern_round(
        &mut self,
        name: &str,
        features: &[usize],
        about: [f64; 3],
        axis: [f64; 3],
        count: &Amount,
    ) -> Out<usize> {
        let features = self.ids(features)?;
        let layout = Layout::around(about, axis, count.dim());
        Ok(self.add(name, Feature::pattern(features, layout)))
    }

    /// Features again on the other side of a plane.
    pub fn mirror(&mut self, name: &str, features: &[usize], plane: &[f64; 9]) -> Out<usize> {
        let (features, across) = (self.ids(features)?, frame(plane)?);
        Ok(self.add(name, Feature::mirror(features, across)))
    }

    /// Leaves a feature out of the part, or puts it back.
    pub fn suppress(&mut self, feature: usize, yes: bool) -> Out<()> {
        let id = self.id(feature)?;
        self.history_mut().suppress(id, yes);
        Ok(())
    }

    /// Takes a feature out of the list: those after it move up by one.
    pub fn remove(&mut self, feature: usize) -> Out<()> {
        let id = self.id(feature)?;
        self.history_mut().remove(id);
        Ok(())
    }
}

// -------------------------------------------------------------- assemblies

fn kind(name: &str) -> Out<MateKind> {
    Ok(match name {
        "fastened" => MateKind::Fastened,
        "revolute" => MateKind::Revolute,
        "slider" => MateKind::Slider,
        "cylindrical" => MateKind::Cylindrical,
        "planar" => MateKind::Planar,
        "ball" => MateKind::Ball,
        "parallel" => MateKind::Parallel,
        _ => {
            return fail(format!(
                "{name} is no mate: fastened, revolute, slider, cylindrical, planar, ball or parallel"
            ));
        }
    })
}

fn travel(name: &str) -> Out<Travel> {
    Ok(match name {
        "x" => Travel::X,
        "y" => Travel::Y,
        "z" => Travel::Z,
        "turn" => Travel::Turn,
        _ => return fail(format!("{name} is no travel: x, y, z or turn")),
    })
}

/// What [`FlatAssembly::solve`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Solved {
    /// How many ways it may still move.
    pub freedom: usize,
    /// Where each part is: its origin, and how it is turned as a quaternion
    /// `x, y, z, w`.
    pub poses: Vec<[f64; 7]>,
    /// The mates that ask for nothing the others do not.
    pub redundant: Vec<usize>,
}

/// Parts held together by mates: [`Assembly`]. Parts and mates go by the
/// order they were added in.
#[derive(Default)]
pub struct FlatAssembly {
    inner: Assembly,
    parts: Vec<ComponentId>,
    mates: Vec<MateId>,
}

impl FlatAssembly {
    pub fn new() -> FlatAssembly {
        FlatAssembly::default()
    }

    /// From what [`to_json`](Self::to_json) wrote.
    pub fn from_json(text: &str) -> Out<FlatAssembly> {
        let inner = Assembly::from_json(text).map_err(|e| FlatError(e.0))?;
        Ok(FlatAssembly {
            parts: inner.components().map(|c| c.0).collect(),
            mates: inner.mates().map(|m| m.0).collect(),
            inner,
        })
    }

    pub fn to_json(&self) -> String {
        self.inner.to_json()
    }

    fn part(&self, part: usize) -> Out<ComponentId> {
        match self.parts.get(part) {
            Some(id) => Ok(*id),
            None => fail(format!("there is no part {part}")),
        }
    }

    /// Adds a part: its number.
    pub fn add(&mut self, name: &str, solid: &Solid) -> usize {
        let id = self.inner.add(name, Part::from(solid.body().clone()));
        self.parts.push(id);
        self.parts.len() - 1
    }

    /// The names of the parts.
    pub fn names(&self) -> Vec<String> {
        self.inner.components().map(|c| c.1.to_string()).collect()
    }

    /// Holds a part where it is, or lets it go.
    pub fn fix(&mut self, part: usize, yes: bool) -> Out<()> {
        let id = self.part(part)?;
        self.inner.set_fixed(id, yes);
        Ok(())
    }

    /// Puts a part somewhere: its origin, and how it is turned, `x, y, z, w`.
    pub fn place(&mut self, part: usize, origin: [f64; 3], rotation: [f64; 4]) -> Out<()> {
        let id = self.part(part)?;
        self.inner.set_pose(id, Pose { origin, rotation });
        Ok(())
    }

    /// A mate between a plane of one part and a plane of another, each in
    /// its part's own space. The two come to face each other, as two faces
    /// that touch do: `fastened`, `revolute` (about the planes' z),
    /// `slider` (along it), `cylindrical`, `planar`, `ball` or `parallel`.
    /// Gives its number.
    pub fn mate(
        &mut self,
        name: &str,
        how: &str,
        a: usize,
        on_a: &[f64; 9],
        b: usize,
        on_b: &[f64; 9],
    ) -> Out<usize> {
        let mate = Mate::new(
            kind(how)?,
            self.part(a)?,
            frame(on_a)?,
            self.part(b)?,
            frame(on_b)?,
        );
        self.mates.push(self.inner.mate(name, mate));
        Ok(self.mates.len() - 1)
    }

    /// The same between a face of one and a face of the other, by their
    /// numbers in each solid.
    pub fn mate_faces(
        &mut self,
        name: &str,
        how: &str,
        a: usize,
        face_a: usize,
        b: usize,
        face_b: usize,
    ) -> Out<usize> {
        let (ia, ib) = (self.part(a)?, self.part(b)?);
        let face = |id: ComponentId, face: usize| {
            let named = self.inner.part(id).and_then(|p| p.face_ref(face));
            named.ok_or_else(|| FlatError(format!("there is no face {face}")))
        };
        let mate = Mate::new(kind(how)?, ia, face(ia, face_a)?, ib, face(ib, face_b)?);
        self.mates.push(self.inner.mate(name, mate));
        Ok(self.mates.len() - 1)
    }

    /// Holds a mate at some place of one of its travels: `x`, `y`, `z` or
    /// `turn`, in radians.
    pub fn hold(&mut self, mate: usize, along: &str, at: &Amount) -> Out<()> {
        let along = travel(along)?;
        let id = self.mates.get(mate).copied();
        let Some(m) = id.and_then(|id| self.inner.edit_mate(id)) else {
            return fail(format!("there is no mate {mate}"));
        };
        m.release(along);
        m.held.push((along, at.dim()));
        Ok(())
    }

    /// Moves the parts to where the mates have them.
    pub fn solve(&mut self, numbers: &[(String, f64)]) -> Out<Solved> {
        let done = self.inner.solve(&params(numbers)?);
        let done = done.map_err(|e| FlatError(e.to_string()))?;
        let pose = |id: &ComponentId| {
            let p = self.inner.pose(*id).unwrap_or_default();
            let (o, r) = (p.origin, p.rotation);
            [o[0], o[1], o[2], r[0], r[1], r[2], r[3]]
        };
        let nth = |id: &MateId| self.mates.iter().position(|m| m == id);
        Ok(Solved {
            freedom: done.freedom,
            poses: self.parts.iter().map(pose).collect(),
            redundant: done.redundant.iter().filter_map(nth).collect(),
        })
    }

    /// Where parts are in each other: the two parts, how deep, and the
    /// volume they share.
    pub fn clashes(&self, tolerance: f64) -> Vec<(usize, usize, f64, f64)> {
        let found = self.inner.clashes(tolerance).found;
        let one = |c: &crate::cad::Clash| (c.parts[0], c.parts[1], c.depth, c.volume);
        found.iter().map(one).collect()
    }

    /// Each different part and how many of it there are.
    pub fn parts_list(&self) -> Vec<(String, usize)> {
        self.inner.parts_list()
    }

    /// The front, side, top and corner views of it on a sheet.
    pub fn drawing(&self, size: [f64; 2], third_angle: bool) -> FlatDrawing {
        draw(&self.inner.shown(), size, third_angle)
    }
}

// ---------------------------------------------------------------- drawings

/// A drawing sheet as lines and text: [`crate::cad::Drawing`].
pub struct FlatDrawing(crate::cad::Drawing);

fn draw(shown: &[Shown], size: [f64; 2], third_angle: bool) -> FlatDrawing {
    let mut sheet = Sheet::new(size);
    let angle = if third_angle {
        Angle::Third
    } else {
        Angle::First
    };
    sheet.standard_views(shown, angle);
    FlatDrawing(sheet.draw(shown))
}

impl FlatDrawing {
    pub fn to_svg(&self) -> String {
        write_svg(&self.0.to_svg())
    }

    pub fn to_dxf(&self) -> String {
        write_dxf(&self.0.to_dxf())
    }

    pub fn to_pdf(&self) -> Vec<u8> {
        self.0.to_pdf()
    }

    /// How many lines and how many texts are on it.
    pub fn counts(&self) -> [usize; 2] {
        [self.0.lines.len(), self.0.texts.len()]
    }
}

// ------------------------------------------------- sheet metal and moulds

/// A bent sheet laid flat: [`crate::cad::FlatSheet`].
#[derive(Debug, Clone, PartialEq)]
pub struct Unfolded {
    /// Its outline first, then its holes, each as points `x, y`.
    pub outlines: Vec<Vec<[f64; 2]>>,
    /// Each bend: the two ends of its line, its angle, and its inside
    /// radius.
    pub bends: Vec<[f64; 6]>,
    pub size: [f64; 2],
    pub thickness: f64,
    pub area: f64,
    /// The same as a DXF file, for a laser or a punch.
    pub dxf: String,
}

/// A mould for a part: [`crate::cad::Mould`].
pub struct FlatMould {
    pub cavity: Solid,
    pub core: Solid,
    /// Each piece that moves apart from the two halves, the way it goes, and
    /// whether it is a lifter.
    pub slides: Vec<(Solid, [f64; 3], bool)>,
    /// Where the halves meet, along the pull.
    pub height: f64,
}

impl Solid {
    /// The front, side, top and corner views of it on a sheet of this size.
    pub fn drawing(&self, size: [f64; 2], third_angle: bool) -> FlatDrawing {
        let part = Part::from(self.body().clone());
        draw(&[Shown::from(&part)], size, third_angle)
    }

    /// A solid of bent sheet laid flat, from one of its flat faces. `k` is
    /// where in the thickness the metal keeps its length, 0 to 1.
    pub fn unfold(&self, face: usize, k: f64) -> Out<Unfolded> {
        let tolerance = self.tolerance().max(1e-6);
        let flat = unfold(self.body(), face, k, tolerance).map_err(|e| FlatError(e.0))?;
        let points = |o: &Vec<crate::cad::FlatCurve>| -> Vec<[f64; 2]> {
            let mut all: Vec<[f64; 2]> = Vec::new();
            for c in o {
                for p in c.points(tolerance.max(1e-3)) {
                    if all.last() != Some(&p) {
                        all.push(p);
                    }
                }
            }
            if all.len() > 1 && all.first() == all.last() {
                all.pop();
            }
            all
        };
        let bend = |b: &crate::cad::BendLine| {
            let [a, c] = b.line;
            let angle = if b.up { b.bend.angle } else { -b.bend.angle };
            [a[0], a[1], c[0], c[1], angle, b.bend.radius]
        };
        Ok(Unfolded {
            outlines: flat.outlines.iter().map(points).collect(),
            bends: flat.bends.iter().map(bend).collect(),
            size: flat.size(),
            thickness: flat.thickness,
            area: flat.area,
            dxf: write_dxf(&flat.to_dxf()),
        })
    }

    /// The two halves of a mould for it, pulled apart along `pull`, with
    /// `margin` of steel round the part. `slides` are the ways pieces may go
    /// out sideways for what the halves would hold, and `lifters` the ways
    /// pieces of the core may go up leaning.
    pub fn mould(
        &self,
        pull: [f64; 3],
        margin: f64,
        slides: &[[f64; 3]],
        lifters: &[[f64; 3]],
    ) -> Out<FlatMould> {
        let mut o = MouldOptions::new(pull, margin);
        o.slides = slides.to_vec();
        o.lifters = lifters.to_vec();
        let made = mould(self.body(), &o, self.tolerance().max(1e-6));
        let made = made.map_err(|e| FlatError(e.0))?;
        let slide = |s: &crate::cad::Slide| (Solid::of(s.body.clone()), s.way, s.lifts);
        Ok(FlatMould {
            slides: made.slides.iter().map(slide).collect(),
            cavity: Solid::of(made.cavity),
            core: Solid::of(made.core),
            height: made.height,
        })
    }
}

// ----------------------------------------------------------------- milling

/// Paths for a cutter, each a run of points `x, y, z` it goes through.
pub type Paths = Vec<Vec<[f64; 3]>>;

/// A part to be milled from above: [`Milling`].
pub struct FlatMilling(Milling);

fn paths(made: Result<Vec<GcodePath>, crate::cad::CadError>) -> Out<Paths> {
    match made {
        Ok(p) => Ok(p.into_iter().map(|p| p.points).collect()),
        Err(e) => fail(e.0),
    }
}

fn cutter(diameter: f64, ball: bool) -> Cutter {
    if ball {
        Cutter::ball(diameter)
    } else {
        Cutter::flat(diameter)
    }
}

impl FlatMilling {
    /// The part as the machine holds it: the cutter comes down the z of
    /// `setup`, which is the world's unless given.
    pub fn new(solid: &Solid, setup: Option<&[f64; 9]>) -> Out<FlatMilling> {
        let setup = match setup {
            Some(plane) => frame(plane)?,
            None => Frame::XY,
        };
        let body: &Body = solid.body();
        match Milling::new(body, &setup, solid.tolerance().max(1e-4)) {
            Ok(m) => Ok(FlatMilling(m)),
            Err(e) => fail(e.0),
        }
    }

    /// The box it is in, in the setup's space.
    pub fn bounds(&self) -> [[f64; 3]; 2] {
        self.0.bounds()
    }

    /// Clears what is not the part in levels, `down` each and `over` from
    /// one pass to the next.
    pub fn rough(&self, diameter: f64, ball: bool, down: f64, over: f64) -> Out<Paths> {
        paths(
            self.0
                .rough(&cutter(diameter, ball), &Roughing::new(down, over)),
        )
    }

    /// The same keeping the width of cut even, as adaptive clearing does.
    pub fn adaptive(&self, diameter: f64, ball: bool, down: f64, over: f64) -> Out<Paths> {
        paths(
            self.0
                .adaptive(&cutter(diameter, ball), &Roughing::new(down, over)),
        )
    }

    /// Round the walls in levels, `down` each.
    pub fn contour(&self, diameter: f64, ball: bool, down: f64) -> Out<Paths> {
        paths(self.0.contour(&cutter(diameter, ball), down))
    }

    /// To and fro over it, `over` apart and turned by `angle` from x.
    pub fn parallel(&self, diameter: f64, ball: bool, over: f64, angle: f64) -> Out<Paths> {
        paths(self.0.parallel(&cutter(diameter, ball), over, angle))
    }

    /// Each hole of this diameter that is open upwards, drilled `past` its
    /// bottom.
    pub fn drill(&self, diameter: f64, past: f64) -> Paths {
        let made = self.0.drill(diameter, past);
        made.into_iter().map(|p| p.points).collect()
    }

    /// A thread cut in each hole that fits it, with a cutter that is
    /// narrower than the hole.
    pub fn thread(
        &self,
        cutter_diameter: f64,
        major: f64,
        pitch: f64,
        depth: Option<f64>,
        left: bool,
    ) -> Out<Paths> {
        paths(self.0.thread(cutter_diameter, major, pitch, depth, left))
    }
}

/// Paths as G-code, in millimetres, with a feed rate and a height to travel
/// at.
pub fn gcode(all: &[Vec<[f64; 3]>], feed_rate: f64, safe_z: Option<f64>) -> Out<String> {
    if !(feed_rate > 0.0 && feed_rate.is_finite()) {
        return fail("a feed rate is more than nothing");
    }
    let options = GcodeOptions {
        feed_rate,
        safe_z,
        ..Default::default()
    };
    let all: Vec<GcodePath> = all.iter().map(|p| GcodePath::new(p.clone())).collect();
    Ok(write_gcode(&all, &options))
}

// ---------------------------------------------------------------- meetings

#[cfg(not(target_arch = "wasm32"))]
mod meetings {
    use super::{params, Design, FlatError, Out};
    use crate::cad::{History, Host, Meeting};
    use std::time::Duration;

    fn no(e: crate::cad::CadError) -> FlatError {
        FlatError(e.0)
    }

    /// Where designs are shared over a network: [`Host`].
    pub struct FlatHost(Host);

    impl FlatHost {
        /// Listens at an address, `"0.0.0.0:7000"` say; port 0 picks a free
        /// one. Those who join have to know the word. The line is not
        /// encrypted: see [`open_sealed`](Self::open_sealed).
        pub fn open(address: &str, word: &str) -> Out<FlatHost> {
            Host::open(address, word).map(FlatHost).map_err(no)
        }

        /// The same on lines that are encrypted. `secret` is this host's
        /// key, from [`new_key`](super::new_key), and `only` the public
        /// keys of those who may come in; empty lets in whoever knows the
        /// word.
        #[cfg(feature = "sealed")]
        pub fn open_sealed(
            address: &str,
            word: &str,
            secret: [u8; 32],
            only: &[[u8; 32]],
        ) -> Out<FlatHost> {
            let me = crate::cad::Identity::from_secret(secret).map_err(no)?;
            let only = (!only.is_empty()).then_some(only);
            let host = Host::open_sealed(address, word, &me, only);
            host.map(FlatHost).map_err(no)
        }

        /// Where it listens.
        pub fn address(&self) -> String {
            self.0.address().to_string()
        }

        /// Lets others join in on a design, by a name.
        pub fn share(&self, name: &str, design: &Design, numbers: &[(String, f64)]) -> Out<()> {
            let numbers = params(numbers)?;
            self.0.share(name, design.history(), &numbers).map_err(no)
        }

        /// A design with every change so far, for [`resume`](Self::resume).
        pub fn save(&self, name: &str) -> Option<String> {
            self.0.save(name)
        }

        pub fn resume(&self, name: &str, saved: &str) -> Out<()> {
            self.0.resume::<History>(name, saved).map_err(no)
        }

        /// How many are there now.
        pub fn guests(&self, name: &str) -> usize {
            self.0.guests(name)
        }

        /// Who is there on sealed lines: each one's number and public key.
        pub fn who(&self, name: &str) -> Vec<(u32, [u8; 32])> {
            self.0.who(name)
        }
    }

    /// A design that is shared at a host: [`Meeting`].
    pub struct FlatMeeting(Meeting<History>);

    impl FlatMeeting {
        pub fn join(address: &str, word: &str, name: &str) -> Out<FlatMeeting> {
            let m = Meeting::<History>::join(address, word, name);
            m.map(FlatMeeting).map_err(no)
        }

        /// Joins a host that was opened sealed, as the one with this secret
        /// key. With `host`, only the host with that public key is spoken
        /// to.
        #[cfg(feature = "sealed")]
        pub fn join_sealed(
            address: &str,
            word: &str,
            name: &str,
            secret: [u8; 32],
            host: Option<[u8; 32]>,
        ) -> Out<FlatMeeting> {
            let me = crate::cad::Identity::from_secret(secret).map_err(no)?;
            let m = Meeting::<History>::join_sealed(address, word, name, &me, host);
            m.map(FlatMeeting).map_err(no)
        }

        /// One's own number here.
        pub fn site(&self) -> u32 {
            self.0.site()
        }

        /// The design as it is here now, to change.
        pub fn design(&self) -> Design {
            Design::wrap(self.0.shared.design.clone())
        }

        /// Puts a changed design in its place: what differs is what
        /// [`sync`](Self::sync) sends.
        pub fn set_design(&mut self, design: &Design) {
            self.0.shared.design = design.history().clone();
        }

        /// Sets one of the numbers that are shared with the design.
        pub fn set_number(&mut self, name: &str, value: f64) -> Out<()> {
            let set = self.0.shared.params.set(name, value);
            set.map_err(|e| FlatError(format!("{name}: {e}")))
        }

        /// Builds the design with the numbers that are shared.
        pub fn rebuild(&mut self) -> Out<super::Solid> {
            let shared = &mut self.0.shared;
            match shared.design.rebuild(&shared.params) {
                Ok(part) => Ok(super::Solid::of(part.body.clone())),
                Err(e) => Err(FlatError(e.to_string())),
            }
        }

        /// Sends what was changed here and takes in what the others did,
        /// without waiting: how many changes came.
        pub fn sync(&mut self) -> Out<usize> {
            self.0.sync().map_err(no)
        }

        /// The same, waiting so many seconds at most for something to come.
        pub fn wait(&mut self, seconds: f64) -> Out<usize> {
            let most = Duration::try_from_secs_f64(seconds);
            let most = most.map_err(|_| FlatError("seconds are not less than none".into()))?;
            self.0.wait(most).map_err(no)
        }

        /// Connects again after the line was lost.
        pub fn rejoin(&mut self) -> Out<()> {
            self.0.rejoin().map_err(no)
        }
    }

    /// A new key for sealed lines: its secret half and its public half.
    #[cfg(feature = "sealed")]
    pub fn new_key() -> Out<([u8; 32], [u8; 32])> {
        let me = crate::cad::Identity::new().map_err(no)?;
        Ok((me.secret(), me.public()))
    }

    /// The public half of a key from its secret half.
    #[cfg(feature = "sealed")]
    pub fn public_key(secret: [u8; 32]) -> Out<[u8; 32]> {
        let me = crate::cad::Identity::from_secret(secret).map_err(no)?;
        Ok(me.public())
    }
}

#[cfg(all(feature = "sealed", not(target_arch = "wasm32")))]
pub use meetings::{new_key, public_key};
#[cfg(not(target_arch = "wasm32"))]
pub use meetings::{FlatHost, FlatMeeting};

#[cfg(test)]
#[path = "cad_tests.rs"]
mod tests;
