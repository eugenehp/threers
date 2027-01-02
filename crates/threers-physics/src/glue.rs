//! Destruction by a glue network: convex pieces held together by bonds
//! that break under load.
//!
//! A fractured object is many pieces. Joining each pair with a joint makes a
//! wall of springs: it sags, it is slow, and it never quite rests. Here the
//! pieces that are glued together *are* one rigid body — a compound of their
//! hulls — so an intact wall costs one body and is exactly rigid. The bonds
//! are a graph beside the simulation: after each step the impulses at the
//! contacts are spread through the graph, bonds that carried more than they
//! can hold break, and a body whose pieces no longer hang together is
//! replaced by one body for each part that does.
//!
//! ```
//! use threers_physics::glue::{GlueNetwork, GlueSettings};
//! use threers_physics::prelude::*;
//!
//! // Two bricks side by side, glued where they touch.
//! let brick = |x: f32| -> Vec<Vector3> {
//!     (0..8)
//!         .map(|i| {
//!             Vector3::new(
//!                 x + (i & 1) as f32,
//!                 ((i >> 1) & 1) as f32,
//!                 ((i >> 2) & 1) as f32,
//!             )
//!         })
//!         .collect()
//! };
//! let mut world = World::new();
//! let mut glue = GlueNetwork::from_pieces(&[brick(0.0), brick(1.0)], &GlueSettings::default());
//! assert_eq!(glue.bonds().len(), 1);
//! glue.spawn(&mut world);
//! assert_eq!(world.body_count(), 1);
//!
//! glue.break_bond(&mut world, 0);
//! assert_eq!(world.body_count(), 2);
//! ```
//!
//! # How load spreads
//!
//! An impulse `J` on one piece has to pass through that piece's bonds to move
//! the rest of the body. Walking out from the piece over the bonds, level by
//! level, the bonds between one level and the next together carry the share
//! of `J` that accelerates everything beyond them: `J × (mass beyond) / (mass
//! of the body)`, or all of `J` when what lies beyond is anchored. That
//! share is divided among those bonds by their area, and scaled by
//! [`GlueSettings::falloff`] per level. So a blow cracks the body near where
//! it lands, a harder one cracks deeper, and a piece at the end of a thin
//! neck breaks off at the neck.
//!
//! Loads are impulses (N·s), measured over one step, and only the part of a
//! contact's impulse that changed how a body moves counts: the ground under
//! a standing wall pushes as hard as the wall weighs, every step, and breaks
//! nothing. So bonds break from blows, not from standing weight, and an
//! overhang whose last bond to an anchor holds stays up whatever hangs from
//! it.
//!
//! # Bonds that are not glue
//!
//! A bond has a [`BondKind`]. Glue is the rigid one above. The others are
//! joints between the bodies either side — a [pin](BondKind::Pin), a
//! [hinge](BondKind::Hinge), a weld that gives
//! ([`BondKind::Soft`]), a [spring](BondKind::Spring) — made at the face
//! the two pieces share and kept through every split: a door on its
//! hinges in a wall that can be knocked down, a sign on a sprung bracket.
//! They break when the joint's own impulse passes the bond's strength.
//!
//! And glue can **yield** rather than break ([`GlueNetwork::yield_to`]):
//! overloaded, the bond becomes one of the other kinds, with a strength
//! of its own. A beam whose glue yields to a soft weld bends where it
//! cracked and hangs there, as concrete does on its steel, until that
//! breaks too.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::body::{BodyId, RigidBody};
use crate::collider::Collider;
use crate::hull::ConvexHull;
use crate::joint::{Joint, JointId};
use crate::math::Isometry;
use crate::shape::Shape;
use crate::world::World;
use threers::math::Vector3;

/// How pieces are bonded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlueSettings {
    /// The impulse a bond holds for each square metre of the face the two
    /// pieces share, in N·s/m².
    pub strength: f32,
    /// How far apart two faces may be and still be glued, in metres.
    pub tolerance: f32,
    /// Mass per volume of the pieces, in kg/m³.
    pub density: f32,
    /// What is left of a load for each bond it has passed through: 1 spreads
    /// it by mass alone, less keeps the damage nearer the blow.
    pub falloff: f32,
    pub friction: f32,
    pub restitution: f32,
}

impl Default for GlueSettings {
    fn default() -> Self {
        Self {
            strength: 2000.0,
            tolerance: 1e-3,
            density: 1000.0,
            falloff: 1.0,
            friction: 0.6,
            restitution: 0.0,
        }
    }
}

/// One piece: a convex hull, where it was when the network was made.
#[derive(Debug, Clone)]
pub struct Piece {
    /// The hull about the piece's own centre.
    pub hull: Arc<ConvexHull>,
    /// The piece's centre when the network was made, in world space.
    pub centre: Vector3,
    pub mass: f32,
    /// Held in place: a body with an anchored piece in it does not move.
    pub anchored: bool,
}

/// How a bond holds its two pieces.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BondKind {
    /// Rigidly: the two are parts of one body.
    #[default]
    Glue,
    /// At a point — the middle of the face they share — and free to turn
    /// about it any way.
    Pin,
    /// At that point, turning only about `axis`: a direction in world
    /// space as the pieces were when the network was made.
    Hinge { axis: Vector3 },
    /// As a weld that gives: it bends under load and springs back, at
    /// `frequency` hertz, with `damping_ratio` (1 does not overshoot).
    Soft { frequency: f32, damping_ratio: f32 },
    /// By a spring between the two sides of the face, at rest with them
    /// together: `stiffness` in N/m, `damping` in N·s/m. It holds nothing
    /// else, so the pieces are free to turn and to slide.
    Spring { stiffness: f32, damping: f32 },
}

/// A bond between two pieces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bond {
    pub a: usize,
    pub b: usize,
    /// The area of the face the two share, in m².
    pub area: f32,
    /// The impulse it holds in one step, in N·s.
    pub strength: f32,
    pub broken: bool,
    /// The middle of the face the two share, in world space as the pieces
    /// were when the network was made.
    pub at: Vector3,
    /// Across that face, from `a` to `b`.
    pub normal: Vector3,
    pub kind: BondKind,
    /// What the bond becomes when its glue is overloaded, and the impulse
    /// that holds; `None` breaks outright.
    pub yields: Option<(BondKind, f32)>,
}

impl Bond {
    /// Whether it is holding its pieces rigidly.
    fn glued(&self) -> bool {
        !self.broken && self.kind == BondKind::Glue
    }
}

/// A body that came apart: `removed` is gone from the world, and each of
/// `created` is one part of it, with the pieces it is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    pub removed: BodyId,
    pub created: Vec<(BodyId, Vec<usize>)>,
}

/// What one [`GlueNetwork::update`] did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Breakage {
    /// The bonds that broke, by index into [`GlueNetwork::bonds`].
    pub bonds: Vec<usize>,
    /// The bonds whose glue gave way to what they yield to.
    pub yielded: Vec<usize>,
    pub splits: Vec<Split>,
}

impl Breakage {
    pub fn is_empty(&self) -> bool {
        self.bonds.is_empty() && self.yielded.is_empty() && self.splits.is_empty()
    }
}

/// Pieces, the bonds between them, and the bodies they are in.
#[derive(Debug, Clone, Default)]
pub struct GlueNetwork {
    pieces: Vec<Piece>,
    bonds: Vec<Bond>,
    /// The bonds of each piece.
    of_piece: Vec<Vec<usize>>,
    /// Which body each piece is part of, once spawned.
    body: Vec<Option<BodyId>>,
    /// The pieces of each body, in the order of its colliders.
    members: BTreeMap<BodyId, Vec<usize>>,
    falloff: f32,
    friction: f32,
    restitution: f32,
    density: f32,
    /// How fast each body of the world was moving after the last update.
    before: BTreeMap<BodyId, Vector3>,
    /// The joint of each bond that is one, and the bodies it joins.
    joints: BTreeMap<usize, (JointId, BodyId, BodyId)>,
}

impl GlueNetwork {
    /// A network of the convex hulls of `pieces` — each the points of one
    /// piece in world space — bonded wherever two of them share a face.
    /// Pieces without volume are left out, so index pieces by
    /// [`GlueNetwork::pieces`], not by the input.
    pub fn from_pieces(pieces: &[Vec<Vector3>], settings: &GlueSettings) -> Self {
        let mut net = GlueNetwork {
            falloff: settings.falloff.clamp(0.0, 1.0),
            friction: settings.friction,
            restitution: settings.restitution,
            density: settings.density,
            ..Default::default()
        };
        let mut world_hulls = Vec::new();
        for pts in pieces {
            if pts.iter().any(|p| !(p.x + p.y + p.z).is_finite()) {
                continue;
            }
            let Some(world) = ConvexHull::from_points(pts) else {
                continue;
            };
            let centre = world.vertices.iter().fold(Vector3::ZERO, |a, v| a + *v)
                * (1.0 / world.vertices.len() as f32);
            let local: Vec<Vector3> = world.vertices.iter().map(|v| *v - centre).collect();
            let Some(hull) = ConvexHull::from_points(&local) else {
                continue;
            };
            let mass = hull.volume() * settings.density;
            net.pieces.push(Piece {
                hull: Arc::new(hull),
                centre,
                mass,
                anchored: false,
            });
            world_hulls.push(world);
        }
        let n = net.pieces.len();
        net.of_piece = vec![Vec::new(); n];
        net.body = vec![None; n];

        // Candidate pairs: sorted along x, so a wall of thousands of bricks
        // is not tested all against all.
        let eps = settings.tolerance.max(1e-6);
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            world_hulls[a]
                .aabb()
                .min
                .x
                .total_cmp(&world_hulls[b].aabb().min.x)
        });
        for (k, &a) in order.iter().enumerate() {
            let ba = world_hulls[a].aabb();
            for &b in &order[k + 1..] {
                let bb = world_hulls[b].aabb();
                if bb.min.x > ba.max.x + eps {
                    break;
                }
                if bb.min.y > ba.max.y + eps
                    || ba.min.y > bb.max.y + eps
                    || bb.min.z > ba.max.z + eps
                    || ba.min.z > bb.max.z + eps
                {
                    continue;
                }
                let (a, b) = (a.min(b), a.max(b));
                if let Some((area, at, normal)) = shared_face(&world_hulls[a], &world_hulls[b], eps)
                {
                    // From the lower piece to the higher.
                    let across = net.pieces[b].centre - net.pieces[a].centre;
                    let normal = if normal.dot(across) < 0.0 {
                        normal * -1.0
                    } else {
                        normal
                    };
                    net.add_bond(Bond {
                        a,
                        b,
                        area,
                        strength: area * settings.strength,
                        broken: false,
                        at,
                        normal,
                        kind: BondKind::Glue,
                        yields: None,
                    });
                }
            }
        }
        // In order of the pieces, whatever order they were found in.
        let mut sorted = net.bonds.clone();
        sorted.sort_by_key(|b| (b.a, b.b));
        net.bonds.clear();
        net.of_piece.iter_mut().for_each(Vec::clear);
        for b in sorted {
            net.add_bond(b);
        }
        net
    }

    /// The pieces of a fractured geometry — what
    /// [`threers::geometry_nodes::modeling::voronoi_fracture`] gives: one
    /// instance for each piece.
    #[cfg(not(threers_lean))]
    pub fn from_fracture(
        fractured: &threers::geometry_nodes::Geometry,
        settings: &GlueSettings,
    ) -> Self {
        let mut pieces = Vec::new();
        if let Some(inst) = &fractured.instances {
            for (i, m) in inst.transforms.iter().enumerate() {
                let Some(r) = inst
                    .reference_index
                    .get(i)
                    .and_then(|&r| inst.references.get(r as usize))
                else {
                    continue;
                };
                if let Some(mesh) = r.realized_mesh() {
                    let e = m.elements;
                    pieces.push(
                        mesh.positions
                            .iter()
                            .map(|p| {
                                Vector3::new(
                                    e[0] * p.x + e[4] * p.y + e[8] * p.z + e[12],
                                    e[1] * p.x + e[5] * p.y + e[9] * p.z + e[13],
                                    e[2] * p.x + e[6] * p.y + e[10] * p.z + e[14],
                                )
                            })
                            .collect(),
                    );
                }
            }
        }
        Self::from_pieces(&pieces, settings)
    }

    fn add_bond(&mut self, bond: Bond) {
        let k = self.bonds.len();
        self.of_piece[bond.a].push(k);
        self.of_piece[bond.b].push(k);
        self.bonds.push(bond);
    }

    /// Makes a bond a joint of some kind, or glue again. Only before the
    /// network is [spawned](Self::spawn): returns false, and changes
    /// nothing, after, or if there is no such bond. (Afterwards a bond
    /// changes kind by [yielding](Self::yield_to).)
    pub fn set_kind(&mut self, bond: usize, kind: BondKind) -> bool {
        if !self.members.is_empty() || bond >= self.bonds.len() || !sound(kind) {
            return false;
        }
        self.bonds[bond].kind = kind;
        true
    }

    /// Sets every bond's kind from the bond: [`set_kind`](Self::set_kind)
    /// for all of them. Returns how many are not glue.
    pub fn set_kinds(&mut self, mut kind: impl FnMut(&Bond) -> BondKind) -> usize {
        for k in 0..self.bonds.len() {
            let to = kind(&self.bonds[k]);
            self.set_kind(k, to);
        }
        self.bonds
            .iter()
            .filter(|b| b.kind != BondKind::Glue)
            .count()
    }

    /// Has a bond's glue, when it is overloaded, become `kind` holding
    /// `strength` N·s a step, rather than break. `None` breaks outright
    /// again. Yielding to glue is not yielding, and is refused.
    pub fn yield_to(&mut self, bond: usize, to: Option<(BondKind, f32)>) -> bool {
        let ok = match to {
            Some((kind, strength)) => {
                kind != BondKind::Glue && sound(kind) && strength.is_finite() && strength >= 0.0
            }
            None => true,
        };
        if !ok || bond >= self.bonds.len() {
            return false;
        }
        self.bonds[bond].yields = to;
        true
    }

    /// [`yield_to`](Self::yield_to) for every bond, from the bond.
    pub fn yield_where(&mut self, mut to: impl FnMut(&Bond) -> Option<(BondKind, f32)>) {
        for k in 0..self.bonds.len() {
            let y = to(&self.bonds[k]);
            self.yield_to(k, y);
        }
    }

    /// The joint a bond is, if it is one and its pieces are in different
    /// bodies.
    pub fn joint_of(&self, bond: usize) -> Option<JointId> {
        self.joints.get(&bond).map(|j| j.0)
    }

    /// Makes, moves and removes joints so that every unbroken bond that is
    /// not glue joins the bodies its pieces are in now.
    fn sync_joints(&mut self, world: &mut World) {
        for k in 0..self.bonds.len() {
            let b = self.bonds[k];
            let wanted = match (self.body[b.a], self.body[b.b]) {
                (Some(x), Some(y)) if !b.broken && b.kind != BondKind::Glue && x != y => {
                    Some((x, y))
                }
                _ => None,
            };
            if let Some(&(id, x, y)) = self.joints.get(&k) {
                if wanted == Some((x, y)) && world.joint(id).is_some() {
                    continue;
                }
                world.remove_joint(id);
                self.joints.remove(&k);
            }
            let Some((x, y)) = wanted else {
                continue;
            };
            // Where the face is now: it moves with piece `a`.
            let Some(frame) = self.piece_transform(world, b.a) else {
                continue;
            };
            let at = frame.transform_point(b.at - self.pieces[b.a].centre);
            let joint = match b.kind {
                BondKind::Glue => None,
                BondKind::Pin => Joint::spherical_at_point(world.bodies(), x, y, at),
                BondKind::Hinge { axis } => Joint::revolute_at_point(
                    world.bodies(),
                    x,
                    y,
                    at,
                    frame.transform_vector(axis.normalize()),
                ),
                BondKind::Soft {
                    frequency,
                    damping_ratio,
                } => Joint::fixed_at_point(world.bodies(), x, y, at)
                    .map(|j| j.soft(frequency, damping_ratio)),
                BondKind::Spring { stiffness, damping } => {
                    Joint::spherical_at_point(world.bodies(), x, y, at).map(|j| {
                        Joint::spring(
                            x,
                            y,
                            j.local_anchor_a,
                            j.local_anchor_b,
                            0.0,
                            stiffness,
                            damping,
                        )
                    })
                }
            };
            if let Some(joint) = joint {
                let id = world.add_joint(joint.breakable(b.strength));
                self.joints.insert(k, (id, x, y));
            }
        }
    }

    /// Marks the bonds whose joints the world has broken.
    fn broken_joints(&mut self, world: &World, out: &mut Breakage) {
        for (&k, &(id, _, _)) in &self.joints {
            if world.joint(id).is_some_and(|j| j.broken) && !self.bonds[k].broken {
                self.bonds[k].broken = true;
                out.bonds.push(k);
            }
        }
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    pub fn bonds(&self) -> &[Bond] {
        &self.bonds
    }

    /// The bonds of one piece, by index into [`Self::bonds`].
    pub fn bonds_of(&self, piece: usize) -> &[usize] {
        self.of_piece.get(piece).map_or(&[], |v| v.as_slice())
    }

    /// The body a piece is part of, once the network is in a world.
    pub fn body_of(&self, piece: usize) -> Option<BodyId> {
        self.body.get(piece).copied().flatten()
    }

    /// The pieces of one of the network's bodies.
    pub fn pieces_of(&self, body: BodyId) -> &[usize] {
        self.members.get(&body).map_or(&[], |v| v.as_slice())
    }

    /// The network's bodies.
    pub fn bodies(&self) -> impl Iterator<Item = BodyId> + '_ {
        self.members.keys().copied()
    }

    /// Hold a piece in place (or let it go). Before [`Self::spawn`].
    pub fn set_anchored(&mut self, piece: usize, anchored: bool) {
        if let Some(p) = self.pieces.get_mut(piece) {
            p.anchored = anchored;
        }
    }

    /// Anchor every piece `test` says to, by its centre; how many were.
    pub fn anchor_where(&mut self, mut test: impl FnMut(Vector3) -> bool) -> usize {
        let mut n = 0;
        for p in &mut self.pieces {
            if test(p.centre) {
                p.anchored = true;
                n += 1;
            }
        }
        n
    }

    /// Set the strength of every bond from the two pieces' centres and the
    /// shared area — weak seams, a strong core.
    pub fn set_strengths(&mut self, mut strength: impl FnMut(Vector3, Vector3, f32) -> f32) {
        for b in &mut self.bonds {
            b.strength =
                strength(self.pieces[b.a].centre, self.pieces[b.b].centre, b.area).max(0.0);
        }
    }

    /// The transform of a piece now: where its hull is in the world.
    pub fn piece_transform(&self, world: &World, piece: usize) -> Option<Isometry> {
        let body = world.body(self.body_of(piece)?)?;
        let k = self.members[&self.body_of(piece)?]
            .iter()
            .position(|&p| p == piece)?;
        Some(body.colliders().get(k)?.world_transform(&body.position))
    }

    /// The pieces that still hang together, each group sorted, the groups
    /// in order of their first piece.
    pub fn clusters(&self) -> Vec<Vec<usize>> {
        let all: Vec<usize> = (0..self.pieces.len()).collect();
        self.components(&all)
    }

    /// `pieces` split into the groups intact bonds connect.
    fn components(&self, pieces: &[usize]) -> Vec<Vec<usize>> {
        let inside: BTreeSet<usize> = pieces.iter().copied().collect();
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for &start in &inside {
            if !seen.insert(start) {
                continue;
            }
            let mut group = vec![start];
            let mut at = 0;
            while at < group.len() {
                let p = group[at];
                at += 1;
                for &k in &self.of_piece[p] {
                    let b = &self.bonds[k];
                    if !b.glued() {
                        continue;
                    }
                    let q = if b.a == p { b.b } else { b.a };
                    if inside.contains(&q) && seen.insert(q) {
                        group.push(q);
                    }
                }
            }
            group.sort_unstable();
            out.push(group);
        }
        out
    }

    /// Put the network into `world`: one body for each group of pieces that
    /// hang together, fixed if any of its pieces is anchored. Returns the
    /// bodies.
    pub fn spawn(&mut self, world: &mut World) -> Vec<BodyId> {
        let mut made = Vec::new();
        for group in self.clusters() {
            if group.iter().any(|&p| self.body[p].is_some()) {
                continue;
            }
            let id = self.add_body(world, &group, Isometry::IDENTITY, None, None);
            made.push(id);
        }
        self.sync_joints(world);
        made
    }

    /// A body of `group`. `frame` is the body's transform and `local` gives
    /// each piece's place in it; without `local` the pieces are where they
    /// were made.
    fn add_body(
        &mut self,
        world: &mut World,
        group: &[usize],
        frame: Isometry,
        local: Option<&BTreeMap<usize, Isometry>>,
        from: Option<&RigidBody>,
    ) -> BodyId {
        let anchored = group.iter().any(|&p| self.pieces[p].anchored);
        let mut builder = if anchored {
            RigidBody::fixed()
        } else {
            RigidBody::dynamic()
        }
        .position(frame);
        for &p in group {
            let at = local
                .and_then(|l| l.get(&p).copied())
                .unwrap_or(Isometry::from_translation(self.pieces[p].centre));
            builder = builder.collider(
                Collider::new(Shape::ConvexHull(self.pieces[p].hull.clone()))
                    .transform(at)
                    .density(self.density)
                    .friction(self.friction)
                    .restitution(self.restitution),
            );
        }
        let mut body = builder.build();
        if let Some(old) = from {
            body.linear_damping = old.linear_damping;
            body.angular_damping = old.angular_damping;
            body.gravity_scale = old.gravity_scale;
            body.ccd_enabled = old.ccd_enabled;
            body.can_sleep = old.can_sleep;
            body.user_data = old.user_data;
            if body.is_dynamic() && old.is_dynamic() {
                // The part keeps the motion it had as part of the whole.
                body.angular_velocity = old.angular_velocity;
                body.linear_velocity = old.velocity_at_point(body.world_center_of_mass());
            }
        }
        let moving = body.linear_velocity;
        let id = world.add_body(body);
        self.before.insert(id, moving);
        for &p in group {
            self.body[p] = Some(id);
        }
        self.members.insert(id, group.to_vec());
        id
    }

    /// Break one bond, and split the body it held together if nothing else
    /// does.
    pub fn break_bond(&mut self, world: &mut World, bond: usize) -> Breakage {
        let mut out = Breakage::default();
        if let Some(b) = self.bonds.get_mut(bond)
            && !b.broken
        {
            b.broken = true;
            out.bonds.push(bond);
        }
        self.split(world, &mut out);
        out
    }

    /// Break every bond with a piece centre within `radius` of `centre` (in
    /// world space, as the pieces are now): a blast.
    pub fn break_within(&mut self, world: &mut World, centre: Vector3, radius: f32) -> Breakage {
        let mut out = Breakage::default();
        let near: Vec<bool> = (0..self.pieces.len())
            .map(|p| {
                let at = self
                    .piece_transform(world, p)
                    .map_or(self.pieces[p].centre, |t| t.translation);
                at.distance_to(centre) <= radius
            })
            .collect();
        for (k, b) in self.bonds.iter_mut().enumerate() {
            if !b.broken && (near[b.a] || near[b.b]) {
                b.broken = true;
                out.bonds.push(k);
            }
        }
        self.split(world, &mut out);
        out
    }

    /// Load the bonds as an impulse of `impulse` N·s on `piece` would, and
    /// break what cannot hold it — a blow from something the world does not
    /// simulate.
    pub fn strike(&mut self, world: &mut World, piece: usize, impulse: f32) -> Breakage {
        let mut load = vec![0.0; self.bonds.len()];
        if piece < self.pieces.len() {
            self.spread(piece, impulse.abs(), &mut load);
        }
        self.settle(world, &load)
    }

    /// After a step of `world`: spread this step's contact impulses through
    /// the bonds, break those that could not hold, and split the bodies that
    /// came apart. Call it after every [`World::step_fixed`] (or use
    /// [`Self::step`]): it compares how bodies move now with how they moved
    /// at the last call.
    pub fn update(&mut self, world: &mut World) -> Breakage {
        let mut snapped = Breakage::default();
        self.broken_joints(world, &mut snapped);
        let load = self.contact_loads(world);
        let mut out = match load {
            Some(load) => self.settle(world, &load),
            None => Breakage::default(),
        };
        if !snapped.bonds.is_empty() {
            out.bonds.extend(snapped.bonds);
            out.bonds.sort_unstable();
            self.sync_joints(world);
        }
        self.before = world
            .bodies()
            .iter()
            .filter(|(_, b)| b.is_dynamic())
            .map(|(id, b)| (id, b.linear_velocity))
            .collect();
        out
    }

    /// The load on each bond from this step's contacts; `None` when no
    /// contact could break anything.
    fn contact_loads(&self, world: &World) -> Option<Vec<f32>> {
        if self.members.is_empty() {
            return None;
        }
        // Nothing weaker than this can break: most contacts are dismissed by
        // one comparison.
        let weakest = self
            .bonds
            .iter()
            .filter(|b| b.glued())
            .map(|b| b.strength)
            .fold(f32::INFINITY, f32::min);
        if !weakest.is_finite() {
            return None;
        }
        // All the contact impulse on each moving body this step.
        let mut pushed: BTreeMap<BodyId, f32> = BTreeMap::new();
        let mut strong = false;
        for m in world.contacts().iter() {
            if m.is_sensor || !m.touching {
                continue;
            }
            let j: f32 = m.points.iter().map(|p| p.impulse_magnitude()).sum();
            strong |= j > weakest;
            for id in [m.key.body_a, m.key.body_b] {
                *pushed.entry(id).or_insert(0.0) += j;
            }
        }
        if !strong {
            return None;
        }
        // How much of that changed the body's motion: all of it in a blow,
        // none of it at rest, where it only holds the body up.
        let blow = |id: BodyId| -> f32 {
            let Some(b) = world.body(id).filter(|b| b.is_dynamic()) else {
                return 0.0;
            };
            let Some(before) = self.before.get(&id) else {
                // Not seen before: taken at its word.
                return 1.0;
            };
            let change = (b.linear_velocity - *before).length() * b.mass();
            let total = pushed.get(&id).copied().unwrap_or(0.0);
            if total > 0.0 {
                (change / total).min(1.0)
            } else {
                0.0
            }
        };
        let mut load = vec![0.0; self.bonds.len()];
        let mut any = false;
        for m in world.contacts().iter() {
            if m.is_sensor || !m.touching {
                continue;
            }
            let j: f32 = m.points.iter().map(|p| p.impulse_magnitude()).sum();
            let j = j * blow(m.key.body_a).max(blow(m.key.body_b));
            if !(j > weakest) {
                continue;
            }
            for (body, collider) in [
                (m.key.body_a, m.key.collider_a),
                (m.key.body_b, m.key.collider_b),
            ] {
                if let Some(&p) = self
                    .members
                    .get(&body)
                    .and_then(|ps| ps.get(collider as usize))
                {
                    self.spread(p, j, &mut load);
                    any = true;
                }
            }
        }
        any.then_some(load)
    }

    /// One fixed step of `world`, then [`Self::update`].
    pub fn step(&mut self, world: &mut World) -> Breakage {
        world.step_fixed();
        self.update(world)
    }

    /// Add to `load` what an impulse `j` on `piece` puts on each bond.
    fn spread(&self, piece: usize, j: f32, load: &mut [f32]) {
        // Levels outward from the piece over intact bonds.
        let mut level: BTreeMap<usize, usize> = BTreeMap::new();
        level.insert(piece, 0);
        let mut order = vec![piece];
        let mut at = 0;
        while at < order.len() {
            let p = order[at];
            at += 1;
            let d = level[&p];
            for &k in &self.of_piece[p] {
                let b = &self.bonds[k];
                if !b.glued() {
                    continue;
                }
                let q = if b.a == p { b.b } else { b.a };
                if let std::collections::btree_map::Entry::Vacant(e) = level.entry(q) {
                    e.insert(d + 1);
                    order.push(q);
                }
            }
        }
        let depth = order.iter().map(|p| level[p]).max().unwrap_or(0);
        if depth == 0 {
            return;
        }
        // Mass and anchoring at each level, then of everything beyond it.
        let mut mass = vec![0.0f32; depth + 2];
        let mut anchored = vec![false; depth + 2];
        for &p in &order {
            mass[level[&p]] += self.pieces[p].mass;
            anchored[level[&p]] |= self.pieces[p].anchored;
        }
        let total: f32 = mass.iter().sum();
        let whole_anchored = anchored.iter().any(|a| *a);
        for d in (0..=depth).rev() {
            mass[d] += mass[d + 1];
            anchored[d] = anchored[d] || anchored[d + 1];
        }
        // The bonds from each level to the next, and their area.
        let mut area = vec![0.0f32; depth + 1];
        let mut cut: Vec<(usize, usize)> = Vec::new();
        for &p in &order {
            let d = level[&p];
            for &k in &self.of_piece[p] {
                let b = &self.bonds[k];
                if !b.glued() || b.a != p && b.b != p {
                    continue;
                }
                let q = if b.a == p { b.b } else { b.a };
                if level.get(&q) == Some(&(d + 1)) {
                    area[d] += b.area;
                    cut.push((k, d));
                }
            }
        }
        for (k, d) in cut {
            // What lies past level `d` is `mass[d + 1]`.
            let share = if anchored[d + 1] {
                1.0
            } else if whole_anchored || total <= 0.0 {
                // The anchor is behind: it takes the blow, and what hangs
                // beyond is only carried along.
                0.0
            } else {
                mass[d + 1] / total
            };
            if area[d] > 0.0 {
                load[k] += j * share * self.falloff.powi(d as i32) * self.bonds[k].area / area[d];
            }
        }
    }

    /// Break the bonds loaded past their strength, and split.
    fn settle(&mut self, world: &mut World, load: &[f32]) -> Breakage {
        let mut out = Breakage::default();
        for (k, b) in self.bonds.iter_mut().enumerate() {
            if !b.glued() || !(load[k] > b.strength) {
                continue;
            }
            match b.yields.take() {
                // The glue has gone; what was under it holds on.
                Some((kind, strength)) => {
                    b.kind = kind;
                    b.strength = strength;
                    out.yielded.push(k);
                }
                None => {
                    b.broken = true;
                    out.bonds.push(k);
                }
            }
        }
        self.split(world, &mut out);
        out
    }

    /// Replace each body whose pieces no longer hang together.
    fn split(&mut self, world: &mut World, out: &mut Breakage) {
        let touched: BTreeSet<BodyId> = out
            .bonds
            .iter()
            .chain(&out.yielded)
            .filter_map(|&k| self.body[self.bonds[k].a])
            .collect();
        for id in touched {
            let Some(pieces) = self.members.get(&id).cloned() else {
                continue;
            };
            let parts = self.components(&pieces);
            if parts.len() < 2 {
                continue;
            }
            let Some(old) = world.remove_body(id) else {
                continue;
            };
            self.members.remove(&id);
            let local: BTreeMap<usize, Isometry> = pieces
                .iter()
                .zip(old.colliders())
                .map(|(&p, c)| (p, c.local_transform))
                .collect();
            let mut created = Vec::new();
            for part in parts {
                let new = self.add_body(world, &part, old.position, Some(&local), Some(&old));
                created.push((new, part));
            }
            out.splits.push(Split {
                removed: id,
                created,
            });
        }
        self.sync_joints(world);
    }
}

/// Whether a kind's numbers can be simulated.
fn sound(kind: BondKind) -> bool {
    let ok = |x: f32| x.is_finite() && x >= 0.0;
    match kind {
        BondKind::Glue | BondKind::Pin => true,
        BondKind::Hinge { axis } => {
            let l = axis.length();
            l.is_finite() && l > 1e-6
        }
        BondKind::Soft {
            frequency,
            damping_ratio,
        } => ok(frequency) && frequency > 0.0 && ok(damping_ratio),
        BondKind::Spring { stiffness, damping } => ok(stiffness) && ok(damping),
    }
}

/// The face two hulls share — the polygon of each one's vertices that lie
/// on the other, in the plane they meet in: its area, its middle and the
/// direction across it. `None` when they do not meet in a face.
fn shared_face(a: &ConvexHull, b: &ConvexHull, eps: f32) -> Option<(f32, Vector3, Vector3)> {
    let on = |h: &ConvexHull, p: Vector3| h.faces.iter().all(|f| f.normal.dot(p) - f.offset <= eps);
    let mut pts: Vec<Vector3> = a.vertices.iter().copied().filter(|&p| on(b, p)).collect();
    pts.extend(b.vertices.iter().copied().filter(|&p| on(a, p)));
    if pts.len() < 3 {
        return None;
    }
    // The plane: a face of either hull all the points lie in.
    let normal = a
        .faces
        .iter()
        .chain(&b.faces)
        .find(|f| {
            pts.iter()
                .all(|p| (f.normal.dot(*p) - f.offset).abs() <= 2.0 * eps)
        })
        .map(|f| f.normal);
    let Some(n) = normal else {
        // Overlapping, or touching along an edge: not a glued face.
        return None;
    };
    let u = if n.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let u = (u - n * u.dot(n)).normalize();
    let v = n.cross(u);
    let mut flat: Vec<[f32; 2]> = pts.iter().map(|p| [p.dot(u), p.dot(v)]).collect();
    flat.sort_by(|p, q| p[0].total_cmp(&q[0]).then(p[1].total_cmp(&q[1])));
    flat.dedup_by(|p, q| (p[0] - q[0]).abs() <= eps && (p[1] - q[1]).abs() <= eps);
    if flat.len() < 3 {
        return None;
    }
    // Andrew's monotone chain, then the shoelace formula.
    let cross = |o: [f32; 2], p: [f32; 2], q: [f32; 2]| {
        (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0])
    };
    let mut hull: Vec<[f32; 2]> = Vec::with_capacity(flat.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &[f32; 2]>> = if pass == 0 {
            Box::new(flat.iter())
        } else {
            Box::new(flat.iter().rev())
        };
        for &p in it {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    let mut twice = 0.0;
    for i in 0..hull.len() {
        let (p, q) = (hull[i], hull[(i + 1) % hull.len()]);
        twice += p[0] * q[1] - p[1] * q[0];
    }
    let area = twice.abs() * 0.5;
    // A sliver is an edge, not a face.
    if !(area > eps * eps) {
        return None;
    }
    // The middle of the polygon's corners, back in space.
    let mut mid = [0.0f32; 2];
    for p in &hull {
        mid[0] += p[0] / hull.len() as f32;
        mid[1] += p[1] / hull.len() as f32;
    }
    let height = pts.iter().map(|p| p.dot(n)).sum::<f32>() / pts.len() as f32;
    Some((area, u * mid[0] + v * mid[1] + n * height, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box from `lo` to `hi`.
    fn brick(lo: [f32; 3], hi: [f32; 3]) -> Vec<Vector3> {
        (0..8)
            .map(|i| {
                Vector3::new(
                    if i & 1 == 0 { lo[0] } else { hi[0] },
                    if i & 2 == 0 { lo[1] } else { hi[1] },
                    if i & 4 == 0 { lo[2] } else { hi[2] },
                )
            })
            .collect()
    }

    /// `n` unit cubes in a row along x, starting at x = 0.
    fn row(n: usize) -> Vec<Vec<Vector3>> {
        (0..n)
            .map(|i| brick([i as f32, 0.0, 0.0], [i as f32 + 1.0, 1.0, 1.0]))
            .collect()
    }

    #[test]
    fn bonds_are_where_faces_are_shared_and_as_large() {
        // A 2 x 1 x 1 brick with two unit cubes on it, and one apart.
        let pieces = vec![
            brick([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
            brick([0.0, 1.0, 0.0], [1.0, 2.0, 1.0]),
            brick([1.0, 1.0, 0.0], [2.0, 2.0, 0.5]),
            brick([5.0, 0.0, 0.0], [6.0, 1.0, 1.0]),
            // Touching the first along an edge only.
            brick([2.0, 1.0, 0.0], [3.0, 2.0, 1.0]),
        ];
        let net = GlueNetwork::from_pieces(&pieces, &GlueSettings::default());
        let found: Vec<(usize, usize, f32)> =
            net.bonds().iter().map(|b| (b.a, b.b, b.area)).collect();
        let want = [(0, 1, 1.0), (0, 2, 0.5), (1, 2, 0.5), (2, 4, 0.5)];
        assert_eq!(found.len(), want.len(), "{found:?}");
        for (f, w) in found.iter().zip(want) {
            assert_eq!((f.0, f.1), (w.0, w.1));
            assert!((f.2 - w.2).abs() < 1e-4, "{f:?} against {w:?}");
        }
        assert!((net.bonds()[0].strength - 2000.0).abs() < 1e-2);
        assert!((net.pieces()[0].mass - 2000.0).abs() < 1.0);
        assert_eq!(net.clusters(), vec![vec![0, 1, 2, 4], vec![3]]);
    }

    #[test]
    fn staggered_bricks_bond_by_their_overlap() {
        // A brick over the joint between two: half its face on each.
        let pieces = vec![
            brick([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
            brick([2.0, 0.0, 0.0], [4.0, 1.0, 1.0]),
            brick([1.0, 1.0, 0.0], [3.0, 2.0, 1.0]),
        ];
        let net = GlueNetwork::from_pieces(&pieces, &GlueSettings::default());
        let areas: Vec<f32> = net.bonds().iter().map(|b| b.area).collect();
        assert_eq!(areas.len(), 3);
        for a in areas {
            assert!((a - 1.0).abs() < 1e-4, "{a}");
        }
    }

    #[test]
    fn glued_pieces_are_one_body_that_falls_as_one() {
        let mut world = World::new();
        let mut net = GlueNetwork::from_pieces(&row(4), &GlueSettings::default());
        let bodies = net.spawn(&mut world);
        assert_eq!(bodies.len(), 1);
        let b = world.body(bodies[0]).unwrap();
        assert_eq!(b.colliders().len(), 4);
        assert!((b.mass() - 4000.0).abs() < 1.0);
        assert!((b.world_center_of_mass() - Vector3::new(2.0, 0.5, 0.5)).length() < 1e-3);
        for _ in 0..30 {
            assert!(net.step(&mut world).is_empty());
        }
        // Half a second of free fall, with no spin.
        let b = world.body(bodies[0]).unwrap();
        let fall = b.translation().y;
        assert!((fall + 0.5 * 9.81 * 0.25).abs() < 0.05, "{fall}");
        assert!(b.angular_velocity.length() < 1e-4);
        let t = net.piece_transform(&world, 3).unwrap();
        assert!((t.translation - Vector3::new(3.5, 0.5 + fall, 0.5)).length() < 1e-3);
    }

    #[test]
    fn a_broken_bond_splits_the_body_and_keeps_its_motion() {
        let mut world = World::zero_gravity();
        let mut net = GlueNetwork::from_pieces(&row(4), &GlueSettings::default());
        let id = net.spawn(&mut world)[0];
        // Spinning about z through the centre, and drifting.
        let spin = Vector3::new(0.0, 0.0, 2.0);
        {
            let b = world.body_mut(id).unwrap();
            b.set_angular_velocity(spin);
            b.set_linear_velocity(Vector3::new(1.0, 0.0, 0.0));
        }
        let before = momentum(&world);
        // The middle bond: two halves.
        let out = net.break_bond(&mut world, 1);
        assert_eq!(out.bonds, [1]);
        assert_eq!(out.splits.len(), 1);
        assert_eq!(out.splits[0].removed, id);
        let parts: Vec<&Vec<usize>> = out.splits[0].created.iter().map(|c| &c.1).collect();
        assert_eq!(parts, [&vec![0, 1], &vec![2, 3]]);
        assert!(world.body(id).is_none());
        assert_eq!(world.body_count(), 2);
        // Each half moves as its part of the whole did.
        for (body, part) in &out.splits[0].created {
            let b = world.body(*body).unwrap();
            let com = b.world_center_of_mass();
            let want = Vector3::new(1.0, 0.0, 0.0) + spin.cross(com - Vector3::new(2.0, 0.5, 0.5));
            assert!((b.linear_velocity - want).length() < 1e-4);
            assert!((b.angular_velocity - spin).length() < 1e-6);
            assert_eq!(net.pieces_of(*body), part.as_slice());
            assert_eq!(net.body_of(part[0]), Some(*body));
        }
        // Linear momentum is what it was.
        let after = momentum(&world);
        assert!((before - after).length() < 1e-2 * before.length());
        // Breaking it again does nothing.
        assert!(net.break_bond(&mut world, 1).is_empty());
        // A bond inside a half leaves one piece on its own.
        let out = net.break_bond(&mut world, 0);
        assert_eq!(world.body_count(), 3);
        assert_eq!(out.splits[0].created.len(), 2);
    }

    fn momentum(world: &World) -> Vector3 {
        world
            .bodies()
            .iter()
            .fold(Vector3::ZERO, |a, (_, b)| a + b.linear_velocity * b.mass())
    }

    #[test]
    fn load_spreads_by_the_mass_beyond_each_bond() {
        // Five cubes in a row, struck at the end: the bond after the first
        // carries four fifths, then three, two, one.
        let mut world = World::zero_gravity();
        let mut net = GlueNetwork::from_pieces(&row(5), &GlueSettings::default());
        net.spawn(&mut world);
        let mut load = vec![0.0; 4];
        net.spread(0, 10.0, &mut load);
        for (k, want) in [8.0, 6.0, 4.0, 2.0].into_iter().enumerate() {
            assert!((load[k] - want).abs() < 1e-4, "{load:?}");
        }
        // Struck in the middle: two fifths go each way.
        let mut load = vec![0.0; 4];
        net.spread(2, 10.0, &mut load);
        for (k, want) in [2.0, 4.0, 4.0, 2.0].into_iter().enumerate() {
            assert!((load[k] - want).abs() < 1e-4, "{load:?}");
        }
        // Anchored at the far end, every bond up to the anchor carries it
        // all; anchored at the near end, none does.
        net.set_anchored(4, true);
        let mut load = vec![0.0; 4];
        net.spread(0, 10.0, &mut load);
        assert!(load.iter().all(|l| (l - 10.0).abs() < 1e-4), "{load:?}");
        let mut load = vec![0.0; 4];
        net.spread(4, 10.0, &mut load);
        assert!(load.iter().all(|l| *l == 0.0), "{load:?}");
        // With a falloff, less with each bond passed.
        net.falloff = 0.5;
        let mut load = vec![0.0; 4];
        net.spread(0, 8.0, &mut load);
        assert_eq!(load, [8.0, 4.0, 2.0, 1.0]);
    }

    #[test]
    fn a_strike_breaks_the_bonds_it_overloads() {
        let settings = GlueSettings {
            strength: 5.0,
            ..Default::default()
        };
        let mut world = World::zero_gravity();
        let mut net = GlueNetwork::from_pieces(&row(5), &settings);
        net.spawn(&mut world);
        // 7 on the end: 5.6 and 4.2 pass the first two bonds; only the
        // first is over 5.
        let out = net.strike(&mut world, 0, 7.0);
        assert_eq!(out.bonds, [0]);
        assert_eq!(world.body_count(), 2);
        assert_eq!(net.clusters(), vec![vec![0], vec![1, 2, 3, 4]]);
        // Too little breaks nothing.
        assert!(net.strike(&mut world, 1, 5.0).is_empty());
    }

    /// The test the whole thing is for: a wall stands on the ground until a
    /// ball hits it, and then the part that was hit comes off.
    #[test]
    fn a_ball_breaks_a_wall_that_stood() {
        let mut world = World::new();
        world.add_body(RigidBody::fixed().shape(Shape::half_space(Vector3::UP)));
        // 6 wide, 4 high, bricks 0.5 x 0.25 x 0.25, staggered.
        let mut bricks = Vec::new();
        for y in 0..4 {
            let shift = if y % 2 == 0 { 0.0 } else { 0.25 };
            for x in 0..6 {
                let x0 = x as f32 * 0.5 + shift - 1.5;
                let y0 = y as f32 * 0.25;
                bricks.push(brick([x0, y0, -0.125], [x0 + 0.5, y0 + 0.25, 0.125]));
            }
        }
        let settings = GlueSettings {
            strength: 400.0,
            density: 2000.0,
            ..Default::default()
        };
        let mut net = GlueNetwork::from_pieces(&bricks, &settings);
        assert_eq!(net.pieces().len(), 24);
        assert_eq!(net.clusters().len(), 1);
        net.spawn(&mut world);

        // It stands: a second on the ground breaks nothing.
        for _ in 0..60 {
            let out = net.step(&mut world);
            assert!(out.is_empty(), "the wall broke standing: {out:?}");
        }
        assert_eq!(net.clusters().len(), 1);

        // A 100 kg ball at 4 m/s into its middle: slow enough not to be
        // through the wall in a step.
        let ball = world.add_body(
            RigidBody::dynamic()
                .shape(Shape::ball(0.15))
                .mass(100.0)
                .translation(Vector3::new(0.1, 0.6, 0.6))
                .linear_velocity(Vector3::new(0.0, 0.0, -4.0))
                .ccd(true),
        );
        let mut broke = 0;
        let whole = world.body_count();
        for _ in 0..90 {
            broke += net.step(&mut world).bonds.len();
        }
        assert!(broke > 0, "nothing broke");
        let clusters = net.clusters();
        assert!(clusters.len() > 1, "the wall is still whole");
        assert_eq!(world.body_count(), whole + clusters.len() - 1);
        // Every piece is in exactly one body, and the world agrees.
        let mut seen = vec![false; 24];
        for id in net.bodies() {
            let b = world
                .body(id)
                .expect("a body of the network is in the world");
            assert_eq!(b.colliders().len(), net.pieces_of(id).len());
            for &p in net.pieces_of(id) {
                assert!(!seen[p]);
                seen[p] = true;
                assert!(b.translation().length().is_finite());
            }
        }
        assert!(seen.iter().all(|s| *s));
        assert_eq!(net.bodies().count(), clusters.len());
        // The ball lost speed to the wall, and nothing went through the
        // ground.
        assert!(world.body(ball).unwrap().linear_velocity.z > -3.0);
        for p in 0..24 {
            assert!(net.piece_transform(&world, p).unwrap().translation.y > -0.2);
        }
    }

    #[test]
    fn anchored_pieces_hold_what_is_glued_to_them() {
        let mut world = World::new();
        let mut net = GlueNetwork::from_pieces(&row(4), &GlueSettings::default());
        assert_eq!(net.anchor_where(|c| c.x < 1.0), 1);
        let id = net.spawn(&mut world)[0];
        assert!(world.body(id).unwrap().is_fixed());
        for _ in 0..30 {
            net.step(&mut world);
        }
        assert_eq!(world.body(id).unwrap().translation().y, 0.0);
        // Cut loose, the far part falls and the anchored part stays.
        let out = net.break_bond(&mut world, 1);
        let (held, loose) = (out.splits[0].created[0].0, out.splits[0].created[1].0);
        assert!(world.body(held).unwrap().is_fixed());
        assert!(world.body(loose).unwrap().is_dynamic());
        for _ in 0..30 {
            net.step(&mut world);
        }
        assert_eq!(world.body(held).unwrap().translation().y, 0.0);
        assert!(world.body(loose).unwrap().translation().y < -0.5);
    }

    #[test]
    fn a_blast_frees_the_pieces_near_it() {
        let mut world = World::zero_gravity();
        let mut net = GlueNetwork::from_pieces(&row(6), &GlueSettings::default());
        net.spawn(&mut world);
        let out = net.break_within(&mut world, Vector3::new(0.5, 0.5, 0.5), 1.2);
        // Pieces 0 and 1 are within reach: bonds 0-1 and 1-2 go.
        assert_eq!(out.bonds, [0, 1]);
        assert_eq!(net.clusters(), vec![vec![0], vec![1], vec![2, 3, 4, 5]]);
        assert_eq!(world.body_count(), 3);
    }

    /// A fractured cube: its pieces fill it, and all hang together.
    #[cfg(not(threers_lean))]
    #[test]
    fn a_voronoi_fracture_glues_into_one_body() {
        use threers::geometry_nodes::{modeling::voronoi_fracture, Geometry, Mesh};
        let corners = brick([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]);
        let cube = Mesh::new(
            corners,
            &[
                vec![0, 2, 3, 1],
                vec![4, 5, 7, 6],
                vec![0, 1, 5, 4],
                vec![2, 6, 7, 3],
                vec![0, 4, 6, 2],
                vec![1, 3, 7, 5],
            ],
        );
        // Seeds scattered by a fixed recurrence.
        let mut state = 12345u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as f32 / (1u32 << 24) as f32 * 1.8 - 0.9
        };
        let seeds: Vec<Vector3> = (0..12)
            .map(|_| Vector3::new(next(), next(), next()))
            .collect();
        let fractured = voronoi_fracture(&Geometry::from_mesh(cube), &seeds);
        let settings = GlueSettings {
            tolerance: 1e-3,
            ..Default::default()
        };
        let mut net = GlueNetwork::from_fracture(&fractured, &settings);
        assert_eq!(net.pieces().len(), 12);
        let mass: f32 = net.pieces().iter().map(|p| p.mass).sum();
        assert!((mass - 8000.0).abs() < 8.0, "{mass}");
        assert_eq!(net.clusters().len(), 1, "{:?}", net.clusters());
        // Every cell has a neighbour, and each shared face is counted once:
        // the area glued is what the cuts inside the cube expose.
        assert!((0..12).all(|p| !net.bonds_of(p).is_empty()));
        let glued: f32 = net.bonds().iter().map(|b| b.area).sum();
        let hulls: f32 = net
            .pieces()
            .iter()
            .map(|p| {
                p.hull
                    .faces
                    .iter()
                    .map(|f| {
                        let [a, b, c] = f.indices.map(|i| p.hull.vertices[i as usize]);
                        (b - a).cross(c - a).length() * 0.5
                    })
                    .sum::<f32>()
            })
            .sum();
        // All the pieces' faces: the cube's outside once, each cut twice.
        assert!(
            (hulls - 24.0 - 2.0 * glued).abs() < 0.05 * hulls,
            "{hulls} {glued}"
        );
        let mut world = World::zero_gravity();
        assert_eq!(net.spawn(&mut world).len(), 1);
    }

    #[test]
    fn degenerate_pieces_are_left_out() {
        let flat = vec![
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 1.0, 0.0),
        ];
        let bad = vec![Vector3::new(f32::NAN, 0.0, 0.0); 8];
        let mut pieces = row(2);
        pieces.insert(1, flat);
        pieces.push(bad);
        pieces.push(Vec::new());
        let net = GlueNetwork::from_pieces(&pieces, &GlueSettings::default());
        assert_eq!(net.pieces().len(), 2);
        assert_eq!(net.bonds().len(), 1);
        let mut world = World::new();
        let mut empty = GlueNetwork::from_pieces(&[], &GlueSettings::default());
        assert!(empty.spawn(&mut world).is_empty());
        assert!(empty.update(&mut world).is_empty());
        assert!(empty.strike(&mut world, 3, 1.0).is_empty());
    }
    // ---- bonds that are not glue ------------------------------------------

    #[test]
    fn a_bond_knows_its_face() {
        let net = GlueNetwork::from_pieces(&row(3), &GlueSettings::default());
        let b = net.bonds()[1];
        assert!(
            (b.at - Vector3::new(2.0, 0.5, 0.5)).length() < 1e-5,
            "{:?}",
            b.at
        );
        assert!((b.normal - Vector3::new(1.0, 0.0, 0.0)).length() < 1e-5);
        assert_eq!(b.kind, BondKind::Glue);
        assert_eq!(b.yields, None);
    }

    #[test]
    fn a_hinged_piece_swings_about_its_hinge() {
        let mut world = World::new();
        let mut net = GlueNetwork::from_pieces(&row(2), &GlueSettings::default());
        net.set_anchored(0, true);
        let z = Vector3::new(0.0, 0.0, 1.0);
        assert!(net.set_kind(0, BondKind::Hinge { axis: z }));
        let bodies = net.spawn(&mut world);
        // Two bodies and a joint, not one body.
        assert_eq!(bodies.len(), 2);
        assert_eq!(net.clusters(), [vec![0], vec![1]]);
        let joint = net.joint_of(0).unwrap();
        assert!(world.joint(joint).is_some());
        let hinge = Vector3::new(1.0, 0.5, 0.5);
        let mut lowest = f32::MAX;
        for _ in 0..90 {
            assert!(net.step(&mut world).is_empty());
            let at = net.piece_transform(&world, 1).unwrap();
            // Half a metre from the hinge, in the plane across its axis,
            // and turned only about it.
            assert!(((at.translation - hinge).length() - 0.5).abs() < 0.02);
            assert!(
                (at.translation.z - 0.5).abs() < 0.01,
                "{:?}",
                at.translation
            );
            let turned = at.transform_vector(z);
            assert!((turned - z).length() < 0.03, "{turned:?}");
            lowest = lowest.min(at.translation.y);
        }
        // It has swung down past hanging at 45°.
        assert!(lowest < 0.5 - 0.35, "{lowest}");
        assert_eq!(net.joint_of(0), Some(joint));
    }

    #[test]
    fn a_pinned_piece_turns_any_way_and_a_sprung_one_comes_back() {
        // A pin holds the point and nothing else.
        let mut world = World::zero_gravity();
        let mut net = GlueNetwork::from_pieces(&row(2), &GlueSettings::default());
        net.set_anchored(0, true);
        assert!(net.set_kind(0, BondKind::Pin));
        net.spawn(&mut world);
        let free = net.body_of(1).unwrap();
        world
            .body_mut(free)
            .unwrap()
            .set_angular_velocity(Vector3::new(1.0, 2.0, 3.0));
        let pin = Vector3::new(1.0, 0.5, 0.5);
        for _ in 0..60 {
            net.step(&mut world);
            let at = net.piece_transform(&world, 1).unwrap();
            assert!(((at.translation - pin).length() - 0.5).abs() < 0.02);
        }
        let at = net.piece_transform(&world, 1).unwrap();
        assert!((at.translation - Vector3::new(1.5, 0.5, 0.5)).length() > 0.2);

        // A spring lets the piece go as far as its speed takes it:
        // v·√(m/k).
        let mut world = World::zero_gravity();
        let mut net = GlueNetwork::from_pieces(&row(2), &GlueSettings::default());
        net.set_anchored(0, true);
        let mass = net.pieces()[1].mass;
        let stiffness = 400.0 * mass;
        assert!(net.set_kind(
            0,
            BondKind::Spring {
                stiffness,
                damping: 0.0
            }
        ));
        net.spawn(&mut world);
        let free = net.body_of(1).unwrap();
        world
            .body_mut(free)
            .unwrap()
            .set_linear_velocity(Vector3::new(2.0, 0.0, 0.0));
        let (mut furthest, mut nearest) = (0.0f32, f32::MAX);
        for _ in 0..120 {
            net.step(&mut world);
            let x = net.piece_transform(&world, 1).unwrap().translation.x - 1.5;
            furthest = furthest.max(x);
            nearest = nearest.min(x);
        }
        let want = 2.0 / 20.0;
        assert!(
            (furthest - want).abs() < 0.15 * want,
            "{furthest} against {want}"
        );
        // And it came back through where it started.
        assert!(nearest < 0.0, "{nearest}");
    }

    #[test]
    fn a_joint_bond_breaks_at_its_strength() {
        let run = |strength: f32| {
            let mut world = World::zero_gravity();
            let mut net = GlueNetwork::from_pieces(&row(2), &GlueSettings::default());
            net.set_anchored(0, true);
            net.set_kind(0, BondKind::Pin);
            net.set_strengths(|_, _, _| strength);
            net.spawn(&mut world);
            let free = net.body_of(1).unwrap();
            let mass = net.pieces()[1].mass;
            // Pulled away at 3 m/s: the pin has to give 3·m N·s to stop it.
            world
                .body_mut(free)
                .unwrap()
                .set_linear_velocity(Vector3::new(3.0, 0.0, 0.0));
            let mut broke = Vec::new();
            for _ in 0..30 {
                broke.extend(net.step(&mut world).bonds);
            }
            let x = net.piece_transform(&world, 1).unwrap().translation.x;
            // Whatever held it before, nothing does once the bond has gone.
            if !broke.is_empty() {
                assert_eq!(world.joints().len(), 0);
            }
            (broke, x, net, mass)
        };
        let (broke, x, net, mass) = run(1e9);
        assert!(broke.is_empty());
        assert!((x - 1.5).abs() < 0.05, "{x}");
        assert!(net.joint_of(0).is_some());
        let (broke, _, net, _) = run(0.5 * mass);
        assert_eq!(broke, [0]);
        assert!(net.bonds()[0].broken);
        assert_eq!(net.joint_of(0), None);
        assert_eq!(net.clusters(), [vec![0], vec![1]]);
    }

    #[test]
    fn glue_that_yields_bends_and_then_breaks() {
        let mut world = World::new();
        let mut net = GlueNetwork::from_pieces(&row(3), &GlueSettings::default());
        net.set_anchored(0, true);
        let soft = BondKind::Soft {
            frequency: 8.0,
            damping_ratio: 1.0,
        };
        // The bond at the root holds anything; the next one yields.
        net.set_strengths(|a, _, area| if a.x < 1.0 { 1e9 } else { area });
        assert!(net.yield_to(1, Some((soft, 1e9))));
        net.spawn(&mut world);
        assert_eq!(world.body_count(), 1);
        for _ in 0..5 {
            assert!(net.step(&mut world).is_empty());
        }
        // A blow on the end.
        let out = net.strike(&mut world, 2, 50.0);
        assert_eq!(out.yielded, [1]);
        assert!(out.bonds.is_empty());
        assert_eq!(out.splits.len(), 1);
        assert_eq!(world.body_count(), 2);
        let b = net.bonds()[1];
        assert!(!b.broken && b.kind == soft && b.yields.is_none());
        assert_eq!(b.strength, 1e9);
        assert!(net.joint_of(1).is_some());
        // The end droops on what holds it, and stays on.
        let mut low = f32::MAX;
        for _ in 0..120 {
            assert!(net.step(&mut world).is_empty());
            low = low.min(net.piece_transform(&world, 2).unwrap().translation.y);
        }
        let at = net.piece_transform(&world, 2).unwrap().translation;
        assert!(low < 0.5 - 1e-3, "{low}");
        assert!((at - Vector3::new(2.5, 0.5, 0.5)).length() < 0.3, "{at:?}");
        // The same blow again does nothing to it: it is not glue now.
        assert!(net.strike(&mut world, 2, 50.0).is_empty());
        // Broken outright, the end falls.
        let out = net.break_bond(&mut world, 1);
        assert_eq!(out.bonds, [1]);
        assert_eq!(net.joint_of(1), None);
        for _ in 0..60 {
            net.step(&mut world);
        }
        let at = net.piece_transform(&world, 2).unwrap().translation;
        assert!(at.y < -1.0, "{at:?}");
    }

    #[test]
    fn joints_follow_their_pieces_through_a_split() {
        let mut world = World::zero_gravity();
        let mut net = GlueNetwork::from_pieces(&row(4), &GlueSettings::default());
        let z = Vector3::new(0.0, 0.0, 1.0);
        net.set_kind(2, BondKind::Hinge { axis: z });
        net.spawn(&mut world);
        assert_eq!(world.body_count(), 2);
        let first = net.joint_of(2).unwrap();
        // The body the hinge is on comes apart somewhere else.
        let out = net.break_bond(&mut world, 0);
        assert_eq!(out.splits.len(), 1);
        assert_eq!(world.body_count(), 3);
        let joint = net.joint_of(2).unwrap();
        assert_ne!(joint, first);
        assert!(world.joint(first).is_none());
        let j = world.joint(joint).unwrap();
        assert_eq!(
            (j.body_a, j.body_b),
            (net.body_of(2).unwrap(), net.body_of(3).unwrap())
        );
        // And still holds where it did.
        let end = net.body_of(3).unwrap();
        world
            .body_mut(end)
            .unwrap()
            .set_angular_velocity(Vector3::new(0.0, 0.0, 2.0));
        for _ in 0..60 {
            net.step(&mut world);
        }
        let (a, b) = (
            net.piece_transform(&world, 2).unwrap(),
            net.piece_transform(&world, 3).unwrap(),
        );
        // The face's middle, as each side has it.
        let from_a = a.transform_point(Vector3::new(0.5, 0.0, 0.0));
        let from_b = b.transform_point(Vector3::new(-0.5, 0.0, 0.0));
        assert!((from_a - from_b).length() < 0.02, "{from_a:?} {from_b:?}");
        assert_eq!(world.joints().len(), 1);
    }

    #[test]
    fn kinds_are_set_before_spawning_and_bad_ones_refused() {
        let mut world = World::new();
        let mut net = GlueNetwork::from_pieces(&row(3), &GlueSettings::default());
        assert!(!net.set_kind(9, BondKind::Pin));
        assert!(!net.set_kind(
            0,
            BondKind::Hinge {
                axis: Vector3::new(0.0, 0.0, 0.0)
            }
        ));
        assert!(!net.set_kind(
            0,
            BondKind::Soft {
                frequency: 0.0,
                damping_ratio: 1.0
            }
        ));
        assert!(!net.set_kind(
            0,
            BondKind::Spring {
                stiffness: f32::NAN,
                damping: 0.0
            }
        ));
        assert!(!net.yield_to(0, Some((BondKind::Glue, 1.0))));
        assert!(!net.yield_to(0, Some((BondKind::Pin, f32::NAN))));
        assert!(!net.yield_to(9, None));
        assert!(net.yield_to(0, Some((BondKind::Pin, 1.0))));
        assert!(net.yield_to(0, None));
        assert_eq!(
            net.set_kinds(|b| if b.a == 0 {
                BondKind::Pin
            } else {
                BondKind::Glue
            }),
            1
        );
        net.yield_where(|b| (b.a == 1).then_some((BondKind::Pin, 2.0)));
        assert_eq!(net.bonds()[1].yields, Some((BondKind::Pin, 2.0)));
        net.spawn(&mut world);
        assert_eq!(world.body_count(), 2);
        assert!(!net.set_kind(1, BondKind::Pin));
        assert_eq!(net.bonds()[1].kind, BondKind::Glue);
        assert_eq!(net.joint_of(1), None);
        assert_eq!(net.joint_of(99), None);
    }
}
