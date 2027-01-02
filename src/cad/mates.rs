//! Parts put together by mates, and moved as those let them.

use super::build::Frame;
use super::history::{EdgeRef, FaceRef, Part};
use super::project::Shown;
use super::repeat::Rigid;
use super::sketch::{cholesky, Dim};
use super::slots::Slots;
use crate::brep::{Body, Surface};
use crate::math::Matrix4;
use crate::nurbs::{v3, V3};
use crate::params::Params;
use std::collections::BTreeMap;
use std::f64::consts::TAU;

/// A part of an [`Assembly`]. It keeps its meaning when others come and go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(pub(super) u64);
/// A mate of an [`Assembly`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MateId(pub(super) u64);
/// A link between mates of an [`Assembly`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkId(pub(super) u64);

/// Where on a part a mate is, as an origin with axes.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    /// In the part's own coordinates.
    Frame(Frame),
    /// The middle of a flat face, z out of the solid; or a round face's axis,
    /// halfway along the face.
    Face(FaceRef),
    /// The centre of a circular edge, z out of the flat face beside it; or
    /// the middle of a straight one, z along it.
    Edge(EdgeRef),
    /// On one of the parts of a part that is itself an assembly.
    In(ComponentId, Box<Place>),
}

impl Place {
    /// The place as seen from outside of the assembly `part` is in.
    pub fn of(self, part: ComponentId) -> Place {
        Place::In(part, Box::new(self))
    }
}

impl From<Frame> for Place {
    fn from(f: Frame) -> Self {
        Place::Frame(f)
    }
}
impl From<FaceRef> for Place {
    fn from(f: FaceRef) -> Self {
        Place::Face(f)
    }
}
impl From<EdgeRef> for Place {
    fn from(e: EdgeRef) -> Self {
        Place::Edge(e)
    }
}

/// How two places can move against each other, along and about the axes of
/// the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MateKind {
    /// Not at all.
    Fastened,
    /// Turning about z: a hinge.
    Revolute,
    /// Along z.
    Slider,
    /// Along z and turning about it: a rod in a hole.
    Cylindrical,
    /// Along x and y and turning about z: one flat face on another.
    Planar,
    /// Turning any way about one point.
    Ball,
    /// Any way that keeps the z axes parallel.
    Parallel,
    /// Along x and turning about z: a pin in the first part's slot.
    PinSlot,
    /// Any way that keeps two faces touching: a flat, a cylinder's or a
    /// ball's, whose shapes count as going on past their edges. Two cylinders
    /// stay parallel. One lies outside the other, or inside where the other is
    /// a hole; [`flipped`](Mate::flipped) it is the other way about.
    Tangent,
}

/// One of the ways two mated places move: how far the second is along the
/// first's axes, or turned about its z.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Travel {
    X,
    Y,
    Z,
    /// Radians.
    Turn,
}

impl Travel {
    pub(super) const ALL: [Travel; 4] = [Travel::X, Travel::Y, Travel::Z, Travel::Turn];
}

impl MateKind {
    pub(super) const ALL: [MateKind; 9] = [
        MateKind::Fastened,
        MateKind::Revolute,
        MateKind::Slider,
        MateKind::Cylindrical,
        MateKind::Planar,
        MateKind::Ball,
        MateKind::Parallel,
        MateKind::PinSlot,
        MateKind::Tangent,
    ];

    /// The ways it can move, but a [`Ball`](MateKind::Ball)'s and a
    /// [`Tangent`](MateKind::Tangent)'s, which have no one figure.
    pub fn free(self) -> &'static [Travel] {
        use Travel::*;
        match self {
            MateKind::Fastened | MateKind::Ball | MateKind::Tangent => &[],
            MateKind::Revolute => &[Turn],
            MateKind::Slider => &[Z],
            MateKind::Cylindrical => &[Z, Turn],
            MateKind::Planar => &[X, Y, Turn],
            MateKind::Parallel => &[X, Y, Z, Turn],
            MateKind::PinSlot => &[X, Turn],
        }
    }
}

/// Two parts joined at a place on each.
#[derive(Debug, Clone, PartialEq)]
pub struct Mate {
    pub kind: MateKind,
    pub parts: [ComponentId; 2],
    pub places: [Place; 2],
    /// The two z axes point the same way, where otherwise they point at each
    /// other as those of two faces that touch do.
    pub flipped: bool,
    /// Where a travel is held: a free one so driven, any other so offset from
    /// 0.
    pub held: Vec<(Travel, Dim)>,
    /// The least and most of a free travel.
    pub limits: Vec<(Travel, Dim, Dim)>,
}

impl Mate {
    pub fn new(
        kind: MateKind,
        a: ComponentId,
        on_a: impl Into<Place>,
        b: ComponentId,
        on_b: impl Into<Place>,
    ) -> Mate {
        Mate {
            kind,
            parts: [a, b],
            places: [on_a.into(), on_b.into()],
            flipped: false,
            held: Vec::new(),
            limits: Vec::new(),
        }
    }

    /// With the z axes pointing the same way.
    pub fn flipped(mut self) -> Mate {
        self.flipped = !self.flipped;
        self
    }

    /// Holds a travel at a value, in place of any it was held at.
    pub fn hold(mut self, travel: Travel, at: impl Into<Dim>) -> Mate {
        self.release(travel);
        self.held.push((travel, at.into()));
        self
    }

    pub fn release(&mut self, travel: Travel) {
        self.held.retain(|h| h.0 != travel);
    }

    /// Keeps a free travel between two values.
    pub fn limit(mut self, travel: Travel, least: impl Into<Dim>, most: impl Into<Dim>) -> Mate {
        self.limits.retain(|l| l.0 != travel);
        self.limits.push((travel, least.into(), most.into()));
        self
    }
}

/// A travel that goes with another: `ratio` times it, and `offset` more.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub from: (MateId, Travel),
    pub to: (MateId, Travel),
    pub ratio: Dim,
    pub offset: Dim,
}

impl Link {
    pub fn new(from: (MateId, Travel), to: (MateId, Travel), ratio: impl Into<Dim>) -> Link {
        Link {
            from,
            to,
            ratio: ratio.into(),
            offset: 0.0.into(),
        }
    }

    /// Two hinges with gears of so many teeth, side by side with their axes
    /// pointing the same way, so that they turn against each other.
    pub fn gears(a: MateId, teeth_a: f64, b: MateId, teeth_b: f64) -> Link {
        Link::new((a, Travel::Turn), (b, Travel::Turn), -teeth_a / teeth_b)
    }

    /// A slider moved by a hinge's pinion.
    pub fn rack(pinion: MateId, radius: impl Into<Dim>, slider: MateId) -> Link {
        Link::new((pinion, Travel::Turn), (slider, Travel::Z), radius)
    }

    /// A cylindrical mate made a screw, right-handed: `lead` along for each
    /// turn.
    pub fn screw(mate: MateId, lead: impl Into<Dim>) -> Link {
        let ratio = match lead.into() {
            Dim::Value(l) => Dim::Value(l / TAU),
            Dim::Expr(l) => Dim::Expr(format!("({l}) / tau")),
        };
        Link::new((mate, Travel::Turn), (mate, Travel::Z), ratio)
    }
}

/// Where a part is: turned, then moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub origin: V3,
    /// A unit quaternion, x y z w.
    pub rotation: [f64; 4],
}

impl Default for Pose {
    fn default() -> Self {
        Pose {
            origin: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

impl Pose {
    pub fn at(origin: V3) -> Pose {
        Pose {
            origin,
            ..Pose::default()
        }
    }

    /// Moved, and turned by an angle about an axis through its origin.
    pub fn turned(origin: V3, axis: V3, angle: f64) -> Pose {
        let axis = v3::normalize(axis).unwrap_or([0.0; 3]);
        Pose {
            origin,
            rotation: rotation_by(v3::scale(axis, angle)),
        }
    }

    /// Where something stands that is here in a part that is at `outer`.
    pub fn within(&self, outer: &Pose) -> Pose {
        Pose {
            origin: outer.point(self.origin),
            rotation: product(outer.rotation, self.rotation),
        }
    }

    /// A frame out in the open as this part has it.
    pub(super) fn undone(&self, f: &Frame) -> Frame {
        let [x, y, z, w] = self.rotation;
        let back = Pose {
            origin: [0.0; 3],
            rotation: [-x, -y, -z, w],
        };
        Frame {
            origin: back.vector(v3::sub(f.origin, self.origin)),
            x: back.vector(f.x),
            y: back.vector(f.y),
        }
    }

    pub fn vector(&self, v: V3) -> V3 {
        let q = self.rotation;
        let u = [q[0], q[1], q[2]];
        let t = v3::scale(v3::cross(u, v), 2.0);
        v3::add(v, v3::add(v3::scale(t, q[3]), v3::cross(u, t)))
    }

    pub fn point(&self, p: V3) -> V3 {
        v3::add(self.origin, self.vector(p))
    }

    /// Its axes, as a frame.
    fn frame(&self) -> Frame {
        let [x, y, _] = self.axes();
        Frame {
            origin: self.origin,
            x,
            y,
        }
    }

    /// For [`Object3D`](crate::core::Object3D) and the like.
    pub fn matrix(&self) -> Matrix4 {
        let [x, y, z] = self.axes().map(|a| a.map(|c| c as f32));
        let o = self.origin.map(|c| c as f32);
        let mut m = Matrix4::identity();
        m.elements = [
            x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, o[0], o[1], o[2],
            1.0,
        ];
        m
    }

    fn axes(&self) -> [V3; 3] {
        AXES.map(|a| self.vector(a))
    }

    /// Turned by a rotation vector about a point, then moved.
    fn stepped(&self, about: V3, by: V3, turn: V3) -> Pose {
        let q = rotation_by(turn);
        let r = Pose {
            origin: [0.0; 3],
            rotation: q,
        };
        let arm = r.vector(v3::sub(self.origin, about));
        Pose {
            origin: v3::add(v3::add(about, arm), by),
            rotation: product(q, self.rotation),
        }
    }
}

const AXES: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn rotation_by(v: V3) -> [f64; 4] {
    let angle = v3::norm(v);
    // sin(a/2) / a, which has a value at 0.
    let k = if angle > 1e-9 {
        (angle / 2.0).sin() / angle
    } else {
        0.5
    };
    [v[0] * k, v[1] * k, v[2] * k, (angle / 2.0).cos()]
}

/// Quaternions one after the other, `b` first, brought back to length 1.
fn product(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let q = [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ];
    let l = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    q.map(|c| c / l)
}

/// The rotation vector that takes axes `a` to axes `b`.
fn turn_between(a: [V3; 3], b: [V3; 3]) -> V3 {
    // The matrix sum of b_k a_kᵀ.
    let m = |i: usize, j: usize| (0..3).map(|k| b[k][i] * a[k][j]).sum::<f64>();
    let twice = [m(2, 1) - m(1, 2), m(0, 2) - m(2, 0), m(1, 0) - m(0, 1)];
    let (s, c) = (
        v3::norm(twice) / 2.0,
        (m(0, 0) + m(1, 1) + m(2, 2) - 1.0) / 2.0,
    );
    let angle = s.atan2(c);
    if s > 1e-6 {
        return v3::scale(twice, angle / (2.0 * s));
    }
    if c > 0.0 {
        return v3::scale(twice, 0.5);
    }
    // Half a turn: the axis is the longest column of R + 1.
    let column = |j: usize| [0, 1, 2].map(|i| m(i, j) + if i == j { 1.0 } else { 0.0 });
    let longest = (0..3)
        .map(column)
        .max_by(|a, b| v3::norm(*a).total_cmp(&v3::norm(*b)))
        .and_then(v3::normalize)
        .unwrap_or([0.0, 0.0, 1.0]);
    v3::scale(longest, angle)
}

#[derive(Debug, Clone)]
pub(super) struct Component {
    pub name: String,
    pub part: Option<Part>,
    /// What it is made of, where it is an assembly.
    pub inner: Option<Box<Assembly>>,
    pub pose: Pose,
    pub fixed: bool,
}

impl Component {
    /// The part itself that a place is on, the place there, and where that
    /// part is in this one.
    fn find<'a>(&'a self, p: &'a Place) -> Result<(&'a Component, &'a Place, Pose), String> {
        let (mut c, mut p, mut pose) = (self, p, Pose::default());
        while let Place::In(id, inner) = p {
            let a = c.inner.as_ref().ok_or("it is no assembly")?;
            c = a
                .component(*id)
                .ok_or("the part it is on is not there any more")?;
            pose = c.pose.within(&pose);
            p = inner;
        }
        if c.inner.is_some() && !matches!(p, Place::Frame(_)) {
            return Err("it is an assembly: say which of its parts, with Place::In".into());
        }
        Ok((c, p, pose))
    }

    fn place(&self, p: &Place) -> Result<Frame, String> {
        let (c, p, pose) = self.find(p)?;
        let f = place(p, c.part.as_ref())?;
        Ok(Frame {
            origin: pose.point(f.origin),
            x: pose.vector(f.x),
            y: pose.vector(f.y),
        })
    }

    /// What a tangent mate's face is.
    fn touch(&self, p: &Place) -> Result<Touch, String> {
        let (c, p, _) = self.find(p)?;
        let Place::Face(r) = p else {
            return Err("only faces can touch".into());
        };
        let part = c
            .part
            .as_ref()
            .ok_or("there is no solid to find a face on")?;
        let face = match part.faces_of(r)[..] {
            [f] => &part.body.faces()[f],
            _ => return Err(format!("there is no one face {:?}", r.name)),
        };
        let (radius, long) = match part.body.surfaces()[face.surface] {
            Surface::Plane { .. } => (None, false),
            Surface::Cylinder { radius, .. } => (Some(radius), true),
            Surface::Sphere { radius, .. } => (Some(radius), false),
            _ => return Err("only flat faces, cylinders and balls can touch".into()),
        };
        Ok(Touch {
            radius,
            long,
            hollow: radius.is_some() && face.flipped,
        })
    }

    /// The furthest of its solids from its own origin.
    fn reach(&self) -> f64 {
        let own = self.part.iter().flat_map(|p| p.body.vertices());
        let own = own.map(|p| v3::norm(*p)).fold(0.0, f64::max);
        let inner = self.inner.iter().flat_map(|a| a.components.values());
        inner
            .map(|c| v3::norm(c.pose.origin) + c.reach())
            .fold(own, f64::max)
    }
}

/// One of two faces that touch.
#[derive(Debug, Clone, Copy)]
struct Touch {
    /// None where it is flat.
    radius: Option<f64>,
    /// A cylinder, where a ball is not.
    long: bool,
    /// The solid is outside it.
    hollow: bool,
}

/// How far apart the middles of two faces that touch are to be: from a flat
/// one along its normal, else as they are.
fn gap([a, b]: [Touch; 2], flipped: bool) -> Result<f64, String> {
    let (Some(p), Some(q)) = (a.radius, b.radius) else {
        let r = a.radius.or(b.radius);
        let r = r.ok_or("two flat faces are for a planar mate")?;
        if a.hollow || b.hollow {
            return Err("a flat face cannot touch the inside of a hole".into());
        }
        return Ok(if flipped { -r } else { r });
    };
    if a.hollow && b.hollow {
        return Err("two holes cannot touch".into());
    }
    if (a.hollow || b.hollow) == flipped {
        return Ok(p + q);
    }
    if (p - q).abs() <= 1e-9 * p.max(q) {
        return Err("they are of one size, for a cylindrical or a ball mate".into());
    }
    if (a.hollow && p < q) || (b.hollow && q < p) {
        return Err("it is too large for the hole".into());
    }
    Ok((p - q).abs())
}

#[derive(Debug, Clone)]
pub(super) struct Joined {
    pub name: String,
    pub mate: Mate,
    /// The turn it is at, whole turns counted.
    pub turn: Option<f64>,
}

/// What solving found.
#[derive(Debug, Clone, PartialEq)]
pub struct Assembled {
    /// How many ways the parts can still move. 0: nothing can.
    pub freedom: usize,
    /// Mates that follow from the ones before them, and could go. A closed
    /// loop of hinges has none: each says something the others do not.
    pub redundant: Vec<MateId>,
    /// Parts that can still move.
    pub loose: Vec<ComponentId>,
    /// Travels stopped by their limits.
    pub stopped: Vec<(MateId, Travel)>,
}

/// Why an assembly could not be solved. Its parts are left where they were.
#[derive(Debug, Clone, PartialEq)]
pub enum AssemblyError {
    /// These cannot all hold at once.
    Conflict {
        mates: Vec<MateId>,
        links: Vec<LinkId>,
    },
    Mate(MateId, String),
    Link(LinkId, String),
    /// Within a part that is an assembly.
    Within(ComponentId, Box<AssemblyError>),
}

impl std::fmt::Display for AssemblyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssemblyError::Conflict { mates, links } => {
                write!(f, "these cannot all hold:")?;
                mates.iter().try_for_each(|m| write!(f, " mate {}", m.0))?;
                links.iter().try_for_each(|l| write!(f, " link {}", l.0))
            }
            AssemblyError::Mate(m, why) => write!(f, "mate {}: {why}", m.0),
            AssemblyError::Link(l, why) => write!(f, "link {}: {why}", l.0),
            AssemblyError::Within(c, why) => write!(f, "in part {}: {why}", c.0),
        }
    }
}
impl std::error::Error for AssemblyError {}

/// Parts held together by mates.
///
/// [`solve`](Self::solve) moves them as little as it can until every mate
/// holds, and [`drag`](Self::drag) pulls one along with what hangs on it. The
/// first part stays where it is. A mate's places are named faces and edges of
/// [`Part`]s, found again when [`set_part`](Self::set_part) brings a rebuilt
/// one, or frames.
///
/// A part can be an assembly itself: [`add_assembly`](Self::add_assembly)'s
/// moves as one piece, its own mates solved first, until
/// [`dissolve`](Self::dissolve) lets its parts go their own way.
///
/// ```
/// use threers::cad::{Assembly, Frame, Mate, MateKind, Travel};
/// use threers::Params;
///
/// // A door on a post, opened by a parameter.
/// let mut a = Assembly::new();
/// let post = a.add_bare("post");
/// let door = a.add_bare("door");
/// let hinge = Mate::new(MateKind::Revolute, post, Frame::XY, door, Frame::XY)
///     .flipped()
///     .hold(Travel::Turn, "open");
/// a.mate("hinge", hinge);
///
/// let mut params = Params::new();
/// params.set("open", std::f64::consts::FRAC_PI_2)?;
/// let found = a.solve(&params)?;
/// assert_eq!(found.freedom, 0);
/// let handle = a.pose(door).unwrap().point([0.8, 0.0, 1.0]);
/// assert!((handle[0]).abs() < 1e-9 && (handle[1] - 0.8).abs() < 1e-9);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct Assembly {
    pub(super) components: Slots<Component>,
    pub(super) mates: Slots<Joined>,
    pub(super) links: Slots<Link>,
}

impl Assembly {
    pub fn new() -> Assembly {
        Assembly::default()
    }

    /// Adds a part. The first is fixed.
    pub fn add(&mut self, name: &str, part: Part) -> ComponentId {
        let id = self.add_bare(name);
        self.set_part(id, part);
        id
    }

    /// Adds a part without its solid, whose places can only be frames.
    pub fn add_bare(&mut self, name: &str) -> ComponentId {
        ComponentId(self.components.push(Component {
            name: name.into(),
            part: None,
            inner: None,
            pose: Pose::default(),
            fixed: self.components.len() == 0,
        }))
    }

    /// Adds an assembly as one part, stiff as it stands. Mates reach its parts
    /// by [`Place::In`].
    pub fn add_assembly(&mut self, name: &str, inner: Assembly) -> ComponentId {
        let id = self.add_bare(name);
        self.change(id, |c| c.inner = Some(Box::new(inner)));
        id
    }

    /// The assembly a part is, if it is one.
    pub fn assembly(&self, id: ComponentId) -> Option<&Assembly> {
        self.component(id)?.inner.as_deref()
    }

    /// The same to change. It is solved with the next solve out here.
    pub fn edit_assembly(&mut self, id: ComponentId) -> Option<&mut Assembly> {
        let site = self.components.site;
        let inner = self.components.get_mut(id.0)?.inner.as_deref_mut()?;
        inner.set_site(site);
        Some(inner)
    }

    /// Who makes what is new in it from now on.
    pub(super) fn set_site(&mut self, site: u32) {
        self.components.site = site;
        self.mates.site = site;
        self.links.site = site;
    }

    /// Puts the parts of a part that is an assembly in its place, with its
    /// mates and links, so that they move against each other here. What was
    /// fixed in it is fastened together instead, and fixed here if the whole
    /// was.
    ///
    /// Gives each part's id in there with the one it has here now; `None` if
    /// it is no assembly.
    pub fn dissolve(&mut self, id: ComponentId) -> Option<Vec<(ComponentId, ComponentId)>> {
        self.assembly(id)?;
        let outer = self.components.take(id.0)?;
        let inner = *outer.inner?;
        let mut to: BTreeMap<ComponentId, ComponentId> = BTreeMap::new();
        // What the whole was held by is now held by this one: the first that
        // was fixed, or the first there is.
        let mut still = Vec::new();
        for (i, c) in inner.components.iter() {
            let new = ComponentId(self.components.push(Component {
                pose: c.pose.within(&outer.pose),
                fixed: c.fixed && outer.fixed,
                ..c.clone()
            }));
            to.insert(ComponentId(i), new);
            if c.fixed {
                still.push(new);
            }
        }
        let ground = still.first().or(to.values().next()).copied();
        let pose = |a: &Assembly, c: ComponentId| a.pose(c).unwrap_or_default();
        let on = |a: &Assembly, c: ComponentId, f: &Frame| {
            let out = Frame {
                origin: outer.pose.point(f.origin),
                x: outer.pose.vector(f.x),
                y: outer.pose.vector(f.y),
            };
            pose(a, c).undone(&out)
        };
        let all: Vec<u64> = self.mates.iter().map(|m| m.0).collect();
        for k in all.into_iter().rev() {
            let Some(mut j) = self.mates.take(k) else {
                continue;
            };
            let mut lost = false;
            for (part, place) in j.mate.parts.iter_mut().zip(&mut j.mate.places) {
                if *part != id {
                    continue;
                }
                let new = match place {
                    Place::In(c, p) => to
                        .get(c)
                        .map(|&c| (c, std::mem::replace(&mut **p, Place::Frame(Frame::XY)))),
                    Place::Frame(f) => ground.map(|c| (c, Place::Frame(on(self, c, f)))),
                    _ => None,
                };
                match new {
                    Some((c, p)) => (*part, *place) = (c, p),
                    None => lost = true,
                }
            }
            self.mates.put(k, Some(j));
            if lost {
                self.remove_mate(MateId(k));
            }
        }
        if !outer.fixed {
            for &c in still.iter().skip(1) {
                let first = still[0];
                let here = pose(self, first).undone(&pose(self, c).frame());
                let mate = Mate::new(MateKind::Fastened, first, here, c, Frame::XY);
                self.mate("fixed", mate.flipped());
            }
        }
        // Its own mates and links after those here, in the same order.
        let mut mates: BTreeMap<MateId, MateId> = BTreeMap::new();
        for (i, j) in inner.mates.iter() {
            let [Some(&a), Some(&b)] = j.mate.parts.map(|p| to.get(&p)) else {
                continue;
            };
            let mut j = j.clone();
            j.mate.parts = [a, b];
            mates.insert(MateId(i), MateId(self.mates.push(j)));
        }
        for l in inner.links.values() {
            let ends = (mates.get(&l.from.0), mates.get(&l.to.0));
            if let (Some(&from), Some(&to)) = ends {
                let mut l = l.clone();
                (l.from.0, l.to.0) = (from, to);
                self.link(l);
            }
        }
        Some(to.into_iter().collect())
    }

    /// Gives a part its solid, or another: a rebuilt one, in which the mates
    /// find their faces and edges by name at the next solve.
    pub fn set_part(&mut self, id: ComponentId, part: Part) -> bool {
        self.change(id, |c| (c.part, c.inner) = (Some(part), None))
    }

    fn change(&mut self, id: ComponentId, f: impl FnOnce(&mut Component)) -> bool {
        let c = self.components.get_mut(id.0);
        c.map(f).is_some()
    }

    fn component(&self, id: ComponentId) -> Option<&Component> {
        self.components.get(id.0)
    }

    /// Takes a part away, and its mates.
    pub fn remove(&mut self, id: ComponentId) -> bool {
        let there = self.components.take(id.0).is_some();
        let of: Vec<MateId> = self
            .mates()
            .filter(|(_, _, m)| m.parts.contains(&id))
            .map(|m| m.0)
            .collect();
        of.into_iter().for_each(|m| {
            self.remove_mate(m);
        });
        there
    }

    pub fn components(&self) -> impl Iterator<Item = (ComponentId, &str)> {
        let all = self.components.iter();
        all.map(|(i, c)| (ComponentId(i), c.name.as_str()))
    }

    pub fn part(&self, id: ComponentId) -> Option<&Part> {
        self.component(id)?.part.as_ref()
    }

    pub fn pose(&self, id: ComponentId) -> Option<Pose> {
        Some(self.component(id)?.pose)
    }

    /// Puts a part somewhere, from where the next solve starts.
    pub fn set_pose(&mut self, id: ComponentId, pose: Pose) -> bool {
        let l = pose.rotation.iter().map(|c| c * c).sum::<f64>().sqrt();
        let sound = l > 1e-9 && l.is_finite() && pose.origin.iter().all(|c| c.is_finite());
        sound
            && self.change(id, |c| {
                c.pose = Pose {
                    origin: pose.origin,
                    rotation: pose.rotation.map(|c| c / l),
                }
            })
    }

    /// Makes a part stay where it is, or lets it move.
    pub fn set_fixed(&mut self, id: ComponentId, yes: bool) -> bool {
        self.change(id, |c| c.fixed = yes)
    }

    pub fn is_fixed(&self, id: ComponentId) -> bool {
        self.component(id).is_some_and(|c| c.fixed)
    }

    /// Every part that is no assembly, those within others too: the way to it,
    /// its name, its solid and where it is.
    fn leaves(&self) -> Vec<(Vec<ComponentId>, &str, Option<&Part>, Pose)> {
        let mut out = Vec::new();
        for (i, c) in self.components.iter() {
            let id = ComponentId(i);
            match &c.inner {
                None => out.push((vec![id], c.name.as_str(), c.part.as_ref(), c.pose)),
                Some(a) => out.extend(a.leaves().into_iter().map(|(mut way, name, part, pose)| {
                    way.insert(0, id);
                    (way, name, part, pose.within(&c.pose))
                })),
            }
        }
        out
    }

    /// The parts with solids where they are, those of assemblies in it too,
    /// for [`Sheet::draw`]; a part's place in the list is its number there,
    /// which [`number`](Self::number) finds.
    ///
    /// [`Sheet::draw`]: super::Sheet::draw
    pub fn shown(&self) -> Vec<Shown<'_>> {
        let all = self.leaves().into_iter();
        all.filter_map(|(_, _, part, pose)| Some(Shown { part: part?, pose }))
            .collect()
    }

    /// Parts in each other's way as they are now, by their numbers in
    /// [`shown`](Self::shown); see [`clashes`](super::clashes). Solve with a
    /// parameter at one value after another to follow a movement.
    pub fn clashes(&self, tolerance: f64) -> super::Clashes {
        super::clashes(&self.shown(), tolerance)
    }

    /// A part's name by its number in [`shown`](Self::shown), after those of
    /// the assemblies it is in: `"gripper / hand"`.
    pub fn name_of(&self, number: usize) -> Option<String> {
        let mut all = self.leaves().into_iter().filter(|l| l.2.is_some());
        let way = all.nth(number)?.0;
        let mut names = Vec::new();
        let mut at = self;
        for id in way {
            let c = at.components.get(id.0)?;
            names.push(c.name.as_str());
            match at.assembly(id) {
                Some(a) => at = a,
                None => break,
            }
        }
        Some(names.join(" / "))
    }

    /// A part's number in [`shown`](Self::shown), by the way to it: its own id
    /// alone, or first that of the assembly it is in, and so on inwards.
    pub fn number(&self, way: &[ComponentId]) -> Option<usize> {
        let all = self.leaves().into_iter().filter(|l| l.2.is_some());
        all.map(|l| l.0).position(|w| w == way)
    }

    /// Each name and how many parts have it, in order. An assembly's parts are
    /// counted rather than the assembly.
    pub fn parts_list(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for (_, name, ..) in self.leaves() {
            match out.iter_mut().find(|p| p.0 == name) {
                Some(p) => p.1 += 1,
                None => out.push((name.into(), 1)),
            }
        }
        out
    }

    /// A part's solid where the part is. An assembly has no one solid.
    pub fn body(&self, id: ComponentId) -> Option<Body> {
        let c = self.component(id)?;
        let at = Rigid::to(c.pose.axes(), c.pose.origin);
        at.body(&c.part.as_ref()?.body).ok()
    }

    pub fn mate(&mut self, name: &str, mate: Mate) -> MateId {
        MateId(self.mates.push(Joined {
            name: name.into(),
            mate,
            turn: None,
        }))
    }

    pub fn mates(&self) -> impl Iterator<Item = (MateId, &str, &Mate)> {
        let all = self.mates.iter();
        all.map(|(i, m)| (MateId(i), m.name.as_str(), &m.mate))
    }

    pub fn edit_mate(&mut self, id: MateId) -> Option<&mut Mate> {
        Some(&mut self.mates.get_mut(id.0)?.mate)
    }

    /// Takes a mate away, and its links.
    pub fn remove_mate(&mut self, id: MateId) -> Option<Mate> {
        let mate = self.mates.take(id.0)?.mate;
        let of = |l: &Link| l.from.0 == id || l.to.0 == id;
        let of: Vec<LinkId> = self.links().filter(|l| of(l.1)).map(|l| l.0).collect();
        of.into_iter().for_each(|l| {
            self.remove_link(l);
        });
        Some(mate)
    }

    pub fn link(&mut self, link: Link) -> LinkId {
        LinkId(self.links.push(link))
    }

    pub fn links(&self) -> impl Iterator<Item = (LinkId, &Link)> {
        self.links.iter().map(|(i, l)| (LinkId(i), l))
    }

    pub fn edit_link(&mut self, id: LinkId) -> Option<&mut Link> {
        self.links.get_mut(id.0)
    }

    pub fn remove_link(&mut self, id: LinkId) -> Option<Link> {
        self.links.take(id.0)
    }

    /// How far a mate has travelled, as of the last solve; whole turns are
    /// counted. `None` for a travel it has not got, or before a solve.
    pub fn travel(&self, id: MateId, travel: Travel) -> Option<f64> {
        let m = self.mates.get(id.0)?;
        let near = m.turn?;
        if m.mate.kind == MateKind::Tangent {
            return None;
        }
        if m.mate.kind == MateKind::Ball && travel == Travel::Turn {
            return None;
        }
        let mut ends = self.ends(&m.mate).ok()?;
        for (end, c) in ends.iter_mut().zip(m.mate.parts) {
            *end = end.placed(&self.component(c)?.pose);
        }
        let v = measured(&ends, travel);
        Some(match travel {
            Travel::Turn => nearest_turn(v, near),
            _ => v,
        })
    }

    /// Moves the parts as little as it can so that every mate and link holds,
    /// with dimensions read from `params`.
    ///
    /// Where a mechanism can close in several ways, an elbow bent up or down
    /// say, it takes the one near where things are now.
    ///
    /// Parts that are assemblies are solved first, each by itself.
    pub fn solve(&mut self, params: &Params) -> Result<Assembled, AssemblyError> {
        self.whole(|a| {
            a.solve_inner(params)?;
            let system = System::new(a, params)?;
            let start = system.start(a);
            let (end, stops) = system.settle(&start)?;
            let found = system.analyse(&end, &stops);
            a.take(&system, end);
            Ok(found)
        })
    }

    /// Does something that leaves everything where it was if it fails.
    fn whole<T>(
        &mut self,
        f: impl FnOnce(&mut Assembly) -> Result<T, AssemblyError>,
    ) -> Result<T, AssemblyError> {
        let before = self.standing();
        let done = f(self);
        if done.is_err() {
            self.stand(&mut before.into_iter());
        }
        done
    }

    /// Where every part is, those of assemblies in it after them, and the
    /// turns of their mates.
    fn standing(&self) -> Vec<(Pose, Vec<Option<f64>>)> {
        let turns = |a: &Assembly| a.mates.values().map(|m| m.turn).collect();
        let mut out = vec![(Pose::default(), turns(self))];
        for c in self.components.values() {
            out.push((c.pose, Vec::new()));
            out.extend(c.inner.iter().flat_map(|a| a.standing()));
        }
        out
    }

    fn stand(&mut self, was: &mut impl Iterator<Item = (Pose, Vec<Option<f64>>)>) {
        let Some((_, turns)) = was.next() else { return };
        for ((_, m), t) in self.mates.iter_mut().zip(turns) {
            m.turn = t;
        }
        for (_, c) in self.components.iter_mut() {
            if let Some((pose, _)) = was.next() {
                c.pose = pose;
            }
            c.inner.iter_mut().for_each(|a| a.stand(&mut *was));
        }
    }

    fn solve_inner(&mut self, params: &Params) -> Result<(), AssemblyError> {
        for (i, c) in self.components.iter_mut() {
            if let Some(a) = c.inner.as_mut() {
                a.solve(params)
                    .map_err(|e| AssemblyError::Within(ComponentId(i), Box::new(e)))?;
            }
        }
        Ok(())
    }

    /// Takes the point `at` of a part, in its own coordinates, as near to
    /// `to` as the mates let it, the rest following.
    pub fn drag(
        &mut self,
        part: ComponentId,
        at: V3,
        to: V3,
        params: &Params,
    ) -> Result<Assembled, AssemblyError> {
        self.whole(|a| {
            a.solve_inner(params)?;
            let system = System::new(a, params)?;
            let start = system.start(a);
            let (mut now, mut stops) = system.settle(&start)?;
            if let Some(i) = system.bodies.iter().position(|b| b.id == part)
                && system.bodies[i].first.is_some()
                && to.iter().chain(&at).all(|c| c.is_finite())
            {
                (now, stops) = system.pull(now, stops, i, at, to);
            }
            let found = system.analyse(&now, &stops);
            a.take(&system, now);
            Ok(found)
        })
    }

    fn take(&mut self, system: &System, end: State) {
        for (b, pose) in system.bodies.iter().zip(end.poses) {
            self.change(b.id, |c| c.pose = pose);
        }
        for (m, turn) in system.joints.iter().zip(end.turns) {
            if let Some(j) = self.mates.get_mut(m.id.0) {
                j.turn = Some(turn);
            }
        }
    }

    /// A mate's places in their parts, axes set so that they coincide where
    /// every travel is 0.
    fn ends(&self, mate: &Mate) -> Result<[Axes; 2], String> {
        let mut out = [Axes::default(); 2];
        for k in 0..2 {
            let c = self
                .component(mate.parts[k])
                .ok_or("one of its parts is not there")?;
            let frame = c
                .place(&mate.places[k])
                .map_err(|m| format!("on {:?}, {m}", c.name))?;
            out[k] = Axes::of(&frame).ok_or("a place has no direction")?;
        }
        // One that touches is flipped by where its middle goes.
        if !mate.flipped && mate.kind != MateKind::Tangent {
            let b = &mut out[1].axes;
            b[1] = v3::scale(b[1], -1.0);
            b[2] = v3::scale(b[2], -1.0);
        }
        Ok(out)
    }
}

/// A place as a frame of its part.
pub(super) fn place(p: &Place, part: Option<&Part>) -> Result<Frame, String> {
    if let Place::Frame(f) = p {
        return Ok(*f);
    }
    if let Place::In(..) = p {
        return Err("it is on a part within this one".into());
    }
    let part = part.ok_or("there is no solid to find a face or an edge on")?;
    match p {
        Place::In(_, p) => place(p, Some(part)),
        Place::Frame(f) => Ok(*f),
        Place::Face(r) => match part.faces_of(r)[..] {
            [f] => part.face_frame(f),
            [] => Err(format!("the face {:?} is gone", r.name)),
            _ => Err(format!("there are several faces {:?}", r.name)),
        },
        Place::Edge(r) => match part.edges_of(r)[..] {
            [e] => part.edge_frame(e),
            [] => Err("the edge is gone".into()),
            _ => Err("there are several such edges".into()),
        },
    }
}

impl Part {
    /// The frame a mate on this face has; see [`Place::Face`].
    pub fn face_frame(&self, face: usize) -> Result<Frame, String> {
        let f = self.body.faces().get(face).ok_or("there is no such face")?;
        let points: Vec<V3> = f
            .edges
            .iter()
            .flat_map(|&e| &self.body.edges()[e].vertices)
            .map(|&v| self.body.vertices()[v])
            .collect();
        let middle = |o: V3, d: V3| {
            let along = points.iter().map(|p| v3::dot(v3::sub(*p, o), d));
            let (lo, hi) = along.fold((f64::MAX, f64::MIN), |a, t| (a.0.min(t), a.1.max(t)));
            if lo <= hi {
                0.5 * (lo + hi)
            } else {
                0.0
            }
        };
        let hint = |n: V3| {
            if n[0].abs() < 0.9 {
                AXES[0]
            } else {
                AXES[1]
            }
        };
        let (origin, z) = match self.body.surfaces()[f.surface] {
            Surface::Plane { origin, normal, .. } => {
                let n = if f.flipped {
                    v3::scale(normal, -1.0)
                } else {
                    normal
                };
                let flat = Frame::facing(origin, n, hint(n)).ok_or("the face has no direction")?;
                (
                    flat.point([middle(origin, flat.x), middle(origin, flat.y)]),
                    n,
                )
            }
            Surface::Cylinder { origin, axis, .. } => {
                (v3::add(origin, v3::scale(axis, middle(origin, axis))), axis)
            }
            Surface::Cone { apex, axis, .. } => {
                (v3::add(apex, v3::scale(axis, middle(apex, axis))), axis)
            }
            Surface::Sphere { center, axis, .. } | Surface::Torus { center, axis, .. } => {
                (center, axis)
            }
            Surface::Nurbs(_) => return Err("a mate cannot be on a spline face".into()),
        };
        Frame::facing(origin, z, hint(z)).ok_or_else(|| "the face has no direction".into())
    }

    /// The frame a mate on this edge has; see [`Place::Edge`].
    pub fn edge_frame(&self, edge: usize) -> Result<Frame, String> {
        let e = self.body.edges().get(edge).ok_or("there is no such edge")?;
        let p: Vec<V3> = e
            .vertices
            .iter()
            .map(|&v| self.body.vertices()[v])
            .collect();
        // Out of a flat face beside it, if there is one.
        let out = (0..self.body.faces().len())
            .filter(|&f| self.body.faces()[f].edges.contains(&edge))
            .filter(|&f| {
                let s = &self.body.surfaces()[self.body.faces()[f].surface];
                matches!(s, Surface::Plane { .. })
            })
            .filter_map(|f| self.face_frame(f).ok())
            .map(|f| f.normal())
            .collect::<Vec<V3>>();
        let (a, b) = (p[0], p[p.len() - 1]);
        let size = p.iter().map(|q| v3::dist(*q, a)).fold(0.0, f64::max);
        let direction = v3::normalize(v3::sub(b, a));
        let straight = direction.filter(|d| {
            p.iter()
                .all(|q| v3::norm(v3::cross(v3::sub(*q, a), *d)) <= 1e-9 * size)
        });
        if let Some(d) = straight {
            // Either way along is as good: the one more towards the positive.
            let most = (0..3).fold(0, |m, k| if d[k].abs() > d[m].abs() + 1e-9 { k } else { m });
            let d = if d[most] < 0.0 { v3::scale(d, -1.0) } else { d };
            let hint = out.first().copied().unwrap_or(AXES[(most + 1) % 3]);
            return Frame::facing(v3::scale(v3::add(a, b), 0.5), d, hint)
                .ok_or_else(|| "the edge has no direction".into());
        }
        let (center, axis, _) = super::snap::circle_of(&p, 1e-6 * size)
            .ok_or("the edge is neither straight nor a circle")?;
        let along = |n: &&V3| v3::dot(**n, axis).abs() > 1.0 - 1e-9;
        let z = out.iter().find(along).copied().unwrap_or(axis);
        let hint = if z[0].abs() < 0.9 { AXES[0] } else { AXES[1] };
        Frame::facing(center, z, hint).ok_or_else(|| "the edge has no direction".into())
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Axes {
    origin: V3,
    axes: [V3; 3],
}

impl Axes {
    fn of(f: &Frame) -> Option<Axes> {
        let f = Frame::facing(f.origin, f.normal(), f.x)?;
        let axes = [f.x, f.y, f.normal()];
        let sound = |v: &V3| v.iter().all(|c| c.is_finite());
        (sound(&f.origin) && axes.iter().all(sound)).then_some(Axes {
            origin: f.origin,
            axes,
        })
    }

    fn placed(&self, by: &Pose) -> Axes {
        Axes {
            origin: by.point(self.origin),
            axes: self.axes.map(|a| by.vector(a)),
        }
    }
}

fn measured([a, b]: &[Axes; 2], travel: Travel) -> f64 {
    match travel {
        Travel::Turn => {
            let x = b.axes[0];
            v3::dot(x, a.axes[1]).atan2(v3::dot(x, a.axes[0]))
        }
        t => v3::dot(v3::sub(b.origin, a.origin), a.axes[t as usize]),
    }
}

/// `angle` with whole turns added to be nearest to `near`.
fn nearest_turn(angle: f64, near: f64) -> f64 {
    angle + ((near - angle) / TAU).round() * TAU
}

/// What an equation is from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Source {
    Mate(usize),
    /// A travel kept at its limit.
    Stop(usize),
    Link(usize),
}

/// One equation: how far off it is, as a length, and its slopes by variable.
struct Row {
    source: Source,
    value: f64,
    slopes: Vec<(usize, f64)>,
}

struct Moving {
    id: ComponentId,
    /// Its first of six variables, how far it moves and then how far it
    /// turns, unless it is fixed.
    first: Option<usize>,
    /// What it turns about, in its own coordinates: the middle of its mates.
    middle: V3,
}

struct Joint {
    id: MateId,
    kind: MateKind,
    bodies: [usize; 2],
    ends: [Axes; 2],
    /// By [`Travel`]: where it is held.
    held: [Option<f64>; 4],
    limits: [Option<(f64, f64)>; 4],
    /// Two faces that touch, and how far apart their middles are to be.
    touch: Option<([Touch; 2], f64)>,
}

struct Coupled {
    id: LinkId,
    /// A joint and its travel.
    from: (usize, Travel),
    to: (usize, Travel),
    ratio: f64,
    offset: f64,
}

/// Where everything is.
#[derive(Clone)]
struct State {
    poses: Vec<Pose>,
    /// Each joint's turn, whole turns counted.
    turns: Vec<f64>,
}

/// A travel kept at a value: a joint, and which of its travels.
type Stop = (usize, Travel, f64);

/// The mates and links as equations over how the parts that are not fixed
/// move, all of them lengths: an angle counts as the arc it makes at the
/// assembly's size.
struct System {
    bodies: Vec<Moving>,
    joints: Vec<Joint>,
    links: Vec<Coupled>,
    unknowns: usize,
    scale: f64,
}

impl System {
    fn new(a: &Assembly, params: &Params) -> Result<System, AssemblyError> {
        let mut bodies = Vec::new();
        let mut number: BTreeMap<ComponentId, usize> = BTreeMap::new();
        let mut unknowns = 0;
        for (i, c) in a.components.iter() {
            number.insert(ComponentId(i), bodies.len());
            bodies.push(Moving {
                id: ComponentId(i),
                first: (!c.fixed).then_some(unknowns),
                middle: [0.0; 3],
            });
            unknowns += if c.fixed { 0 } else { 6 };
        }
        let mut joints: Vec<Joint> = Vec::new();
        let mut scale: f64 = 0.0;
        for (id, _, m) in a.mates() {
            let fail = |m: String| AssemblyError::Mate(id, m);
            let ends = a.ends(m).map_err(fail)?;
            if m.parts[0] == m.parts[1] {
                return Err(fail("it joins a part to itself".into()));
            }
            let mut touch = None;
            if m.kind == MateKind::Tangent {
                if !m.held.is_empty() || !m.limits.is_empty() {
                    return Err(fail("two faces that touch have no travel to hold".into()));
                }
                let on = |k: usize| {
                    let c = a.component(m.parts[k]);
                    c.ok_or("one of its parts is not there")?
                        .touch(&m.places[k])
                };
                let both = on(0).and_then(|p| Ok([p, on(1)?])).map_err(fail)?;
                let by = gap(both, m.flipped).map_err(fail)?;
                scale = scale.max(both.iter().fold(0.0, |s, t| s + t.radius.unwrap_or(0.0)));
                touch = Some((both, by));
            }
            let mut held = [None; 4];
            let mut limits = [None; 4];
            let ball = |t: Travel| m.kind == MateKind::Ball && t == Travel::Turn;
            let value = |d: &Dim| {
                let v = d.value(params)?;
                v.is_finite()
                    .then_some(v)
                    .ok_or_else(|| format!("it cannot be {v}"))
            };
            for (t, d) in &m.held {
                if ball(*t) {
                    return Err(fail("a ball has no one turn to hold".into()));
                }
                held[*t as usize] = Some(value(d).map_err(fail)?);
            }
            for (t, lo, hi) in &m.limits {
                if !m.kind.free().contains(t) {
                    return Err(fail(format!("{t:?} is not free, to be limited")));
                }
                let (lo, hi) = (value(lo).map_err(fail)?, value(hi).map_err(fail)?);
                if lo > hi {
                    return Err(fail(format!(
                        "its limits {lo} and {hi} are the wrong way round"
                    )));
                }
                let within = |v: f64| v >= lo && v <= hi;
                if held[*t as usize].is_some_and(|v| !within(v)) {
                    return Err(fail(format!("{t:?} is held outside its limits")));
                }
                limits[*t as usize] = Some((lo, hi));
            }
            for t in [Travel::X, Travel::Y, Travel::Z] {
                let l = limits[t as usize].map_or(0.0, |l| l.0.abs().max(l.1.abs()));
                scale = scale.max(held[t as usize].unwrap_or(0.0).abs()).max(l);
            }
            let [Some(&p), Some(&q)] = m.parts.map(|p| number.get(&p)) else {
                return Err(fail("one of its parts is not there".into()));
            };
            let bodies = [p, q];
            joints.push(Joint {
                id,
                kind: m.kind,
                bodies,
                ends,
                held,
                limits,
                touch,
            });
        }
        // The size of it: how far each part's mates are from their middle.
        for (i, b) in bodies.iter_mut().enumerate() {
            let on = |j: &Joint| (0..2).find(|&k| j.bodies[k] == i).map(|k| j.ends[k].origin);
            let at: Vec<V3> = joints.iter().filter_map(on).collect();
            let sum = at.iter().fold([0.0; 3], |a, p| v3::add(a, *p));
            b.middle = v3::scale(sum, 1.0 / at.len().max(1) as f64);
            for p in &at {
                scale = scale.max(2.0 * v3::dist(*p, b.middle));
            }
        }
        let mut links = Vec::new();
        for (id, l) in a.links() {
            let fail = |m: String| AssemblyError::Link(id, m);
            let find = |(m, t): (MateId, Travel)| {
                let j = joints
                    .iter()
                    .position(|j| j.id == m)
                    .ok_or_else(|| fail("one of its mates is not there".into()))?;
                if !joints[j].kind.free().contains(&t) {
                    return Err(fail(format!("mate {}'s {t:?} is not free", m.0)));
                }
                Ok((j, t))
            };
            let (from, to) = (find(l.from)?, find(l.to)?);
            let value = |d: &Dim| match d.value(params) {
                Ok(v) if v.is_finite() => Ok(v),
                Ok(v) => Err(fail(format!("it cannot be {v}"))),
                Err(m) => Err(fail(m)),
            };
            if from == to {
                return Err(fail("it links a travel to itself".into()));
            }
            links.push(Coupled {
                id,
                from,
                to,
                ratio: value(&l.ratio)?,
                offset: value(&l.offset)?,
            });
        }
        // Parts mated at one point each have no size: as far as the solids go.
        if scale <= 0.0 {
            let all = a.components.values();
            scale = all.map(Component::reach).fold(0.0, f64::max);
        }
        Ok(System {
            bodies,
            joints,
            links,
            unknowns,
            scale: if scale > 0.0 && scale.is_finite() {
                scale
            } else {
                1.0
            },
        })
    }

    fn start(&self, a: &Assembly) -> State {
        let poses: Vec<Pose> = self
            .bodies
            .iter()
            .map(|b| a.pose(b.id).unwrap_or_default())
            .collect();
        // Turns that others say outright, however far they jumped.
        let mut known: Vec<Option<f64>> = self.joints.iter().map(|j| j.held[3]).collect();
        for _ in 0..self.links.len() {
            for l in &self.links {
                let of = |(j, t): (usize, Travel), known: &[Option<f64>]| match t {
                    Travel::Turn => known[j],
                    t => self.joints[j].held[t as usize],
                };
                let (from, to) = (of(l.from, &known), of(l.to, &known));
                if let (Some(v), None, Travel::Turn) = (from, to, l.to.1) {
                    known[l.to.0] = Some(l.ratio * v + l.offset);
                }
                if let (None, Some(v), Travel::Turn) = (from, to, l.from.1)
                    && l.ratio != 0.0
                {
                    known[l.from.0] = Some((v - l.offset) / l.ratio);
                }
            }
        }
        let turns = self.joints.iter().zip(&known).map(|(j, known)| {
            let last = a.mates.get(j.id.0).and_then(|m| m.turn);
            let middle = j.limits[3].map(|(lo, hi)| 0.5 * (lo + hi));
            let near = known.or(last).or(middle).unwrap_or(0.0);
            nearest_turn(measured(&self.ends(j, &poses), Travel::Turn), near)
        });
        let turns = turns.collect();
        State { poses, turns }
    }

    fn ends(&self, j: &Joint, poses: &[Pose]) -> [Axes; 2] {
        [0, 1].map(|k| j.ends[k].placed(&poses[j.bodies[k]]))
    }

    /// Adds how a quantity changes with how a joint's second part moves
    /// against its first: by `shift` where they move, and by `turn` where
    /// they turn about `at`.
    fn slopes(&self, j: &Joint, poses: &[Pose], shift: V3, turn: V3, at: V3, by: f64) -> Slopes {
        let mut out = Vec::with_capacity(12);
        for (k, sign) in [(0, -by), (1, by)] {
            let b = &self.bodies[j.bodies[k]];
            let Some(first) = b.first else { continue };
            let arm = v3::sub(at, poses[j.bodies[k]].point(b.middle));
            let turn = v3::add(v3::cross(arm, shift), turn);
            for i in 0..3 {
                out.push((first + i, sign * shift[i]));
                out.push((first + 3 + i, sign * turn[i] / self.scale));
            }
        }
        out
    }

    /// A joint's travel and its slopes.
    fn travel(&self, i: usize, travel: Travel, s: &State, by: f64) -> (f64, Slopes) {
        let j = &self.joints[i];
        let ends = self.ends(j, &s.poses);
        let [a, b] = &ends;
        let v = measured(&ends, travel);
        if travel != Travel::Turn {
            let axis = a.axes[travel as usize];
            let slopes = self.slopes(j, &s.poses, axis, [0.0; 3], b.origin, by);
            return (v, slopes);
        }
        let [p, q, r] = a.axes.map(|k| v3::dot(b.axes[0], k));
        let flat = (p * p + q * q).max(1e-12);
        let lean = v3::add(v3::scale(a.axes[0], p), v3::scale(a.axes[1], q));
        let axis = v3::sub(a.axes[2], v3::scale(lean, r / flat));
        let slopes = self.slopes(j, &s.poses, [0.0; 3], axis, b.origin, by);
        (nearest_turn(v, s.turns[i]), slopes)
    }

    /// Every equation, with `stops` as well.
    fn rows(&self, s: &State, stops: &[Stop]) -> Vec<Row> {
        let mut out = Vec::new();
        let mut hold = |source: Source, i: usize, t: Travel, at: f64| {
            let k = if t == Travel::Turn { self.scale } else { 1.0 };
            let (v, slopes) = self.travel(i, t, s, k);
            out.push(Row {
                source,
                value: (v - at) * k,
                slopes,
            });
        };
        for (i, j) in self.joints.iter().enumerate() {
            if j.touch.is_some() {
                continue;
            }
            for t in [Travel::X, Travel::Y, Travel::Z] {
                let own = (!j.kind.free().contains(&t)).then_some(0.0);
                if let Some(at) = j.held[t as usize].or(own) {
                    hold(Source::Mate(i), i, t, at);
                }
            }
        }
        for &(i, t, at) in stops {
            hold(Source::Stop(i), i, t, at);
        }
        for (i, j) in self.joints.iter().enumerate() {
            if j.kind == MateKind::Ball {
                continue;
            }
            let [a, mut b] = self.ends(j, &s.poses);
            if let Some((faces, by)) = j.touch {
                out.extend(self.touching(i, faces, by, &s.poses));
                if !faces.iter().all(|f| f.long) {
                    continue;
                }
                // Parallel, either way round.
                if v3::dot(a.axes[2], b.axes[2]) < 0.0 {
                    b.axes[2] = v3::scale(b.axes[2], -1.0);
                }
            }
            let own = (j.touch.is_none() && !j.kind.free().contains(&Travel::Turn)).then_some(0.0);
            // How far off the axes are as a rotation, and what each part of
            // it answers to.
            let (off, axes): (V3, Vec<(V3, V3)>) = match j.held[3].or(own) {
                Some(angle) => {
                    let (sin, cos) = angle.sin_cos();
                    let [x, y, z] = a.axes;
                    let turned = [
                        v3::add(v3::scale(x, cos), v3::scale(y, sin)),
                        v3::sub(v3::scale(y, cos), v3::scale(x, sin)),
                        z,
                    ];
                    let off = turn_between(turned, b.axes);
                    let angle = v3::norm(off);
                    let c = if angle > 1e-4 {
                        (1.0 - 0.5 * angle / (0.5 * angle).tan()) / (angle * angle)
                    } else {
                        1.0 / 12.0
                    };
                    let answers = a.axes.map(|k| {
                        let once = v3::cross(off, k);
                        let twice = v3::cross(off, once);
                        let g = v3::add(k, v3::scale(once, 0.5));
                        (k, v3::add(g, v3::scale(twice, c)))
                    });
                    (off, answers.to_vec())
                }
                None => {
                    // The z axes alone: about what both are square to.
                    let z = a.axes[2];
                    let across = v3::cross(z, b.axes[2]);
                    let (sin, cos) = (v3::norm(across), v3::dot(z, b.axes[2]));
                    let angle = sin.atan2(cos);
                    let u = if sin > 1e-9 {
                        v3::scale(across, 1.0 / sin)
                    } else {
                        a.axes[0]
                    };
                    let p = v3::cross(z, u);
                    let beside = if angle > 1e-4 {
                        (angle / angle.tan()).max(-10.0)
                    } else {
                        1.0
                    };
                    let off = if sin > 1e-9 || cos < 0.0 {
                        v3::scale(u, angle)
                    } else {
                        across
                    };
                    let answers = [a.axes[0], a.axes[1]].map(|k| {
                        let (on_u, on_p) = (v3::dot(u, k), v3::dot(p, k));
                        let g = v3::add(v3::scale(u, on_u), v3::scale(p, on_p * beside));
                        (k, v3::add(g, v3::scale(z, on_p * angle)))
                    });
                    (off, answers.to_vec())
                }
            };
            for (k, g) in axes {
                out.push(Row {
                    source: Source::Mate(i),
                    value: v3::dot(off, k) * self.scale,
                    slopes: self.slopes(j, &s.poses, [0.0; 3], g, b.origin, self.scale),
                });
            }
        }
        for (i, l) in self.links.iter().enumerate() {
            let k = if l.to.1 == Travel::Turn {
                self.scale
            } else {
                1.0
            };
            let (from, mut slopes) = self.travel(l.from.0, l.from.1, s, -l.ratio * k);
            let (to, more) = self.travel(l.to.0, l.to.1, s, k);
            slopes.extend(more);
            out.push(Row {
                source: Source::Link(i),
                value: (to - l.ratio * from - l.offset) * k,
                slopes,
            });
        }
        out
    }

    /// Two faces the right distance apart, and a cylinder level with a flat
    /// one.
    fn touching(&self, i: usize, faces: [Touch; 2], by: f64, poses: &[Pose]) -> Vec<Row> {
        let j = &self.joints[i];
        let [a, b] = self.ends(j, poses);
        let row = |value: f64, slopes| Row {
            source: Source::Mate(i),
            value,
            slopes,
        };
        let from = v3::sub(b.origin, a.origin);
        let [p, q] = faces;
        // Seen from the first: which way the second goes to be further off,
        // where on it that counts, and how far off it is.
        let (way, at, far) = if p.radius.is_none() {
            (a.axes[2], b.origin, v3::dot(from, a.axes[2]))
        } else if q.radius.is_none() {
            let n = v3::scale(b.axes[2], -1.0);
            (n, a.origin, v3::dot(from, n))
        } else {
            // Beside the axis of whichever is a cylinder.
            let axis = [(p, &a), (q, &b)].into_iter().find(|f| f.0.long);
            let off = axis.map_or(from, |(_, f)| {
                v3::sub(from, v3::scale(f.axes[2], v3::dot(from, f.axes[2])))
            });
            // One right on the other can go any way.
            let way = v3::normalize(off).unwrap_or(match axis {
                Some((_, f)) => f.axes[0],
                None => a.axes[0],
            });
            let at = if p.long { b.origin } else { a.origin };
            (way, at, v3::norm(off))
        };
        let slopes = self.slopes(j, poses, way, [0.0; 3], at, 1.0);
        let mut out = vec![row(far - by, slopes)];
        if (p.long && q.radius.is_none()) || (q.long && p.radius.is_none()) {
            let turn = v3::cross(b.axes[2], a.axes[2]);
            let lean = v3::dot(a.axes[2], b.axes[2]) * self.scale;
            let slopes = self.slopes(j, poses, [0.0; 3], turn, b.origin, self.scale);
            out.push(row(lean, slopes));
        }
        out
    }

    /// The state after a step, turns followed as they go.
    fn stepped(&self, s: &State, by: &[f64]) -> State {
        let poses = self.bodies.iter().zip(&s.poses).map(|(b, p)| {
            let Some(f) = b.first else { return *p };
            let turn = [by[f + 3], by[f + 4], by[f + 5]].map(|w| w / self.scale);
            p.stepped(p.point(b.middle), [by[f], by[f + 1], by[f + 2]], turn)
        });
        let poses: Vec<Pose> = poses.collect();
        let turns = self
            .joints
            .iter()
            .zip(&s.turns)
            .map(|(j, t)| nearest_turn(measured(&self.ends(j, &poses), Travel::Turn), *t));
        let turns = turns.collect();
        State { poses, turns }
    }

    /// Levenberg–Marquardt in its least-movement form, as a sketch's: with
    /// freedom to spare it takes the shortest step.
    fn solve(&self, start: &State, stops: &[Stop]) -> Result<State, State> {
        let tolerance = 1e-11 * self.scale;
        let cost = |r: &[Row]| r.iter().map(|r| r.value.powi(2)).sum::<f64>();
        let worst = |r: &[Row]| r.iter().map(|r| r.value.abs()).fold(0.0, f64::max);
        let mut s = start.clone();
        let mut rows = self.rows(&s, stops);
        let mut damping = 1e-9;
        // No part turns by more than this at a time.
        let most_turn = self.scale;
        for _ in 0..200 {
            if worst(&rows) <= tolerance {
                return Ok(s);
            }
            let m = rows.len();
            let dense = self.dense(&rows);
            let mut a = vec![vec![0.0; m]; m];
            let mut most: f64 = 0.0;
            for i in 0..m {
                for j in 0..=i {
                    let own = rows[i].slopes.iter();
                    a[i][j] = own.map(|&(v, s)| s * dense[j][v]).sum();
                }
                most = most.max(a[i][i]);
            }
            let b: Vec<f64> = rows.iter().map(|r| -r.value).collect();
            let mut moved = false;
            while damping < 1e12 {
                let Some(y) = cholesky(&a, damping * most.max(1e-12), &b) else {
                    damping *= 10.0;
                    continue;
                };
                let mut step = vec![0.0; self.unknowns];
                for (yi, r) in y.iter().zip(&rows) {
                    r.slopes.iter().for_each(|&(v, s)| step[v] += s * yi);
                }
                self.shorten(&mut step, most_turn);
                let next = self.stepped(&s, &step);
                let after = self.rows(&next, stops);
                if cost(&after) < cost(&rows) {
                    (s, rows) = (next, after);
                    damping = (damping * 0.1).max(1e-13);
                    moved = true;
                    break;
                }
                damping *= 10.0;
            }
            if !moved {
                break;
            }
        }
        // As near as the arithmetic goes, where that is a little further out.
        if worst(&rows) <= 1e3 * tolerance {
            Ok(s)
        } else {
            Err(s)
        }
    }

    /// Scales a step down so that nothing turns by more than `most`.
    fn shorten(&self, step: &mut [f64], most: f64) {
        let turns = self.bodies.iter().filter_map(|b| b.first);
        let turn = turns.map(|f| v3::norm([step[f + 3], step[f + 4], step[f + 5]]));
        let turn = turn.fold(0.0, f64::max);
        if turn > most {
            step.iter_mut().for_each(|s| *s *= most / turn);
        }
    }

    fn dense(&self, rows: &[Row]) -> Vec<Vec<f64>> {
        let mut out = vec![vec![0.0; self.unknowns]; rows.len()];
        for (d, r) in out.iter_mut().zip(rows) {
            r.slopes.iter().for_each(|&(v, s)| d[v] += s);
        }
        out
    }

    /// Solves within the limits: a travel that ends up past one is kept at
    /// it, and the rest solved again.
    fn within(
        &self,
        start: &State,
        mut stops: Vec<Stop>,
    ) -> Result<(State, Vec<Stop>), (State, Vec<Stop>)> {
        let slack = 1e-8;
        loop {
            let s = match self.solve(start, &stops) {
                Ok(s) => s,
                Err(s) => return Err((s, stops)),
            };
            let before = stops.len();
            for (i, j) in self.joints.iter().enumerate() {
                for t in Travel::ALL {
                    let Some((lo, hi)) = j.limits[t as usize] else {
                        continue;
                    };
                    let slack = if t == Travel::Turn {
                        slack
                    } else {
                        slack * self.scale
                    };
                    let v = match t {
                        Travel::Turn => s.turns[i],
                        t => measured(&self.ends(j, &s.poses), t),
                    };
                    let known = stops.iter().any(|s| s.0 == i && s.1 == t);
                    if !known && (v < lo - slack || v > hi + slack) {
                        stops.push((i, t, if v < lo { lo } else { hi }));
                    }
                }
            }
            if stops.len() == before {
                return Ok((s, stops));
            }
        }
    }

    /// From where things are; if that does not get there, from every part put
    /// straight where a mate has it; and if that does not, from a little to
    /// the side, where there may be a slope to follow.
    fn settle(&self, start: &State) -> Result<(State, Vec<Stop>), AssemblyError> {
        let first = match self.within(start, Vec::new()) {
            Ok(done) => return Ok(done),
            Err(first) => first,
        };
        let placed = self.placed(start);
        for (k, from) in [&placed, start, &placed, start].into_iter().enumerate() {
            let aside: Vec<f64> = (0..self.unknowns)
                .map(|i| ((i + 7 * k) as f64 * 2.399).sin() * self.scale)
                .collect();
            let by = [0.0, 0.02, 0.1, 0.4][k];
            let aside: Vec<f64> = aside.iter().map(|a| a * by).collect();
            if let Ok(done) = self.within(&self.stepped(from, &aside), Vec::new()) {
                return Ok(done);
            }
        }
        Err(self.unmet(&first.0, &first.1))
    }

    /// Each part put by one mate where that has it, from the fixed ones on.
    fn placed(&self, start: &State) -> State {
        let mut s = start.clone();
        let mut done: Vec<bool> = self.bodies.iter().map(|b| b.first.is_none()).collect();
        if !done.contains(&true)
            && let Some(d) = done.first_mut()
        {
            *d = true;
        }
        let mut turned = true;
        while std::mem::take(&mut turned) {
            for j in self.joints.iter().filter(|j| j.touch.is_none()) {
                let [a, b] = j.bodies;
                // Which end is to be put.
                let k = match (done[a], done[b]) {
                    (true, false) => 1,
                    (false, true) => 0,
                    _ => continue,
                };
                let ends = self.ends(j, &s.poses);
                let value = |t: Travel| {
                    let i = t as usize;
                    let own = if j.kind.free().contains(&t) {
                        let v = measured(&ends, t);
                        match j.limits[i] {
                            Some((lo, hi)) => v.clamp(lo, hi),
                            None => v,
                        }
                    } else {
                        0.0
                    };
                    j.held[i].unwrap_or(own)
                };
                let [fa, fb] = ends;
                let turn = if j.kind == MateKind::Ball {
                    [0.0; 3]
                } else {
                    let about = v3::scale(fa.axes[2], value(Travel::Turn));
                    let r = Pose {
                        origin: [0.0; 3],
                        rotation: rotation_by(about),
                    };
                    turn_between(fb.axes, fa.axes.map(|x| r.vector(x)))
                };
                let mut to = fa.origin;
                for (i, t) in [Travel::X, Travel::Y, Travel::Z].into_iter().enumerate() {
                    to = v3::add(to, v3::scale(fa.axes[i], value(t)));
                }
                // The first end put to the second is that undone.
                let p = &mut s.poses[j.bodies[k]];
                *p = if k == 1 {
                    p.stepped(fb.origin, v3::sub(to, fb.origin), turn)
                } else {
                    p.stepped(to, v3::sub(fb.origin, to), v3::scale(turn, -1.0))
                };
                done[j.bodies[k]] = true;
                turned = true;
            }
        }
        self.stepped(&s, &vec![0.0; self.unknowns])
    }

    /// What does not hold where least squares came to rest.
    fn unmet(&self, s: &State, stops: &[Stop]) -> AssemblyError {
        let rows = self.rows(s, stops);
        let worst = rows.iter().map(|r| r.value.abs()).fold(0.0, f64::max);
        let (mut mates, mut links) = (Vec::new(), Vec::new());
        for r in rows.iter().filter(|r| r.value.abs() > 1e-3 * worst) {
            match r.source {
                Source::Mate(i) | Source::Stop(i) => mates.push(self.joints[i].id),
                Source::Link(i) => links.push(self.links[i].id),
            }
        }
        mates.sort_unstable();
        mates.dedup();
        AssemblyError::Conflict { mates, links }
    }

    /// The equations' slopes, made square to one another in the order given;
    /// and for each equation, whether it said anything new.
    fn span(&self, rows: &[Row]) -> (Vec<Vec<f64>>, Vec<bool>) {
        let mut basis: Vec<Vec<f64>> = Vec::new();
        let mut new = Vec::new();
        for mut v in self.dense(rows) {
            let before = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            // Twice: once leaves rounding from a near-parallel row behind.
            for _ in 0..2 {
                basis.iter().for_each(|b| take_out(&mut v, b));
            }
            let left = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            new.push(left > 1e-7 * before && before > 0.0);
            if new[new.len() - 1] {
                v.iter_mut().for_each(|c| *c /= left);
                basis.push(v);
            }
        }
        (basis, new)
    }

    fn analyse(&self, s: &State, stops: &[Stop]) -> Assembled {
        // By mate, then link, so that what is spare is the later.
        let mut rows = self.rows(s, &[]);
        rows.sort_by_key(|r| match r.source {
            Source::Mate(i) | Source::Stop(i) => i,
            Source::Link(i) => self.joints.len() + i,
        });
        let (basis, new) = self.span(&rows);
        let says = |i: usize| {
            let mut own = rows
                .iter()
                .zip(&new)
                .filter(|r| r.0.source == Source::Mate(i));
            own.any(|r| *r.1)
        };
        let held = |i: usize| basis.iter().map(|b| b[i] * b[i]).sum::<f64>() > 1.0 - 1e-6;
        let loose = |b: &&Moving| b.first.is_some_and(|f| !(f..f + 6).all(held));
        Assembled {
            freedom: self.unknowns - basis.len(),
            redundant: (0..self.joints.len())
                .filter(|&i| rows.iter().any(|r| r.source == Source::Mate(i)) && !says(i))
                .map(|i| self.joints[i].id)
                .collect(),
            loose: self.bodies.iter().filter(loose).map(|b| b.id).collect(),
            stopped: stops.iter().map(|s| (self.joints[s.0].id, s.1)).collect(),
        }
    }

    /// Moves a part's point towards `to` in steps the mates allow, each time
    /// put right again, for as long as that gets nearer.
    fn pull(
        &self,
        mut now: State,
        mut stops: Vec<Stop>,
        body: usize,
        at: V3,
        to: V3,
    ) -> (State, Vec<Stop>) {
        let far = |s: &State| v3::dist(s.poses[body].point(at), to);
        let Some(first) = self.bodies[body].first else {
            return (now, stops);
        };
        let mut damping = 1e-9;
        for _ in 0..100 {
            let before = far(&now);
            if before <= 1e-10 * self.scale || damping > 1e6 {
                break;
            }
            // Of the travels at their limits, those that would go further.
            if !stops.is_empty() {
                let free = self.towards(&now, &[], first, now.poses[body].point(at), to, damping);
                stops.retain(|&(i, t, limit)| {
                    let (_, slopes) = self.travel(i, t, &now, 1.0);
                    let by: f64 = slopes.iter().map(|&(v, s)| s * free[v]).sum();
                    match self.joints[i].limits[t as usize] {
                        Some((lo, hi)) => (limit == hi && by >= 0.0) || (limit == lo && by <= 0.0),
                        None => false,
                    }
                });
            }
            let at_now = now.poses[body].point(at);
            let mut step = self.towards(&now, &stops, first, at_now, to, damping);
            self.shorten(&mut step, 0.5 * self.scale);
            match self.within(&self.stepped(&now, &step), stops.clone()) {
                Ok((s, w)) if far(&s) < before => {
                    let little = before - far(&s) <= 1e-10 * self.scale;
                    (now, stops) = (s, w);
                    damping = (damping * 0.1).max(1e-9);
                    if little {
                        break;
                    }
                }
                _ => damping = (damping * 10.0).max(1e-3),
            }
        }
        (now, stops)
    }

    /// The step that takes the point `from`, of the part whose variables
    /// start at `first`, nearest to `to` while every equation goes on holding.
    fn towards(
        &self,
        s: &State,
        stops: &[Stop],
        first: usize,
        from: V3,
        to: V3,
        damping: f64,
    ) -> Vec<f64> {
        let (basis, _) = self.span(&self.rows(s, stops));
        let body = self.bodies.iter().position(|b| b.first == Some(first));
        let middle = body.map_or(from, |i| s.poses[i].point(self.bodies[i].middle));
        let arm = v3::sub(from, middle);
        let ways = AXES.map(|k| {
            let mut v = vec![0.0; self.unknowns];
            let turn = v3::cross(arm, k);
            for i in 0..3 {
                v[first + i] = k[i];
                v[first + 3 + i] = turn[i] / self.scale;
            }
            for _ in 0..2 {
                basis.iter().for_each(|b| take_out(&mut v, b));
            }
            v
        });
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let a: Vec<Vec<f64>> = ways
            .iter()
            .map(|p| ways.iter().map(|q| dot(p, q)).collect())
            .collect();
        let most = (0..3).map(|i| a[i][i]).fold(0.0, f64::max);
        let mut out = vec![0.0; self.unknowns];
        if let Some(y) = cholesky(&a, damping * most.max(1e-12), &v3::sub(to, from)) {
            for (y, w) in y.iter().zip(&ways) {
                out.iter_mut().zip(w).for_each(|(o, w)| *o += y * w);
            }
        }
        out
    }
}

type Slopes = Vec<(usize, f64)>;

/// Leaves of `v` what is square to the unit vector `b`.
fn take_out(v: &mut [f64], b: &[f64]) {
    let along: f64 = v.iter().zip(b).map(|(a, b)| a * b).sum();
    v.iter_mut().zip(b).for_each(|(a, b)| *a -= along * b);
}
