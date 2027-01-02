//! A part as the steps that make it, rebuilt when one of them changes.

use super::along::{carry_along, Along};
use super::bend::{self, Flange};
use super::build::{self, Built, FaceSource, Frame, Path};
use super::form;
use super::profile::{Profile, Segment};
use super::repeat::{self, Hole, HoleFace, Layout, Rigid};
use super::reshape::{self, edge_faces, same_surface, size_of};
use super::rib;
use super::sketch::{CurveId, Dim, PointId, Sketch, SketchCurve};
use super::slots::SITE;
use super::thread::{Thread, Threaded};
use super::CadError;
use crate::brep::body::Footprint;
use crate::brep::{Body, BooleanOp, Surface};
use crate::nurbs::{v3, V3};
use crate::params::Params;
use std::collections::BTreeMap;

/// A step of a [`History`]. It keeps its meaning when others come and go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FeatureId(pub(super) u64);

/// A face, by how it came to be: the same face after a rebuild, whatever has
/// become of the numbers in [`Body::faces`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FaceName {
    pub feature: FeatureId,
    pub part: FacePart,
}

/// Which of the faces a feature made.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FacePart {
    /// The profile where a solid starts, and where it ends.
    Start,
    End,
    /// The side a sketch curve makes; `piece` counts along a path or a loft.
    Side {
        curve: CurveId,
        piece: usize,
    },
    /// The round or bevel between two faces.
    Between(Box<FaceName>, Box<FaceName>),
    /// Where rounds or bevels meet.
    Corner,
    /// The far side of the wall from a face.
    Inside(Box<FaceName>),
    /// A face of a solid brought in ready made, by its number there.
    Given(usize),
    /// A pattern's or mirror's copy of a face, by which along each row it is.
    Copy {
        of: Box<FaceName>,
        at: [usize; 3],
    },
    /// Of the hole drilled at a sketch's point.
    Hole {
        point: PointId,
        face: HoleFace,
    },
    /// The groove of a modelled thread on a face.
    Thread(Box<FaceName>),
    /// Of a shape pressed out of a sheet: the wall of a side of its outline,
    /// or its end, on the side it is pressed towards or `inside` it.
    Formed {
        curve: Option<CurveId>,
        inside: bool,
    },
}

/// One or more faces of the solid as it is when a feature comes to it.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceRef {
    pub name: FaceName,
    /// Where it was picked, as shares of the solid's bounding box: tells
    /// between faces of one name, such as a side cut in two. `None` is all of
    /// them.
    pub near: Option<V3>,
}

/// The edge or edges between two faces.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeRef {
    pub faces: [FaceName; 2],
    /// As [`FaceRef::near`].
    pub near: Option<V3>,
}

/// The plane a sketch is on.
#[derive(Debug, Clone, PartialEq)]
pub enum On {
    Frame(Frame),
    /// A flat face, moved `offset` out of it. The world's origin and x (or y,
    /// on a face square to x) say where the sketch's own are.
    Face {
        face: FaceRef,
        offset: Dim,
    },
}

/// What a new solid does to the one there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Combine {
    #[default]
    Add,
    Cut,
    Intersect,
}

/// What a feature does. Angles are radians.
#[derive(Debug, Clone)]
pub enum Feature {
    /// Outlines for the features after it.
    Sketch {
        sketch: Sketch,
        on: On,
    },
    Extrude {
        sketch: FeatureId,
        from: Dim,
        to: Dim,
        draft: Dim,
        combine: Combine,
    },
    /// About the line through `about` along `along`, in the sketch's plane.
    Revolve {
        sketch: FeatureId,
        about: [f64; 2],
        along: [f64; 2],
        angle: Dim,
        combine: Combine,
    },
    /// Along straight runs between `points`, its corners rounded to `bend`.
    /// The sketch's origin runs on the path; its plane is not used.
    Sweep {
        sketch: FeatureId,
        points: Vec<V3>,
        bend: Dim,
        x_hint: V3,
        combine: Combine,
    },
    /// Through sketches of one region each.
    Loft {
        sketches: Vec<FeatureId>,
        smooth: bool,
        combine: Combine,
    },
    /// Along a helix or a spline. The sketch's origin runs on it; its plane is
    /// not used.
    Along {
        sketch: FeatureId,
        along: Along,
        combine: Combine,
    },
    /// A wall from an open line of a sketch to the solid, as thick as
    /// `thickness` and halfway on either side of the sketch's plane. It fills
    /// what is between the line and the solid to the left of the way the line
    /// was drawn, or to the right if `flipped`.
    Rib {
        sketch: FeatureId,
        thickness: Dim,
        flipped: bool,
    },
    /// A solid made elsewhere.
    Solid {
        body: Box<Body>,
        combine: Combine,
    },
    /// `to` is the radius at the other end of each edge, where it varies.
    Fillet {
        edges: Vec<EdgeRef>,
        radius: Dim,
        to: Option<Dim>,
    },
    Chamfer {
        edges: Vec<EdgeRef>,
        distance: Dim,
    },
    Shell {
        open: Vec<FaceRef>,
        thickness: Dim,
    },
    Draft {
        faces: Vec<FaceRef>,
        neutral: Frame,
        angle: Dim,
    },
    MoveFaces {
        faces: Vec<FaceRef>,
        distance: Dim,
    },
    /// What features before it added and cut, again elsewhere. None is the
    /// whole solid. A round or bevel of one size among them is put on each
    /// copy of its edges, where the feature whose faces those edges are
    /// between is among them too; other changes to faces are repeated with
    /// the whole solid only. A pattern among the features stands for its
    /// copies, without what they are copies of or the rounds on them.
    Pattern {
        features: Vec<FeatureId>,
        layout: Layout,
    },
    /// As [`Feature::Pattern`], mirrored in a plane.
    Mirror {
        features: Vec<FeatureId>,
        across: On,
    },
    /// Holes at points of a sketch; none given is every point that is on no
    /// curve. The sketch may be of points alone.
    Hole {
        sketch: FeatureId,
        points: Vec<PointId>,
        hole: Hole,
    },
    /// Threads on round faces: a rod of the thread's own diameter, or a hole
    /// drilled for it. Each starts at an open end of its face, the other one
    /// if `flipped`. [`Hole::tapped`] drills and threads at once.
    Thread {
        faces: Vec<FaceRef>,
        thread: Thread,
        flipped: bool,
    },
    /// Walls bent up along edges of a sheet.
    Flange(Flange),
    /// Shapes pressed out of a sheet, as thick as it is: dimples, beads and
    /// louvres. The sketch is on the sheet's face; `height` is above it, or
    /// under the sheet where it is less than 0. `draft` is how far the walls
    /// lean in, more than 0. Sides on the straight curves `open` are cut
    /// free, as a louvre's front is. [`Part::unfold`] marks them.
    Form {
        sketch: FeatureId,
        height: Dim,
        draft: Dim,
        open: Vec<CurveId>,
    },
}

impl Feature {
    /// Raises a sketch by `height` and adds it.
    pub fn extrude(sketch: FeatureId, height: impl Into<Dim>) -> Feature {
        Feature::Extrude {
            sketch,
            from: 0.0.into(),
            to: height.into(),
            draft: 0.0.into(),
            combine: Combine::Add,
        }
    }

    /// Cuts a sketch out, from `from` to `to` along its normal.
    pub fn cut(sketch: FeatureId, from: impl Into<Dim>, to: impl Into<Dim>) -> Feature {
        Feature::Extrude {
            sketch,
            from: from.into(),
            to: to.into(),
            draft: 0.0.into(),
            combine: Combine::Cut,
        }
    }

    /// Carries a sketch along a helix or a spline and adds it.
    pub fn along(sketch: FeatureId, along: Along) -> Feature {
        Feature::Along {
            sketch,
            along,
            combine: Combine::Add,
        }
    }

    pub fn rib(sketch: FeatureId, thickness: impl Into<Dim>) -> Feature {
        Feature::Rib {
            sketch,
            thickness: thickness.into(),
            flipped: false,
        }
    }

    pub fn sketch(sketch: Sketch, on: Frame) -> Feature {
        Feature::Sketch {
            sketch,
            on: On::Frame(on),
        }
    }

    pub fn fillet(edges: Vec<EdgeRef>, radius: impl Into<Dim>) -> Feature {
        Feature::Fillet {
            edges,
            radius: radius.into(),
            to: None,
        }
    }

    pub fn pattern(features: Vec<FeatureId>, layout: Layout) -> Feature {
        Feature::Pattern { features, layout }
    }

    pub fn mirror(features: Vec<FeatureId>, across: Frame) -> Feature {
        Feature::Mirror {
            features,
            across: On::Frame(across),
        }
    }

    /// Holes at every point of a sketch that is on no curve.
    pub fn hole(sketch: FeatureId, hole: Hole) -> Feature {
        Feature::Hole {
            sketch,
            points: Vec::new(),
            hole,
        }
    }

    pub fn thread(faces: Vec<FaceRef>, thread: Thread) -> Feature {
        Feature::Thread {
            faces,
            thread,
            flipped: false,
        }
    }

    /// A closed shape pressed out of a sheet.
    pub fn form(sketch: FeatureId, height: impl Into<Dim>, draft: impl Into<Dim>) -> Feature {
        Feature::Form {
            sketch,
            height: height.into(),
            draft: draft.into(),
            open: Vec::new(),
        }
    }

    fn dims(&self) -> Vec<&Dim> {
        match self {
            Feature::Sketch { sketch, on } => {
                let mut d: Vec<&Dim> = sketch.constraints().filter_map(|c| c.1.dim()).collect();
                if let On::Face { offset, .. } = on {
                    d.push(offset);
                }
                d
            }
            Feature::Extrude {
                from, to, draft, ..
            } => vec![from, to, draft],
            Feature::Revolve { angle, .. } => vec![angle],
            Feature::Sweep { bend, .. } => vec![bend],
            Feature::Along { along, .. } => along.dims(),
            Feature::Rib { thickness, .. } => vec![thickness],
            Feature::Loft { .. } | Feature::Solid { .. } => vec![],
            Feature::Fillet { radius, to, .. } => {
                std::iter::once(radius).chain(to.as_ref()).collect()
            }
            Feature::Chamfer { distance, .. } | Feature::MoveFaces { distance, .. } => {
                vec![distance]
            }
            Feature::Shell { thickness, .. } => vec![thickness],
            Feature::Draft { angle, .. } => vec![angle],
            Feature::Pattern { layout, .. } => layout.dims(),
            Feature::Mirror { across, .. } => match across {
                On::Frame(_) => vec![],
                On::Face { offset, .. } => vec![offset],
            },
            Feature::Hole { hole, .. } => hole.dims(),
            Feature::Thread { thread, .. } => thread.dims(),
            Feature::Flange(f) => f.dims(),
            Feature::Form { height, draft, .. } => vec![height, draft],
        }
    }
}

/// A solid whose faces know their names.
#[derive(Debug, Clone)]
pub struct Part {
    pub body: Body,
    /// One for each of [`Body::faces`].
    pub names: Vec<FaceName>,
    /// The threads on it, marked or cut.
    pub threads: Vec<Threaded>,
}

impl Part {
    fn bounds(&self) -> (V3, V3) {
        let mut b = ([f64::MAX; 3], [f64::MIN; 3]);
        for p in self.body.vertices() {
            for k in 0..3 {
                b.0[k] = b.0[k].min(p[k]);
                b.1[k] = b.1[k].max(p[k]);
            }
        }
        b
    }

    /// A point as shares of the bounding box.
    fn share(&self, p: V3) -> V3 {
        let (lo, hi) = self.bounds();
        [0, 1, 2].map(|k| {
            let size = hi[k] - lo[k];
            if size > 0.0 {
                (p[k] - lo[k]) / size
            } else {
                0.5
            }
        })
    }

    fn edge_middle(&self, edge: usize) -> V3 {
        let v = &self.body.edges()[edge].vertices;
        let at = |i: usize| self.body.vertices()[v[i]];
        let e = &self.body.edges()[edge];
        if e.closed || v.len() > 2 {
            let n = v.len() - e.closed as usize;
            let sum = (0..n).fold([0.0; 3], |a, i| v3::add(a, at(i)));
            v3::scale(sum, 1.0 / n as f64)
        } else {
            v3::scale(v3::add(at(0), at(v.len() - 1)), 0.5)
        }
    }

    fn face_middle(&self, face: usize) -> V3 {
        let edges = &self.body.faces()[face].edges;
        if edges.is_empty() {
            let (lo, hi) = self.bounds();
            return v3::scale(v3::add(lo, hi), 0.5);
        }
        let sum = edges
            .iter()
            .fold([0.0; 3], |a, &e| v3::add(a, self.edge_middle(e)));
        v3::scale(sum, 1.0 / edges.len() as f64)
    }

    /// A lasting name for a face picked by number.
    pub fn face_ref(&self, face: usize) -> Option<FaceRef> {
        let name = self.names.get(face)?.clone();
        let alone = self.names.iter().filter(|n| **n == name).count() == 1;
        Some(FaceRef {
            near: (!alone).then(|| self.share(self.face_middle(face))),
            name,
        })
    }

    /// A lasting name for an edge picked by number.
    pub fn edge_ref(&self, edge: usize) -> Option<EdgeRef> {
        self.body.edges().get(edge)?;
        let mut names: Vec<FaceName> = Vec::new();
        for (f, face) in self.body.faces().iter().enumerate() {
            let times = face.edges.iter().filter(|&&e| e == edge).count();
            names.extend((0..times).map(|_| self.names[f].clone()));
        }
        let mut faces: [FaceName; 2] = names.try_into().ok()?;
        faces.sort();
        let mut r = EdgeRef { faces, near: None };
        if self.edges_of(&r).len() > 1 {
            r.near = Some(self.share(self.edge_middle(edge)));
        }
        Some(r)
    }

    fn nearest(&self, all: Vec<usize>, near: Option<V3>, at: impl Fn(usize) -> V3) -> Vec<usize> {
        let Some(p) = near else { return all };
        let off = |i: usize| v3::dist(self.share(at(i)), p);
        all.into_iter()
            .min_by(|&a, &b| off(a).total_cmp(&off(b)))
            .into_iter()
            .collect()
    }

    /// The faces a reference means now.
    pub fn faces_of(&self, r: &FaceRef) -> Vec<usize> {
        let all = (0..self.names.len())
            .filter(|&f| self.names[f] == r.name)
            .collect();
        self.nearest(all, r.near, |f| self.face_middle(f))
    }

    /// The edges a reference means now.
    pub fn edges_of(&self, r: &EdgeRef) -> Vec<usize> {
        let of = edge_faces(&self.body);
        let all = (0..of.len())
            .filter(|&e| {
                let &[a, b] = of[e].as_slice() else {
                    return false;
                };
                let (a, b) = (&self.names[a], &self.names[b]);
                (*a == r.faces[0] && *b == r.faces[1]) || (*a == r.faces[1] && *b == r.faces[0])
            })
            .collect();
        self.nearest(all, r.near, |e| self.edge_middle(e))
    }

    fn faces(&self, refs: &[FaceRef]) -> Result<Vec<usize>, CadError> {
        let mut out = Vec::new();
        for r in refs {
            let found = self.faces_of(r);
            if found.is_empty() {
                return Err(CadError(format!("the face {:?} is gone", r.name)));
            }
            out.extend(found);
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    fn edges(&self, refs: &[EdgeRef]) -> Result<Vec<usize>, CadError> {
        if refs.is_empty() {
            return Err(CadError("no edges are chosen".into()));
        }
        let mut out = Vec::new();
        for r in refs {
            let found = self.edges_of(r);
            if found.is_empty() {
                return Err(CadError(format!(
                    "the edge between {:?} and {:?} is gone",
                    r.faces[0], r.faces[1]
                )));
            }
            out.extend(found);
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// Whether most of a face's outline is on this face of ours.
    fn covers(&self, face: usize, outline: &[V3]) -> usize {
        let f = &self.body.faces()[face];
        let s = &self.body.surfaces()[f.surface];
        let period = s.period();
        let loops = self.body.face_loops(face);
        outline
            .iter()
            .filter(|p| {
                let Some((u, v)) = s.invert(**p) else {
                    return false;
                };
                match Footprint::of(&loops, f.u_range, f.v_range) {
                    Footprint::Rings(l) => {
                        let inside = |l: &crate::brep::TrimLoop| l.contains([u, v], period);
                        l.iter().any(|l| l.is_outer() && inside(l))
                            && !l.iter().any(|l| l.is_hole() && inside(l))
                    }
                    Footprint::Rectangle { v: (lo, hi), .. } => v >= lo && v <= hi,
                }
            })
            .count()
    }
}

/// A solid made elsewhere, each of its faces by its number.
impl From<Body> for Part {
    fn from(body: Body) -> Part {
        let name = |i| FaceName {
            feature: FeatureId(0),
            part: FacePart::Given(i),
        };
        Part {
            names: (0..body.faces().len()).map(name).collect(),
            body,
            threads: Vec::new(),
        }
    }
}

/// Why a history did not rebuild.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryError {
    pub feature: FeatureId,
    /// The name the feature was given.
    pub name: String,
    pub message: String,
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.name, self.message)
    }
}
impl std::error::Error for HistoryError {}

#[derive(Debug, Clone)]
pub(super) struct Item {
    pub(super) id: FeatureId,
    pub(super) name: String,
    pub(super) feature: Feature,
    pub(super) suppressed: bool,
    /// Goes up whenever the feature may have been edited.
    pub(super) revision: u64,
}

/// A step's result, and what it was worked out from.
#[derive(Debug, Clone)]
struct Done {
    id: FeatureId,
    revision: u64,
    suppressed: bool,
    values: Vec<f64>,
    part: Option<std::sync::Arc<Part>>,
    /// Regions and their plane, from a sketch.
    outlines: Option<(Vec<Profile>, Frame)>,
    /// A sketch's points, and whether each is on its own, of no curve.
    points: BTreeMap<u64, ([f64; 2], bool)>,
    /// The line of a sketch that a rib is made from.
    open: Vec<Segment>,
    /// The solids it added or took away, for others to repeat.
    made: Vec<(Part, Combine)>,
}

/// The features that make a part, in order.
///
/// Dimensions are numbers or expressions over [`Params`].
/// [`rebuild`](Self::rebuild) works the part out, starting from the first
/// feature that is not as it was. Features find the faces and edges they work
/// on by name, so an early dimension can change and a later fillet still land
/// on its edge.
///
/// ```
/// use threers::cad::{Feature, Frame, History, Sketch};
/// use threers::Params;
///
/// let mut s = Sketch::new();
/// let (p, l) = s.polygon(&[[0.0, 0.0], [3.0, 0.0], [3.0, 2.0], [0.0, 2.0]]);
/// s.fix(p[0], [0.0, 0.0]);
/// s.horizontal(l[0]);
/// s.vertical(l[1]);
/// s.horizontal(l[2]);
/// s.vertical(l[3]);
/// s.length(l[0], "width");
/// s.length(l[1], 2.0);
///
/// let mut params = Params::new();
/// params.set("width", 3.0)?;
/// params.update(0.0)?;
///
/// let mut part = History::new(1e-3);
/// let outline = part.add("outline", Feature::sketch(s, Frame::XY));
/// part.add("block", Feature::extrude(outline, 1.0));
/// let block = part.rebuild(&params)?;
/// let edge = block.edge_ref(0).unwrap();
/// part.add("round", Feature::fillet(vec![edge], 0.2));
/// assert_eq!(part.rebuild(&params)?.body.faces().len(), 7);
///
/// // Wider; the round is still on its edge.
/// params.set("width", 5.0)?;
/// params.update(0.0)?;
/// assert_eq!(part.rebuild(&params)?.body.faces().len(), 7);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct History {
    pub(super) items: Vec<Item>,
    done: Vec<Done>,
    pub(super) next: u64,
    pub(super) revision: u64,
    pub(super) tolerance: f64,
}

impl History {
    /// `tolerance` is how closely edges' points follow curved faces.
    pub fn new(tolerance: f64) -> History {
        History {
            items: Vec::new(),
            done: Vec::new(),
            next: 0,
            revision: 0,
            tolerance,
        }
    }

    fn touch(&mut self) -> u64 {
        self.revision += 1;
        self.revision
    }

    /// Puts a feature at the end.
    pub fn add(&mut self, name: &str, feature: Feature) -> FeatureId {
        self.insert(self.items.len(), name, feature)
    }

    /// Puts a feature before the one now at `at`.
    pub fn insert(&mut self, at: usize, name: &str, feature: Feature) -> FeatureId {
        let id = FeatureId(self.next);
        self.next += 1;
        let revision = self.touch();
        self.items.insert(
            at.min(self.items.len()),
            Item {
                id,
                name: name.into(),
                feature,
                suppressed: false,
                revision,
            },
        );
        id
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The features in order, with their names.
    pub fn features(&self) -> impl Iterator<Item = (FeatureId, &str, &Feature)> {
        self.items
            .iter()
            .map(|i| (i.id, i.name.as_str(), &i.feature))
    }

    pub fn position(&self, id: FeatureId) -> Option<usize> {
        self.items.iter().position(|i| i.id == id)
    }

    pub fn feature(&self, id: FeatureId) -> Option<&Feature> {
        self.items.iter().find(|i| i.id == id).map(|i| &i.feature)
    }

    /// A feature to change; the part follows at the next rebuild.
    pub fn edit(&mut self, id: FeatureId) -> Option<&mut Feature> {
        let revision = self.touch();
        let item = self.items.iter_mut().find(|i| i.id == id)?;
        item.revision = revision;
        if let Feature::Sketch { sketch, .. } = &mut item.feature {
            sketch.set_site((self.next >> SITE) as u32);
        }
        Some(&mut item.feature)
    }

    pub fn remove(&mut self, id: FeatureId) -> Option<Feature> {
        let at = self.position(id)?;
        Some(self.items.remove(at).feature)
    }

    /// Moves a feature to be the one at `to`.
    pub fn reorder(&mut self, id: FeatureId, to: usize) -> bool {
        let Some(at) = self.position(id) else {
            return false;
        };
        let item = self.items.remove(at);
        self.items.insert(to.min(self.items.len()), item);
        true
    }

    /// Leaves a feature out without losing it.
    pub fn suppress(&mut self, id: FeatureId, yes: bool) -> bool {
        match self.items.iter_mut().find(|i| i.id == id) {
            Some(i) => {
                i.suppressed = yes;
                true
            }
            None => false,
        }
    }

    /// Whether a feature is left out; `None` if there is none.
    pub fn is_suppressed(&self, id: FeatureId) -> Option<bool> {
        self.items.iter().find(|i| i.id == id).map(|i| i.suppressed)
    }

    /// The part as it was after a feature at the last rebuild: what that
    /// feature's own successors pick their faces and edges from.
    pub fn after(&self, id: FeatureId) -> Option<&Part> {
        self.done.iter().find(|d| d.id == id)?.part.as_deref()
    }

    /// Works the part out with `params` as they were last updated.
    ///
    /// Where a feature fails, the error says which and why; the features
    /// before it are done, and are not done again.
    pub fn rebuild(&mut self, params: &Params) -> Result<&Part, HistoryError> {
        let mut same = true;
        let mut part: Option<std::sync::Arc<Part>> = None;
        for i in 0..self.items.len() {
            let item = &self.items[i];
            let fail = |message: String| HistoryError {
                feature: item.id,
                name: item.name.clone(),
                message,
            };
            let values = if item.suppressed {
                Vec::new()
            } else {
                item.feature
                    .dims()
                    .iter()
                    .map(|d| d.value(params))
                    .collect::<Result<Vec<f64>, _>>()
                    .map_err(fail)
                    .inspect_err(|_| self.done.truncate(i))?
            };
            same &= self.done.get(i).is_some_and(|d| {
                d.id == item.id
                    && d.revision == item.revision
                    && d.suppressed == item.suppressed
                    && d.values == values
            });
            if !same {
                self.done.truncate(i);
                let mut done = Done {
                    id: item.id,
                    revision: item.revision,
                    suppressed: item.suppressed,
                    values,
                    part: part.clone(),
                    outlines: None,
                    points: BTreeMap::new(),
                    open: Vec::new(),
                    made: Vec::new(),
                };
                if !item.suppressed {
                    self.step(item, params, &mut done).map_err(|e| fail(e.0))?;
                }
                self.done.push(done);
            }
            part = self.done[i].part.clone();
        }
        self.done.truncate(self.items.len());
        let last = self.items.last();
        match self.done.last().and_then(|d| d.part.as_deref()) {
            Some(p) => Ok(p),
            None => Err(HistoryError {
                feature: last.map_or(FeatureId(0), |i| i.id),
                name: last.map_or(String::new(), |i| i.name.clone()),
                message: "there is no solid yet".into(),
            }),
        }
    }

    fn step(&self, item: &Item, params: &Params, done: &mut Done) -> Result<(), CadError> {
        let id = item.id;
        let tolerance = self.tolerance;
        let v = done.values.clone();
        let before = done.part.take();
        let whole = || {
            before
                .as_deref()
                .ok_or_else(|| CadError("there is no solid yet to work on".into()))
        };
        let mut made: Vec<(Part, Combine)> = Vec::new();
        let part = match &item.feature {
            Feature::Sketch { sketch, on } => {
                let frame = match on {
                    On::Frame(f) => *f,
                    On::Face { face, .. } => on_face(whole()?, face, v[v.len() - 1])?,
                };
                // From the drawing each time, so that the part depends on its
                // features and dimensions and not on how they got there.
                let mut sketch = sketch.clone();
                sketch.solve(params).map_err(|e| CadError(e.to_string()))?;
                // One of points alone has no outline, and is for holes.
                let bare = sketch.curves().all(|(c, _)| sketch.is_construction(c));
                // A rib's is open, and only a rib's may be.
                let rib =
                    |i: &Item| matches!(&i.feature, Feature::Rib { sketch, .. } if *sketch == id);
                let rib = self.items.iter().any(rib);
                if rib {
                    done.open = sketch.chain().map_err(CadError)?;
                }
                let profiles = match bare || rib {
                    true if sketch.point_count() > 0 => Vec::new(),
                    _ => sketch.profiles().map_err(|e| CadError(e.to_string()))?,
                };
                done.points = sketch.points().map(|(i, p)| (i.0, (p, true))).collect();
                for (_, c) in sketch.curves() {
                    let of = match c {
                        SketchCurve::Line { from, to } => [from, to, to],
                        SketchCurve::Circle { center, .. } => [center; 3],
                        SketchCurve::Arc { center, from, to } => [center, from, to],
                    };
                    of.iter().for_each(|p| {
                        done.points.entry(p.0).and_modify(|p| p.1 = false);
                    });
                }
                done.outlines = Some((profiles, frame));
                done.part = before;
                return Ok(());
            }
            Feature::Extrude {
                sketch, combine, ..
            } => {
                let (profiles, frame) = self.outlines(*sketch)?;
                let built = profiles
                    .iter()
                    .map(|p| build::extrude(p, frame, v[0], v[1], v[2], tolerance))
                    .collect::<Result<Vec<_>, _>>()?;
                let new = gather(built, id)?;
                made.push((new.clone(), *combine));
                self.combine(before.as_deref(), new, *combine)?
            }
            Feature::Revolve {
                sketch,
                about,
                along,
                combine,
                ..
            } => {
                let (profiles, frame) = self.outlines(*sketch)?;
                let built = profiles
                    .iter()
                    .map(|p| build::revolve(p, frame, *about, *along, v[0], tolerance))
                    .collect::<Result<Vec<_>, _>>()?;
                let new = gather(built, id)?;
                made.push((new.clone(), *combine));
                self.combine(before.as_deref(), new, *combine)?
            }
            Feature::Sweep {
                sketch,
                points,
                x_hint,
                combine,
                ..
            } => {
                let (profiles, _) = self.outlines(*sketch)?;
                let path = Path::bent(points, v[0])?;
                let built = profiles
                    .iter()
                    .map(|p| build::sweep(p, &path, *x_hint, tolerance))
                    .collect::<Result<Vec<_>, _>>()?;
                let new = gather(built, id)?;
                made.push((new.clone(), *combine));
                self.combine(before.as_deref(), new, *combine)?
            }
            Feature::Loft {
                sketches,
                smooth,
                combine,
            } => {
                let mut sections = Vec::new();
                for s in sketches {
                    let (profiles, frame) = self.outlines(*s)?;
                    let [one] = profiles.as_slice() else {
                        return Err(CadError("a loft's sketches have one region each".into()));
                    };
                    sections.push((one.clone(), *frame));
                }
                let built = build::loft(&sections, *smooth, tolerance)?;
                let new = gather(vec![built], id)?;
                made.push((new.clone(), *combine));
                self.combine(before.as_deref(), new, *combine)?
            }
            Feature::Along {
                sketch,
                along,
                combine,
            } => {
                let (profiles, _) = self.outlines(*sketch)?;
                let built = profiles
                    .iter()
                    .map(|p| carry_along(p, along, &v, tolerance))
                    .collect::<Result<Vec<_>, _>>()?;
                let new = gather(built, id)?;
                made.push((new.clone(), *combine));
                self.combine(before.as_deref(), new, *combine)?
            }
            Feature::Rib {
                sketch, flipped, ..
            } => {
                let part = whole()?;
                let (_, frame) = self.drawn(*sketch)?;
                let line = self.done.iter().find(|d| d.id == *sketch);
                let line = line.map_or(&[][..], |d| &d.open);
                let slab = rib::slab(part, line, frame, v[0], *flipped, tolerance)?;
                let slab = gather(vec![slab], id)?;
                // What of it the solid closes off.
                let left = self.combine(Some(&slab), part.clone(), Combine::Cut)?;
                let new = rib::closed_off(&left, id, tolerance)?;
                made.extend(new.iter().map(|p| (p.clone(), Combine::Add)));
                self.combine_all(Some(part), new, Combine::Add)?
            }
            Feature::Solid { body, combine } => {
                let names = (0..body.faces().len())
                    .map(|i| FaceName {
                        feature: id,
                        part: FacePart::Given(i),
                    })
                    .collect();
                let part = Part {
                    body: (**body).clone(),
                    names,
                    threads: Vec::new(),
                };
                made.push((part.clone(), *combine));
                self.combine(before.as_deref(), part, *combine)?
            }
            Feature::Fillet { edges, to, .. } => {
                let part = whole()?;
                let chosen = part.edges(edges)?;
                match to {
                    None => {
                        let body = rounded(&part.body, &chosen, v[0], tolerance)?;
                        renamed(part, &chosen, body, id, tolerance)
                    }
                    Some(_) => {
                        // One at a time, each found again by name.
                        let mut now = part.clone();
                        for r in edges {
                            for e in part.edges(std::slice::from_ref(r))? {
                                let r = part
                                    .edge_ref(e)
                                    .ok_or_else(|| CadError("an edge has no faces".into()))?;
                                let [e] = now.edges_of(&r)[..] else {
                                    return Err(CadError("a round used up another's edge".into()));
                                };
                                let body =
                                    reshape::fillet_varying(&now.body, e, v[0], v[1], tolerance)?;
                                now = renamed(&now, &[e], body, id, tolerance);
                            }
                        }
                        now
                    }
                }
            }
            Feature::Chamfer { edges, .. } => {
                let part = whole()?;
                let chosen = part.edges(edges)?;
                let body = part
                    .body
                    .chamfer(&chosen, v[0], tolerance)
                    .map_err(|e| CadError(format!("the bevel does not fit: {e:?}")))?;
                renamed(part, &chosen, body, id, tolerance)
            }
            Feature::Shell { open, .. } => {
                let part = whole()?;
                let (body, walls) =
                    reshape::shell(&part.body, &part.faces(open)?, v[0], tolerance)?;
                let names = walls
                    .iter()
                    .map(|w| {
                        let name = part.names[w.face].clone();
                        if !w.inner {
                            return name;
                        }
                        FaceName {
                            feature: id,
                            part: FacePart::Inside(Box::new(name)),
                        }
                    })
                    .collect();
                Part {
                    body,
                    names,
                    threads: part.threads.clone(),
                }
            }
            Feature::Draft { faces, neutral, .. } => {
                let part = whole()?;
                let body =
                    reshape::draft(&part.body, &part.faces(faces)?, neutral, v[0], tolerance)?;
                Part {
                    body,
                    names: part.names.clone(),
                    threads: part.threads.clone(),
                }
            }
            Feature::MoveFaces { faces, .. } => {
                let part = whole()?;
                let by: Vec<(usize, f64)> =
                    part.faces(faces)?.into_iter().map(|f| (f, v[0])).collect();
                Part {
                    body: reshape::move_faces(&part.body, &by, tolerance)?,
                    names: part.names.clone(),
                    threads: part.threads.clone(),
                }
            }
            Feature::Pattern { features, layout } => {
                let places = layout.places(&v)?;
                self.repeat(before.as_deref(), features, &places, id, &mut made)?
            }
            Feature::Mirror { features, across } => {
                let plane = match across {
                    On::Frame(f) => *f,
                    On::Face { face, .. } => on_face(whole()?, face, v[0])?,
                };
                let places = [([1, 0, 0], Rigid::mirror(&plane)?)];
                self.repeat(before.as_deref(), features, &places, id, &mut made)?
            }
            Feature::Hole {
                sketch,
                points,
                hole,
            } => {
                let part = whole()?;
                let (_, frame) = self.drawn(*sketch)?;
                let drawn = self.done.iter().find(|d| d.id == *sketch);
                let none = BTreeMap::new();
                let drawn = drawn.map_or(&none, |d| &d.points);
                let at: Vec<u64> = if points.is_empty() {
                    drawn.iter().filter(|p| p.1 .1).map(|p| *p.0).collect()
                } else {
                    points.iter().map(|p| p.0).collect()
                };
                if at.is_empty() {
                    return Err(CadError("the sketch has no points to drill at".into()));
                }
                let (lo, hi) = repeat::extent(&part.body, tolerance);
                let size = v3::norm(v3::sub(hi, lo));
                let mut drills = Vec::new();
                for &i in &at {
                    let &(p, _) = drawn
                        .get(&i)
                        .ok_or_else(|| CadError(format!("the sketch has no point {i}")))?;
                    let p = frame.point(p);
                    // To the furthest corner of the box, and some.
                    let far = (0..8)
                        .map(|c| [0, 1, 2].map(|k| if c >> k & 1 == 0 { lo[k] } else { hi[k] }))
                        .map(|c| v3::dot(v3::sub(p, c), frame.normal()))
                        .fold(0.0, f64::max);
                    let through = far + 0.1 * size;
                    let (body, faces) = hole.drill(p, frame, &v, through, tolerance)?;
                    let name = |face| FaceName {
                        feature: id,
                        part: FacePart::Hole {
                            point: PointId(i),
                            face,
                        },
                    };
                    let names = faces.into_iter().map(name).collect();
                    drills.push(Part {
                        body,
                        names,
                        threads: Vec::new(),
                    });
                }
                let mut cut = drills.clone();
                let mut part = self.combine_all(Some(part), drills, Combine::Cut)?;
                for &i in &at {
                    let of = |n: &FaceName| matches!(&n.part, FacePart::Hole { point, .. } if point.0 == i);
                    if !part.names.iter().any(|n| n.feature == id && of(n)) {
                        return Err(CadError(format!("the hole at point {i} misses the solid")));
                    }
                }
                if let Some(thread) = &hole.thread {
                    let v = &v[v.len() - thread.dims().len()..];
                    let mut tools = Vec::new();
                    for (k, &i) in at.iter().enumerate() {
                        let wall = |n: &FaceName| {
                            n.feature == id
                                && matches!(&n.part, FacePart::Hole { point, face: HoleFace::Wall } if point.0 == i)
                        };
                        let walls = (0..part.names.len()).filter(|&f| wall(&part.names[f]));
                        let start = Some(frame.point(drawn[&i].0));
                        for f in walls.collect::<Vec<_>>() {
                            let t = thread.on(&part, f, v, start, false)?;
                            if t.modelled {
                                tools.push(t.groove(&part, id, tolerance)?);
                            }
                            cut[k].threads.push(t.clone());
                            part.threads.push(t);
                        }
                    }
                    if !tools.is_empty() {
                        cut.extend(tools.iter().cloned());
                        part = self.combine_all(Some(&part), tools, Combine::Cut)?;
                    }
                }
                made.extend(cut.into_iter().map(|d| (d, Combine::Cut)));
                part
            }
            Feature::Form { sketch, open, .. } => {
                let part = whole()?;
                let (profiles, frame) = self.outlines(*sketch)?;
                let gone = open.iter().find(|c| {
                    let mut all = profiles.iter().flat_map(|p| &p.outer);
                    !all.any(|s| s.curve == **c)
                });
                if let Some(c) = gone {
                    return Err(CadError(format!("the sketch has no side {} to open", c.0)));
                }
                let mut shapes = Vec::new();
                for p in profiles {
                    let own = open.iter().copied();
                    let own = own.filter(|c| p.outer.iter().any(|s| s.curve == *c));
                    let own: Vec<CurveId> = own.collect();
                    shapes.push(form::form(part, p, frame, v[0], v[1], &own, id, tolerance)?);
                }
                let out: Vec<Part> = shapes.iter().map(|s| s.out.clone()).collect();
                made.extend(out.iter().map(|o| (o.clone(), Combine::Add)));
                let mut part = self.combine_all(Some(part), out, Combine::Add)?;
                let hollows: Vec<Part> = shapes.into_iter().flat_map(|s| s.hollows).collect();
                made.extend(hollows.iter().map(|h| (h.clone(), Combine::Cut)));
                for h in hollows {
                    part = self.combine(Some(&part), h, Combine::Cut)?;
                }
                part
            }
            Feature::Flange(f) => {
                let mut part = std::borrow::Cow::Borrowed(whole()?);
                let edges = part.edges(&f.edges)?;
                let bent = bend::walls(f, &part.body, &edges, &v, tolerance)?;
                // Each by which edge it is on.
                let on = |built: Built, piece: usize| -> Result<Part, CadError> {
                    let mut p = gather(vec![built], id)?;
                    for n in &mut p.names {
                        if let FacePart::Side { piece: k, .. } = &mut n.part {
                            *k = piece;
                        }
                    }
                    Ok(p)
                };
                let slots = bent.slots.into_iter().enumerate();
                let slots: Vec<Part> = slots.map(|(i, s)| on(s, i)).collect::<Result<_, _>>()?;
                if !slots.is_empty() {
                    made.extend(slots.iter().map(|s| (s.clone(), Combine::Cut)));
                    part = std::borrow::Cow::Owned(self.combine_all(
                        Some(&part),
                        slots,
                        Combine::Cut,
                    )?);
                }
                let mut walls = Vec::new();
                for (i, w) in bent.walls.into_iter().enumerate() {
                    for built in w {
                        walls.push(on(built, i)?);
                    }
                }
                made.extend(walls.iter().map(|w| (w.clone(), Combine::Add)));
                self.combine_all(Some(&part), walls, Combine::Add)?
            }
            Feature::Thread {
                faces,
                thread,
                flipped,
            } => {
                let mut part = whole()?.clone();
                let mut tools = Vec::new();
                for f in part.faces(faces)? {
                    let t = thread.on(&part, f, &v, None, *flipped)?;
                    if part.threads.iter().any(|o| o.face == t.face) {
                        return Err(CadError("the face has a thread already".into()));
                    }
                    if t.modelled {
                        tools.push(t.groove(&part, id, tolerance)?);
                    }
                    part.threads.push(t);
                }
                if tools.is_empty() {
                    part
                } else {
                    made.extend(tools.iter().map(|t| (t.clone(), Combine::Cut)));
                    self.combine_all(Some(&part), tools, Combine::Cut)?
                }
            }
        };
        let mut part = part;
        part.settle_threads();
        done.made = made;
        done.part = Some(std::sync::Arc::new(part));
        Ok(())
    }

    /// An earlier sketch's regions and plane.
    fn outlines(&self, sketch: FeatureId) -> Result<&(Vec<Profile>, Frame), CadError> {
        let drawn = self.drawn(sketch)?;
        if drawn.0.is_empty() {
            return Err(CadError("its sketch has no closed outline".into()));
        }
        Ok(drawn)
    }

    fn drawn(&self, sketch: FeatureId) -> Result<&(Vec<Profile>, Frame), CadError> {
        self.done
            .iter()
            .find(|d| d.id == sketch)
            .and_then(|d| d.outlines.as_ref())
            .ok_or_else(|| {
                CadError("its sketch does not come before it, is left out, or is no sketch".into())
            })
    }

    /// What `features` added and took away, again at each of `places`; the
    /// whole solid if there are none.
    fn repeat(
        &self,
        before: Option<&Part>,
        features: &[FeatureId],
        places: &[([usize; 3], Rigid)],
        id: FeatureId,
        made: &mut Vec<(Part, Combine)>,
    ) -> Result<Part, CadError> {
        let before = before.ok_or_else(|| CadError("there is no solid yet to repeat".into()))?;
        let mut what: Vec<(&Part, Combine)> = Vec::new();
        // Rounds and bevels among them: the feature, its size, and the part
        // its edges were chosen on.
        let mut blends: Vec<(&Feature, f64, &Part)> = Vec::new();
        for f in features {
            if let Some(blend) = self.blend_to_repeat(*f) {
                blends.push(blend);
                continue;
            }
            let done = self.done.iter().find(|d| d.id == *f);
            let done = done.map_or(&[][..], |d| &d.made);
            if done.is_empty() {
                let name = self.items.iter().find(|i| i.id == *f);
                let name = name.map_or("a feature", |i| &i.name);
                return Err(CadError(format!(
                    "{name:?} cannot be repeated: it does not come before, is left out, or adds and cuts no solid of its own. The whole solid can be"
                )));
            }
            what.extend(done.iter().map(|(p, how)| (p, *how)));
        }
        if features.is_empty() {
            what.push((before, Combine::Add));
        }
        if what.is_empty() {
            return Err(CadError(
                "a round or bevel is repeated with the solid it is on: name that feature too"
                    .into(),
            ));
        }
        for (part, how) in what {
            for (at, place) in places {
                let copy = |of: &FaceName| FaceName {
                    feature: id,
                    part: FacePart::Copy {
                        of: Box::new(of.clone()),
                        at: *at,
                    },
                };
                let body = place.body(&part.body)?;
                let names = part.names.iter().map(copy).collect();
                let threads = part.threads.iter().map(|t| Threaded {
                    face: copy(&t.face),
                    from: place.point(t.from),
                    to: place.point(t.to),
                    left: t.left ^ (place.mirrors && t.modelled),
                    ..t.clone()
                });
                let threads = threads.collect();
                made.push((
                    Part {
                        body,
                        names,
                        threads,
                    },
                    how,
                ));
            }
        }
        let mut now = before.clone();
        for run in made.chunk_by(|a, b| a.1 == b.1) {
            let parts = run.iter().map(|m| m.0.clone()).collect();
            now = self.combine_all(Some(&now), parts, run[0].1)?;
        }
        for (feature, size, on) in blends {
            now = self.repeat_blend(now, feature, size, on, places, id)?;
        }
        Ok(now)
    }

    /// A round or bevel of one size that a pattern may repeat: the feature,
    /// its size at the last rebuild, and the part its edges were chosen on.
    fn blend_to_repeat(&self, f: FeatureId) -> Option<(&Feature, f64, &Part)> {
        let item = self.items.iter().find(|i| i.id == f && !i.suppressed)?;
        if !matches!(
            item.feature,
            Feature::Fillet { to: None, .. } | Feature::Chamfer { .. }
        ) {
            return None;
        }
        let at = self.done.iter().position(|d| d.id == f)?;
        let size = *self.done[at].values.first()?;
        let on = self.done[..at]
            .iter()
            .rev()
            .find_map(|d| d.part.as_deref())?;
        Some((&item.feature, size, on))
    }

    /// The same round or bevel on each copy of its edges: an edge between
    /// two faces is, at each place, the edge between their copies there —
    /// or, where only one of the two was copied, between that copy and the
    /// other face itself, as the foot of a copied boss is.
    fn repeat_blend(
        &self,
        now: Part,
        feature: &Feature,
        size: f64,
        on: &Part,
        places: &[([usize; 3], Rigid)],
        id: FeatureId,
    ) -> Result<Part, CadError> {
        let (refs, round) = match feature {
            Feature::Fillet { edges, .. } => (edges, true),
            Feature::Chamfer { edges, .. } => (edges, false),
            _ => return Ok(now),
        };
        let of = edge_faces(&now.body);
        let mut chosen: Vec<usize> = Vec::new();
        for e in on.edges(refs)? {
            let Some(r) = on.edge_ref(e) else { continue };
            let middle = on.edge_middle(e);
            for (at, place) in places {
                let copied = |n: &FaceName| {
                    let copy = FaceName {
                        feature: id,
                        part: FacePart::Copy {
                            of: Box::new(n.clone()),
                            at: *at,
                        },
                    };
                    if now.names.contains(&copy) {
                        copy
                    } else {
                        n.clone()
                    }
                };
                let names = [copied(&r.faces[0]), copied(&r.faces[1])];
                if names == r.faces {
                    return Err(CadError(
                        "a round or bevel is repeated with the solid it is on: neither face of its edge was copied".into(),
                    ));
                }
                // Of the edges between those two, the one where the copy of
                // this one's middle is.
                let there = place.point(middle);
                let found = (0..of.len())
                    .filter(|&e| {
                        let &[a, b] = of[e].as_slice() else {
                            return false;
                        };
                        let (a, b) = (&now.names[a], &now.names[b]);
                        (*a == names[0] && *b == names[1]) || (*a == names[1] && *b == names[0])
                    })
                    .min_by(|&a, &b| {
                        let off = |e: usize| v3::dist(now.edge_middle(e), there);
                        off(a).total_cmp(&off(b))
                    });
                match found {
                    Some(e) => chosen.push(e),
                    None => {
                        return Err(CadError(format!(
                            "the copy at {at:?} has no edge where the {} was",
                            if round { "round" } else { "bevel" }
                        )))
                    }
                }
            }
        }
        chosen.sort_unstable();
        chosen.dedup();
        let tolerance = self.tolerance;
        let body = if round {
            rounded(&now.body, &chosen, size, tolerance)?
        } else {
            now.body
                .chamfer(&chosen, size, tolerance)
                .map_err(|e| CadError(format!("the bevel does not fit: {e:?}")))?
        };
        Ok(renamed(&now, &chosen, body, id, tolerance))
    }

    /// Several at once where they are clear of one another, which is much
    /// quicker.
    fn combine_all(
        &self,
        before: Option<&Part>,
        parts: Vec<Part>,
        how: Combine,
    ) -> Result<Part, CadError> {
        let groups = match how {
            Combine::Intersect => parts.into_iter().map(|p| vec![p]).collect(),
            _ => repeat::apart(parts, self.tolerance),
        };
        let mut now = before.cloned();
        for g in groups {
            let one = g.len() == 1;
            now = Some(match self.combine(now.as_ref(), join(g.clone()), how) {
                Err(_) if !one => {
                    let mut each = now;
                    for p in g {
                        each = Some(self.combine(each.as_ref(), p, how)?);
                    }
                    each.ok_or_else(|| CadError("nothing is left".into()))?
                }
                done => done?,
            });
        }
        now.ok_or_else(|| CadError("there is no solid yet to work on".into()))
    }

    pub(super) fn combine(
        &self,
        before: Option<&Part>,
        new: Part,
        how: Combine,
    ) -> Result<Part, CadError> {
        let Some(old) = before else {
            return match how {
                Combine::Add => Ok(new),
                _ => Err(CadError("there is no solid yet to cut".into())),
            };
        };
        let op = match how {
            Combine::Add => BooleanOp::Union,
            Combine::Cut => BooleanOp::Difference,
            Combine::Intersect => BooleanOp::Intersection,
        };
        let body = old
            .body
            .boolean(&new.body, op, self.tolerance)
            .map_err(|e| CadError(format!("the solids do not combine: {e:?}")))?;
        if body.faces().is_empty() {
            return Err(CadError("nothing is left".into()));
        }
        let within = self.tolerance.max(1e-7 * size_of(body.vertices()));
        let names = (0..body.faces().len())
            .map(|f| {
                let face = &body.faces()[f];
                let s = &body.surfaces()[face.surface];
                let outline: Vec<V3> = face
                    .edges
                    .iter()
                    .flat_map(|&e| body.edges()[e].vertices.iter())
                    .map(|&v| body.vertices()[v])
                    .collect();
                let mut from: Vec<(&Part, usize)> = Vec::new();
                for p in [old, &new] {
                    for g in 0..p.names.len() {
                        let t = &p.body.surfaces()[p.body.faces()[g].surface];
                        if same_surface(s, t, within) {
                            from.push((p, g));
                        }
                    }
                }
                // Of several faces on one surface, the one it is most of; the
                // earlier where that is even.
                let best = match from.as_slice() {
                    [one] => Some(*one),
                    _ => from
                        .iter()
                        .copied()
                        .rev()
                        .max_by_key(|(p, g)| p.covers(*g, &outline)),
                };
                best.map(|(p, g)| p.names[g].clone())
                    .ok_or_else(|| CadError("a face came from nowhere".into()))
            })
            .collect::<Result<_, _>>()?;
        let mut threads = old.threads.clone();
        threads.extend(new.threads);
        Ok(Part {
            body,
            names,
            threads,
        })
    }
}

/// The plane of a sketch on a face.
fn on_face(part: &Part, face: &FaceRef, offset: f64) -> Result<Frame, CadError> {
    let f = part.faces(std::slice::from_ref(face))?[0];
    let face = &part.body.faces()[f];
    let Surface::Plane { origin, normal, .. } = part.body.surfaces()[face.surface] else {
        return Err(CadError("a sketch needs a flat face".into()));
    };
    let n = if face.flipped {
        v3::scale(normal, -1.0)
    } else {
        normal
    };
    let hint = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let foot = v3::scale(n, v3::dot(origin, n));
    Frame::facing(foot, n, hint)
        .map(|f| f.offset(offset))
        .ok_or_else(|| CadError("the face has no direction".into()))
}

/// Solids that do not touch, as one, their faces named after `id`.
fn gather(built: Vec<Built>, id: FeatureId) -> Result<Part, CadError> {
    let part = |b: Built| Part {
        body: b.body,
        threads: Vec::new(),
        names: b
            .faces
            .iter()
            .map(|s| FaceName {
                feature: id,
                part: match *s {
                    FaceSource::Start => FacePart::Start,
                    FaceSource::End => FacePart::End,
                    FaceSource::Side { curve, piece } => FacePart::Side { curve, piece },
                },
            })
            .collect(),
    };
    Ok(join(built.into_iter().map(part).collect()))
}

/// Solids that do not touch, as one.
fn join(parts: Vec<Part>) -> Part {
    let mut surfaces = Vec::new();
    let mut vertices = Vec::new();
    let mut edges = Vec::new();
    let mut faces = Vec::new();
    let mut names = Vec::new();
    let mut threads = Vec::new();
    // `usize::MAX` is none, and stays so.
    let on = |i: usize, by: usize| i.saturating_add(by);
    for p in parts {
        let (s0, v0, e0) = (surfaces.len(), vertices.len(), edges.len());
        surfaces.extend(p.body.surfaces().iter().cloned());
        vertices.extend(p.body.vertices());
        for e in p.body.edges() {
            let mut e = e.clone();
            e.surfaces = (on(e.surfaces.0, s0), on(e.surfaces.1, s0));
            e.vertices.iter_mut().for_each(|v| *v += v0);
            edges.push(e);
        }
        for f in p.body.faces() {
            let mut f = f.clone();
            f.surface += s0;
            f.edges.iter_mut().for_each(|e| *e += e0);
            for l in f.loops.iter_mut().flatten() {
                l.vertices.iter_mut().for_each(|v| *v = on(*v, v0));
            }
            faces.push(f);
        }
        names.extend(p.names);
        threads.extend(p.threads);
    }
    Part {
        body: Body::from_parts(surfaces, vertices, edges, faces),
        names,
        threads,
    }
}

/// Edges rounded exactly where they can be, and by a rolling ball where a face
/// is neither flat nor round.
fn rounded(body: &Body, edges: &[usize], radius: f64, tolerance: f64) -> Result<Body, CadError> {
    use crate::brep::BlendDeclined as No;
    let exact = match body.fillet(edges, radius, tolerance) {
        Ok(body) => return Ok(body),
        Err(e) => e,
    };
    let other = matches!(
        exact,
        No::UnsupportedEdge { .. } | No::UnsupportedVertex { .. } | No::TrimmedFace { .. }
    );
    let out = match body.roll(edges, radius, tolerance) {
        Ok(out) if other => out,
        Err(e) if other => return Err(CadError(format!("the round does not fit: {e}"))),
        _ => return Err(CadError(format!("the round does not fit: {exact:?}"))),
    };
    build::check_apart(&out, tolerance, "the round runs into the solid")?;
    Ok(out)
}

/// Names after edges were rounded or bevelled: the faces there were keep
/// theirs, and a new one is between the two its edge was between.
fn renamed(old: &Part, chosen: &[usize], body: Body, id: FeatureId, tolerance: f64) -> Part {
    let within = 1e-7 * size_of(body.vertices()).max(tolerance);
    let of = edge_faces(&old.body);
    let surface = |b: &Body, f: usize| b.surfaces()[b.faces()[f].surface].clone();
    let names = (0..body.faces().len())
        .map(|f| {
            let s = surface(&body, f);
            let is = |g: usize| same_surface(&s, &surface(&old.body, g), within);
            if f < old.names.len() && is(f) {
                return old.names[f].clone();
            }
            // Beside a new face are the two its edge joined, or, at a
            // corner, only other new ones.
            let beside: Vec<usize> = (0..body.faces().len())
                .filter(|&g| {
                    let shared = |e: &usize| body.faces()[f].edges.contains(e);
                    g != f && body.faces()[g].edges.iter().any(shared)
                })
                .filter_map(|g| {
                    let t = surface(&body, g);
                    (0..old.names.len()).find(|&h| {
                        (g == h || g >= old.names.len())
                            && same_surface(&t, &surface(&old.body, h), within)
                    })
                })
                .collect();
            let part = chosen
                .iter()
                .filter_map(|&e| match of[e][..] {
                    [a, b] if beside.contains(&a) && beside.contains(&b) => Some((a, b)),
                    _ => None,
                })
                .map(|(a, b)| {
                    let mut n = [old.names[a].clone(), old.names[b].clone()];
                    n.sort();
                    let [a, b] = n;
                    FacePart::Between(Box::new(a), Box::new(b))
                })
                .next();
            FaceName {
                feature: id,
                part: part.unwrap_or(FacePart::Corner),
            }
        })
        .collect();
    Part {
        body,
        names,
        threads: old.threads.clone(),
    }
}
