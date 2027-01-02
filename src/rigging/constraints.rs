//! Objects held by other objects: aim, parent, limits, springs, paths, and
//! limbs and spines that reach for a goal.
//!
//! A [`Constraints`] is a list of rules, each owned by one object of a
//! [`Scene`] — a joint, a camera, a light, anything. [`Constraints::solve`]
//! applies them in the order they were added, each seeing what the ones
//! before it did, and leaves the scene's world matrices up to date.
//!
//! ```
//! use threers::rigging::{Constraint, Constraints, Up};
//! use threers::{Object3D, Scene, Vector3};
//!
//! let mut scene = Scene::new();
//! let eye = scene.add(Object3D::group());
//! let prey = scene.add(Object3D::group());
//! scene.get_mut(prey).unwrap().position = Vector3::new(3.0, 0.0, 0.0);
//!
//! let mut rules = Constraints::new();
//! rules.add(eye, Constraint::Aim {
//!     target: prey,
//!     axis: Vector3::new(0.0, 0.0, 1.0),
//!     up_axis: Vector3::new(0.0, 1.0, 0.0),
//!     up: Up::World(Vector3::new(0.0, 1.0, 0.0)),
//! });
//! rules.solve(&mut scene, 1.0 / 60.0);
//! let looks = scene.get(eye).unwrap().quaternion * Vector3::new(0.0, 0.0, 1.0);
//! assert!((looks - Vector3::new(1.0, 0.0, 0.0)).length() < 1e-5);
//! ```
//!
//! Rotations are worked out from world matrices, so an object under a parent
//! scaled unevenly is turned only roughly.

use crate::core::ObjectId;
use crate::math::{Matrix4, Quaternion, Vector3};
use crate::scene::Scene;

/// Which way is up for an [`Constraint::Aim`] or a [`Constraint::Path`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Up {
    /// The shortest turn from where the object points now; it may roll.
    Free,
    /// A direction in the world.
    World(Vector3),
    /// Towards another object.
    Object(ObjectId),
}

/// Which space a [`Constraint::Clamp`]'s box is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Space {
    /// The owner's own position, under its parent.
    #[default]
    Local,
    World,
}

/// One rule. The object it moves is its owner, given to [`Constraints::add`].
#[derive(Debug, Clone, PartialEq)]
pub enum Constraint {
    /// Stays at the target, `offset` from it in the world.
    Point { target: ObjectId, offset: Vector3 },
    /// Turns as the target turns, then by `offset`.
    Orient {
        target: ObjectId,
        offset: Quaternion,
    },
    /// Moves and turns as if it were the target's child, at `offset` from
    /// it. [`Constraint::parent`] takes the offset the two have now.
    Parent { target: ObjectId, offset: Matrix4 },
    /// Points its own `axis` at the target, its `up_axis` as near `up` as
    /// that allows.
    Aim {
        target: ObjectId,
        axis: Vector3,
        up_axis: Vector3,
        up: Up,
    },
    /// Keeps its position inside a box.
    Clamp {
        min: Vector3,
        max: Vector3,
        space: Space,
    },
    /// Keeps it no nearer the target than `min` and no further than `max`.
    Distance {
        target: ObjectId,
        min: f32,
        max: f32,
    },
    /// Follows the target on a spring: `stiffness` pulls it there (per
    /// second squared), `damping` slows it (per second). With
    /// `damping = 2 * stiffness.sqrt()` it arrives without overshooting.
    Spring {
        target: ObjectId,
        stiffness: f32,
        damping: f32,
    },
    /// Sits on a line through `points` (in the world), `at` of the way along
    /// it by length: 0 its start, 1 its end; on a closed line it goes round.
    /// With `forward`, that axis of the object follows the line.
    Path {
        points: Vec<Vector3>,
        closed: bool,
        at: f32,
        forward: Option<Vector3>,
        up: Up,
    },
    /// A limb of two bones. The owner is its end (a hand), `mid` the joint
    /// that bends (an elbow) and `root` the one that turns (a shoulder):
    /// the end is brought to the target, or as near as the limb is long, and
    /// the bend points at `pole` if there is one, and stays in its own plane
    /// if not.
    Limb {
        root: ObjectId,
        mid: ObjectId,
        target: ObjectId,
        pole: Option<ObjectId>,
    },
    /// A chain laid along a line: a spine, a tail, a tentacle. The owner is
    /// the first joint and `joints` those after it, each the child of the
    /// one before. The first joint goes to the line's start and each next
    /// one where the line is one bone's length on, so bones keep their
    /// lengths; past the line's end the chain runs on straight. `twist`
    /// turns the chain about itself, that many radians in all by its end.
    Spline {
        joints: Vec<ObjectId>,
        points: Vec<Vector3>,
        twist: f32,
    },
}

impl Constraint {
    /// A [`Constraint::Parent`] that keeps `owner` where it is now against
    /// `target`.
    pub fn parent(scene: &mut Scene, owner: ObjectId, target: ObjectId) -> Constraint {
        scene.update_world();
        let offset = world(scene, target).invert().multiply(&world(scene, owner));
        Constraint::Parent { target, offset }
    }

    /// A [`Constraint::Point`] that keeps the offset the two have now.
    pub fn point(scene: &mut Scene, owner: ObjectId, target: ObjectId) -> Constraint {
        scene.update_world();
        let offset = place(scene, owner) - place(scene, target);
        Constraint::Point { target, offset }
    }

    /// A [`Constraint::Orient`] that keeps the turn the two differ by now.
    pub fn orient(scene: &mut Scene, owner: ObjectId, target: ObjectId) -> Constraint {
        scene.update_world();
        let offset = turn(scene, target).invert() * turn(scene, owner);
        Constraint::Orient { target, offset }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Rule {
    pub(super) owner: ObjectId,
    pub(super) constraint: Constraint,
    pub(super) weight: f32,
    /// A spring's place and speed, once it has moved.
    pub(super) spring: Option<(Vector3, Vector3)>,
}

/// Rules over the objects of a scene, applied in order.
#[derive(Debug, Clone, Default)]
pub struct Constraints {
    pub(super) rules: Vec<Rule>,
}

impl Constraints {
    pub fn new() -> Constraints {
        Constraints::default()
    }

    /// Adds a rule for `owner` at full weight, and returns its number.
    pub fn add(&mut self, owner: ObjectId, constraint: Constraint) -> usize {
        self.rules.push(Rule {
            owner,
            constraint,
            weight: 1.0,
            spring: None,
        });
        self.rules.len() - 1
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// How much of a rule is applied: 0 leaves its owner alone, 1 (the
    /// default) applies it all, and between the two the owner is that far
    /// from where it was to where the rule puts it.
    pub fn set_weight(&mut self, rule: usize, weight: f32) {
        if let Some(r) = self.rules.get_mut(rule) {
            r.weight = weight.clamp(0.0, 1.0);
        }
    }

    /// A rule, to change: a path's `at`, a chain's line.
    pub fn get_mut(&mut self, rule: usize) -> Option<&mut Constraint> {
        self.rules.get_mut(rule).map(|r| &mut r.constraint)
    }

    pub fn get(&self, rule: usize) -> Option<&Constraint> {
        self.rules.get(rule).map(|r| &r.constraint)
    }

    /// Forgets how every spring was moving, so each starts from its owner.
    pub fn reset(&mut self) {
        self.rules.iter_mut().for_each(|r| r.spring = None);
    }

    /// Applies every rule once. `dt` is the seconds since the last time,
    /// which only springs use. A rule whose objects are not in the scene
    /// does nothing.
    pub fn solve(&mut self, scene: &mut Scene, dt: f32) {
        scene.update_world();
        for rule in &mut self.rules {
            if rule.weight > 0.0 && scene.get(rule.owner).is_some() {
                apply(scene, rule, dt);
            }
        }
        scene.update_world();
    }
}

pub(crate) fn world(scene: &Scene, id: ObjectId) -> Matrix4 {
    scene
        .get(id)
        .map_or(Matrix4::identity(), |o| o.matrix_world)
}

fn above(scene: &Scene, id: ObjectId) -> Matrix4 {
    let parent = scene.get(id).and_then(|o| o.parent);
    parent.map_or(Matrix4::identity(), |p| world(scene, p))
}

pub(crate) fn place(scene: &Scene, id: ObjectId) -> Vector3 {
    let e = world(scene, id).elements;
    Vector3::new(e[12], e[13], e[14])
}

pub(crate) fn turn(scene: &Scene, id: ObjectId) -> Quaternion {
    world(scene, id).decompose().1
}

fn refresh(scene: &mut Scene, id: ObjectId) {
    let over = above(scene, id);
    scene.arena.update_world_matrices(id, over);
}

/// Puts an object at a place in the world.
pub(crate) fn set_place(scene: &mut Scene, id: ObjectId, at: Vector3) {
    let local = at.apply_matrix4(&above(scene, id).invert());
    if let Some(o) = scene.get_mut(id) {
        o.position = local;
    }
    refresh(scene, id);
}

/// Turns an object to a rotation in the world.
pub(crate) fn set_turn(scene: &mut Scene, id: ObjectId, to: Quaternion) {
    let over = above(scene, id).decompose().1;
    if let Some(o) = scene.get_mut(id) {
        o.quaternion = (over.invert() * to).normalize();
    }
    refresh(scene, id);
}

fn unit(v: Vector3) -> Option<Vector3> {
    let l = v.length();
    (l > 1e-12 && l.is_finite()).then(|| v * (1.0 / l))
}

fn across(v: Vector3) -> Vector3 {
    let other = if v.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    v.cross(other).normalize()
}

/// The turn that takes `axis` to `way` and `up_axis` as near `up` as it can.
fn facing(axis: Vector3, up_axis: Vector3, way: Vector3, up: Vector3) -> Quaternion {
    let frame = |f: Vector3, u: Vector3| {
        let side = unit(f.cross(u)).unwrap_or_else(|| across(f));
        let u = side.cross(f);
        let mut m = Matrix4::identity();
        for (c, v) in [f, u, side].into_iter().enumerate() {
            m.elements[c * 4..c * 4 + 3].copy_from_slice(&v.to_array());
        }
        Quaternion::from_rotation_matrix(&m)
    };
    (frame(way, up) * frame(axis, up_axis).invert()).normalize()
}

fn up_at(scene: &Scene, up: Up, from: Vector3) -> Option<Vector3> {
    match up {
        Up::Free => None,
        Up::World(v) => unit(v),
        Up::Object(o) => scene.get(o).and_then(|_| unit(place(scene, o) - from)),
    }
}

/// The turn for an object at `from`, now turned `now`, to point `axis` along
/// `way`.
fn aim(
    scene: &Scene,
    now: Quaternion,
    from: Vector3,
    way: Vector3,
    axis: Vector3,
    up_axis: Vector3,
    up: Up,
) -> Quaternion {
    let axis = unit(axis).unwrap_or(Vector3::new(0.0, 0.0, 1.0));
    match up_at(scene, up, from) {
        Some(up) => facing(axis, up_axis, way, up),
        None => (Quaternion::from_unit_vectors((now * axis).normalize(), way) * now).normalize(),
    }
}

/// The place `along` a line by length, and the way the line goes there.
fn on_line(points: &[Vector3], closed: bool, at: f32) -> Option<(Vector3, Vector3)> {
    let mut all: Vec<Vector3> = points.to_vec();
    if closed && all.len() > 1 {
        all.push(all[0]);
    }
    let first = *all.first()?;
    let total: f32 = all.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    if total <= 0.0 {
        return Some((first, Vector3::new(0.0, 0.0, 1.0)));
    }
    let at = if closed {
        at.rem_euclid(1.0)
    } else {
        at.clamp(0.0, 1.0)
    };
    let mut want = at * total;
    let mut last = (first, Vector3::new(0.0, 0.0, 1.0));
    for w in all.windows(2) {
        let l = (w[1] - w[0]).length();
        if l <= 0.0 {
            continue;
        }
        let way = (w[1] - w[0]) * (1.0 / l);
        if want <= l {
            return Some((w[0] + way * want, way));
        }
        want -= l;
        last = (w[1], way);
    }
    Some(last)
}

/// Where a line is `reach` from `from`, going on from `(segment, share)`,
/// and that place on the line. Past its end the line runs on straight.
fn reach_along(
    points: &[Vector3],
    from: Vector3,
    reach: f32,
    start: (usize, f32),
) -> (Vector3, (usize, f32)) {
    let last = points.len() - 2;
    for s in start.0..=last {
        let (a, b) = (points[s], points[s + 1]);
        let d = b - a;
        // |a + d t - from| = reach
        let (qa, qb, qc) = (
            d.dot(d),
            2.0 * d.dot(a - from),
            (a - from).length_sq() - reach * reach,
        );
        if qa <= 0.0 {
            continue;
        }
        let disc = qb * qb - 4.0 * qa * qc;
        if disc < 0.0 {
            continue;
        }
        let t = (-qb + disc.sqrt()) / (2.0 * qa);
        let least = if s == start.0 { start.1 } else { 0.0 };
        if t >= least - 1e-6 && (t <= 1.0 || s == last) {
            return (a + d * t, (s, t.max(least)));
        }
    }
    // The line turns back on itself within a bone's length: go on its end.
    let way = unit(points[last + 1] - points[last]).unwrap_or(Vector3::new(0.0, 1.0, 0.0));
    (from + way * reach, (last, f32::MAX))
}

fn apply(scene: &mut Scene, rule: &mut Rule, dt: f32) {
    let owner = rule.owner;
    let w = rule.weight;
    let here = place(scene, owner);
    let now = turn(scene, owner);
    let has = |scene: &Scene, id: ObjectId| scene.get(id).is_some();
    let move_to = |scene: &mut Scene, to: Vector3| set_place(scene, owner, here.lerp(to, w));
    let turn_to = |scene: &mut Scene, to: Quaternion| set_turn(scene, owner, now.slerp(to, w));
    match &rule.constraint {
        Constraint::Point { target, offset } if has(scene, *target) => {
            let to = place(scene, *target) + *offset;
            move_to(scene, to);
        }
        Constraint::Orient { target, offset } if has(scene, *target) => {
            let to = turn(scene, *target) * *offset;
            turn_to(scene, to);
        }
        Constraint::Parent { target, offset } if has(scene, *target) => {
            let (at, to, _) = world(scene, *target).multiply(offset).decompose();
            turn_to(scene, to);
            move_to(scene, at);
        }
        Constraint::Aim {
            target,
            axis,
            up_axis,
            up,
        } if has(scene, *target) => {
            if let Some(way) = unit(place(scene, *target) - here) {
                let to = aim(scene, now, here, way, *axis, *up_axis, *up);
                turn_to(scene, to);
            }
        }
        Constraint::Clamp { min, max, space } => {
            let (lo, hi) = (min.min(*max), max.max(*min));
            match space {
                Space::World => move_to(scene, here.clamp(lo, hi)),
                Space::Local => {
                    if let Some(o) = scene.get_mut(owner) {
                        o.position = o.position.lerp(o.position.clamp(lo, hi), w);
                    }
                    refresh(scene, owner);
                }
            }
        }
        Constraint::Distance { target, min, max } if has(scene, *target) => {
            let centre = place(scene, *target);
            let off = here - centre;
            let far = off.length();
            let want = far.clamp(min.max(0.0), max.max(min.max(0.0)));
            if want != far {
                let way = unit(off).unwrap_or(Vector3::new(0.0, 1.0, 0.0));
                move_to(scene, centre + way * want);
            }
        }
        Constraint::Spring {
            target,
            stiffness,
            damping,
        } if has(scene, *target) => {
            let goal = place(scene, *target);
            let (mut at, mut speed) = rule.spring.unwrap_or((here, Vector3::ZERO));
            // Small steps, so a stiff spring does not fly apart.
            let steps =
                ((dt.max(0.0) * (stiffness.max(0.0).sqrt() + damping.max(0.0)) * 4.0).ceil()
                    as usize)
                    .clamp(1, 256);
            let h = dt.max(0.0) / steps as f32;
            for _ in 0..steps {
                let pull = (goal - at) * stiffness.max(0.0) - speed * damping.max(0.0);
                speed = speed + pull * h;
                at = at + speed * h;
            }
            if !(at.length_sq().is_finite() && speed.length_sq().is_finite()) {
                (at, speed) = (goal, Vector3::ZERO);
            }
            rule.spring = Some((at, speed));
            move_to(scene, at);
        }
        Constraint::Path {
            points,
            closed,
            at,
            forward,
            up,
        } => {
            if let Some((to, way)) = on_line(points, *closed, *at) {
                move_to(scene, to);
                if let Some(axis) = forward {
                    let q = aim(scene, now, to, way, *axis, Vector3::new(0.0, 1.0, 0.0), *up);
                    turn_to(scene, q);
                }
            }
        }
        Constraint::Limb {
            root,
            mid,
            target,
            pole,
        } if has(scene, *root) && has(scene, *mid) && has(scene, *target) => {
            let goal = here.lerp(place(scene, *target), w);
            let pole = pole.filter(|p| has(scene, *p)).map(|p| place(scene, p));
            limb(scene, *root, *mid, owner, goal, pole);
        }
        Constraint::Spline {
            joints,
            points,
            twist,
        } if points.len() >= 2 && joints.iter().all(|j| has(scene, *j)) => {
            spline(scene, owner, joints, points, *twist, w);
        }
        _ => {}
    }
}

/// Turns `joint` so that what is at `from` in the world comes to `to`.
fn swing(scene: &mut Scene, joint: ObjectId, from: Vector3, to: Vector3) {
    let pivot = place(scene, joint);
    let (Some(a), Some(b)) = (unit(from - pivot), unit(to - pivot)) else {
        return;
    };
    let q = Quaternion::from_unit_vectors(a, b) * turn(scene, joint);
    set_turn(scene, joint, q);
}

pub(super) fn limb(
    scene: &mut Scene,
    root: ObjectId,
    mid: ObjectId,
    end: ObjectId,
    goal: Vector3,
    pole: Option<Vector3>,
) {
    let (a, b, c) = (place(scene, root), place(scene, mid), place(scene, end));
    let (upper, lower) = ((b - a).length(), (c - b).length());
    if upper <= 0.0 || lower <= 0.0 {
        return;
    }
    let Some(way) = unit(goal - a) else { return };
    // Never quite straight or quite folded, so the bend keeps a side.
    let slack = 1e-4 * (upper + lower);
    let far = (goal - a)
        .length()
        .clamp((upper - lower).abs() + slack, upper + lower - slack);
    let along = (upper * upper - lower * lower + far * far) / (2.0 * far);
    let out = (upper * upper - along * along).max(0.0).sqrt();
    let off = |p: Vector3| p - way * p.dot(way);
    let side = pole
        .and_then(|p| unit(off(p - a)))
        .or_else(|| {
            // Where the joint bends now, measured off the line to the end.
            let line = unit(c - a)?;
            let bend = (b - a) - line * (b - a).dot(line);
            let q = Quaternion::from_unit_vectors(line, way);
            unit(off(q * bend))
        })
        .unwrap_or_else(|| across(way));
    let elbow = a + way * along + side * out;
    swing(scene, root, b, elbow);
    let hand = place(scene, end);
    swing(scene, mid, hand, a + way * far);
}

fn spline(
    scene: &mut Scene,
    first: ObjectId,
    joints: &[ObjectId],
    points: &[Vector3],
    twist: f32,
    weight: f32,
) {
    let chain: Vec<ObjectId> = std::iter::once(first)
        .chain(joints.iter().copied())
        .collect();
    let was: Vec<Vector3> = chain.iter().map(|&j| place(scene, j)).collect();
    let mut to = vec![points[0]];
    let mut on = (0, 0.0);
    for k in 1..chain.len() {
        let reach = (was[k] - was[k - 1]).length();
        let (p, next) = reach_along(points, to[k - 1], reach, on);
        to.push(p);
        on = next;
    }
    let to: Vec<Vector3> = (was.iter().zip(&to))
        .map(|(w, t)| w.lerp(*t, weight))
        .collect();
    set_place(scene, first, to[0]);
    for k in 0..chain.len() - 1 {
        let next = place(scene, chain[k + 1]);
        swing(scene, chain[k], next, to[k + 1]);
        if twist != 0.0 {
            let pivot = place(scene, chain[k]);
            if let Some(axis) = unit(to[k + 1] - pivot) {
                let share = twist * weight / (chain.len() - 1) as f32;
                let q = Quaternion::from_axis_angle(axis, share) * turn(scene, chain[k]);
                set_turn(scene, chain[k], q);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;

    fn at(scene: &mut Scene, parent: Option<ObjectId>, p: [f32; 3]) -> ObjectId {
        let mut o = Object3D::group();
        o.position = Vector3::new(p[0], p[1], p[2]);
        match parent {
            Some(parent) => scene.add_to(parent, o),
            None => scene.add(o),
        }
    }

    fn near(a: Vector3, b: Vector3, by: f32) {
        assert!((a - b).length() < by, "{a:?} {b:?}");
    }

    #[test]
    fn a_child_of_a_turned_parent_aims_in_the_world() {
        let mut scene = Scene::new();
        let parent = at(&mut scene, None, [1.0, 2.0, 3.0]);
        scene.get_mut(parent).unwrap().quaternion =
            Quaternion::from_euler_xyz(0.4, -1.1, 0.7).normalize();
        let eye = at(&mut scene, Some(parent), [0.5, 0.0, 0.0]);
        let prey = at(&mut scene, None, [-4.0, 1.0, 6.0]);
        let mut rules = Constraints::new();
        rules.add(
            eye,
            Constraint::Aim {
                target: prey,
                axis: Vector3::new(1.0, 0.0, 0.0),
                up_axis: Vector3::new(0.0, 1.0, 0.0),
                up: Up::World(Vector3::new(0.0, 1.0, 0.0)),
            },
        );
        rules.solve(&mut scene, 0.0);
        let q = turn(&scene, eye);
        let way = (place(&scene, prey) - place(&scene, eye)).normalize();
        near(q * Vector3::new(1.0, 0.0, 0.0), way, 1e-4);
        // Its up is in the plane of the way and the world's up, and not under.
        let up = q * Vector3::new(0.0, 1.0, 0.0);
        assert!(up.y > 0.0);
        assert!(up.dot(way.cross(Vector3::new(0.0, 1.0, 0.0))).abs() < 1e-4);
    }

    #[test]
    fn a_parent_rule_carries_its_owner_as_a_child_would_be() {
        let mut scene = Scene::new();
        let hand = at(&mut scene, None, [1.0, 0.0, 0.0]);
        let cup = at(&mut scene, None, [1.0, 0.5, 0.0]);
        let mut rules = Constraints::new();
        let rule = Constraint::parent(&mut scene, cup, hand);
        rules.add(cup, rule);
        let quarter = Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), 1.5707964);
        scene.get_mut(hand).unwrap().quaternion = quarter;
        scene.get_mut(hand).unwrap().position = Vector3::new(0.0, 2.0, 0.0);
        rules.solve(&mut scene, 0.0);
        near(place(&scene, cup), Vector3::new(-0.5, 2.0, 0.0), 1e-5);
        near(
            turn(&scene, cup) * Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            1e-5,
        );
        // At half weight it goes half way from where it is.
        scene.get_mut(cup).unwrap().position = Vector3::new(1.5, 2.0, 0.0);
        rules.set_weight(0, 0.5);
        rules.solve(&mut scene, 0.0);
        near(place(&scene, cup), Vector3::new(0.5, 2.0, 0.0), 1e-5);
    }

    #[test]
    fn limits_hold_in_their_own_space() {
        let mut scene = Scene::new();
        let parent = at(&mut scene, None, [10.0, 0.0, 0.0]);
        let a = at(&mut scene, Some(parent), [5.0, -3.0, 0.5]);
        let b = at(&mut scene, Some(parent), [5.0, -3.0, 0.5]);
        let far = at(&mut scene, None, [0.0, 10.0, 0.0]);
        let (lo, hi) = (Vector3::new(-1.0, -1.0, -1.0), Vector3::new(1.0, 1.0, 1.0));
        let mut rules = Constraints::new();
        let local = Space::Local;
        rules.add(
            a,
            Constraint::Clamp {
                min: lo,
                max: hi,
                space: local,
            },
        );
        rules.add(
            b,
            Constraint::Clamp {
                min: lo,
                max: hi,
                space: Space::World,
            },
        );
        rules.add(
            far,
            Constraint::Distance {
                target: parent,
                min: 0.0,
                max: 2.0,
            },
        );
        rules.solve(&mut scene, 0.0);
        near(
            scene.get(a).unwrap().position,
            Vector3::new(1.0, -1.0, 0.5),
            1e-6,
        );
        near(place(&scene, b), Vector3::new(1.0, -1.0, 0.5), 1e-5);
        assert!(((place(&scene, far) - place(&scene, parent)).length() - 2.0).abs() < 1e-5);
    }

    /// A damped spring has a closed form: critically damped from rest,
    /// `x(t) = 1 - (1 + ωt) e^(-ωt)`.
    #[test]
    fn a_spring_follows_as_a_damped_spring_does() {
        let mut scene = Scene::new();
        let lead = at(&mut scene, None, [1.0, 0.0, 0.0]);
        let tail = at(&mut scene, None, [0.0, 0.0, 0.0]);
        let mut rules = Constraints::new();
        let omega: f32 = 6.0;
        rules.add(
            tail,
            Constraint::Spring {
                target: lead,
                stiffness: omega * omega,
                damping: 2.0 * omega,
            },
        );
        let dt = 1.0 / 240.0;
        let mut most: f32 = 0.0;
        for step in 1..=240 {
            rules.solve(&mut scene, dt);
            let t = step as f32 * dt;
            let want = 1.0 - (1.0 + omega * t) * (-omega * t).exp();
            most = most.max((place(&scene, tail).x - want).abs());
        }
        assert!(most < 0.01, "{most}");
        assert!(place(&scene, tail).x <= 1.0 + 1e-4);
    }

    #[test]
    fn a_path_is_followed_by_length() {
        let mut scene = Scene::new();
        let car = at(&mut scene, None, [0.0; 3]);
        let mut rules = Constraints::new();
        let points = vec![
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 3.0),
        ];
        let rule = rules.add(
            car,
            Constraint::Path {
                points,
                closed: false,
                at: 0.5,
                forward: Some(Vector3::new(0.0, 0.0, 1.0)),
                up: Up::World(Vector3::new(0.0, 1.0, 0.0)),
            },
        );
        rules.solve(&mut scene, 0.0);
        near(place(&scene, car), Vector3::new(1.0, 0.0, 1.0), 1e-5);
        near(
            turn(&scene, car) * Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            1e-5,
        );
        if let Some(Constraint::Path { at, closed, .. }) = rules.get_mut(rule) {
            (*at, *closed) = (1.25, true);
        }
        rules.solve(&mut scene, 0.0);
        // Closed, it is 4 + √10 round; a quarter of that is past the corner.
        let round = 4.0 + 10f32.sqrt();
        near(
            place(&scene, car),
            Vector3::new(1.0, 0.0, round / 4.0 - 1.0),
            1e-5,
        );
    }

    fn arm(scene: &mut Scene) -> [ObjectId; 3] {
        let base = at(scene, None, [0.3, 0.1, -0.2]);
        scene.get_mut(base).unwrap().quaternion =
            Quaternion::from_euler_xyz(0.3, 0.2, -0.5).normalize();
        let shoulder = at(scene, Some(base), [0.0, 1.0, 0.0]);
        let elbow = at(scene, Some(shoulder), [1.0, 0.1, 0.0]);
        let hand = at(scene, Some(elbow), [0.8, -0.1, 0.0]);
        [shoulder, elbow, hand]
    }

    #[test]
    fn a_limb_reaches_its_goal_and_bends_at_the_pole() {
        let mut scene = Scene::new();
        let [shoulder, elbow, hand] = arm(&mut scene);
        scene.update_world();
        let lengths = |scene: &Scene| {
            (
                (place(scene, elbow) - place(scene, shoulder)).length(),
                (place(scene, hand) - place(scene, elbow)).length(),
            )
        };
        let before = lengths(&scene);
        let root = place(&scene, shoulder);
        let goal = at(&mut scene, None, [0.0; 3]);
        let pole = at(&mut scene, None, [0.0; 3]);
        let mut rules = Constraints::new();
        rules.add(
            hand,
            Constraint::Limb {
                root: shoulder,
                mid: elbow,
                target: goal,
                pole: Some(pole),
            },
        );
        for (g, p) in [
            ([0.9, 0.4, 0.5], [0.0, -5.0, 0.0]),
            ([-0.6, 0.2, -0.9], [0.0, 0.0, 7.0]),
            ([0.2, -0.5, 0.1], [4.0, 4.0, 0.0]),
        ] {
            let (g, p) = (
                root + Vector3::new(g[0], g[1], g[2]),
                Vector3::new(p[0], p[1], p[2]),
            );
            scene.get_mut(goal).unwrap().position = g;
            scene.get_mut(pole).unwrap().position = p;
            rules.solve(&mut scene, 0.0);
            near(place(&scene, hand), g, 2e-4);
            near(place(&scene, shoulder), root, 1e-5);
            let after = lengths(&scene);
            assert!((after.0 - before.0).abs() < 1e-4 && (after.1 - before.1).abs() < 1e-4);
            // The elbow is in the plane of shoulder, goal and pole, on the
            // pole's side.
            let way = (g - root).normalize();
            let off = |v: Vector3| v - way * v.dot(way);
            let (bend, want) = (off(place(&scene, elbow) - root), off(p - root));
            assert!(bend.normalize().dot(want.normalize()) > 0.9999);
        }
        // Out of reach, it points at the goal at full stretch.
        let g = root + Vector3::new(0.0, 0.0, 50.0);
        scene.get_mut(goal).unwrap().position = g;
        rules.solve(&mut scene, 0.0);
        let reach = (place(&scene, hand) - root).length();
        assert!((reach - (before.0 + before.1)).abs() < 1e-3);
        near(
            (place(&scene, hand) - root).normalize(),
            Vector3::new(0.0, 0.0, 1.0),
            2e-2,
        );
    }

    #[test]
    fn a_limb_without_a_pole_keeps_its_bend() {
        let mut scene = Scene::new();
        let [shoulder, elbow, hand] = arm(&mut scene);
        scene.update_world();
        let goal = at(&mut scene, None, [0.0; 3]);
        // The goal is the hand moved along the line from the shoulder: the
        // bend's plane must not turn.
        let (a, b, c) = (
            place(&scene, shoulder),
            place(&scene, elbow),
            place(&scene, hand),
        );
        let plane = (b - a).cross(c - a).normalize();
        scene.get_mut(goal).unwrap().position = a + (c - a) * 0.7;
        let mut rules = Constraints::new();
        rules.add(
            hand,
            Constraint::Limb {
                root: shoulder,
                mid: elbow,
                target: goal,
                pole: None,
            },
        );
        rules.solve(&mut scene, 0.0);
        near(place(&scene, hand), a + (c - a) * 0.7, 2e-4);
        let (b, c) = (place(&scene, elbow), place(&scene, hand));
        assert!((b - a).cross(c - a).normalize().dot(plane) > 0.9999);
    }

    #[test]
    fn a_chain_lies_on_its_line_and_keeps_its_bones() {
        let mut scene = Scene::new();
        let mut chain = vec![at(&mut scene, None, [0.0, 0.0, 0.0])];
        let bones = [0.5, 0.4, 0.45, 0.3, 0.35, 0.25];
        for l in bones {
            let last = *chain.last().unwrap();
            chain.push(at(&mut scene, Some(last), [0.0, l, 0.0]));
        }
        // A quarter circle of radius 1.5 in the xz plane, finely drawn.
        let curve: Vec<Vector3> = (0..=200)
            .map(|i| {
                let a = i as f32 / 200.0 * 1.5707964;
                Vector3::new(1.5 * a.cos(), 0.2, 1.5 * a.sin())
            })
            .collect();
        let mut rules = Constraints::new();
        rules.add(
            chain[0],
            Constraint::Spline {
                joints: chain[1..].to_vec(),
                points: curve.clone(),
                twist: 0.0,
            },
        );
        rules.solve(&mut scene, 0.0);
        near(place(&scene, chain[0]), curve[0], 1e-5);
        for (k, l) in bones.iter().enumerate() {
            let (a, b) = (place(&scene, chain[k]), place(&scene, chain[k + 1]));
            assert!(((b - a).length() - l).abs() < 1e-4, "bone {k}");
            // On the circle, to within the line's own facets.
            let r = (b.x * b.x + b.z * b.z).sqrt();
            assert!((r - 1.5).abs() < 1e-3 && (b.y - 0.2).abs() < 1e-4, "{b:?}");
        }
        // Chords of a circle: the angle the chain has gone round is known.
        let round: f32 = bones.iter().map(|l| 2.0 * (l / 3.0).asin()).sum();
        let tip = place(&scene, *chain.last().unwrap());
        assert!((tip.z.atan2(tip.x) - round).abs() < 2e-3);
    }

    #[test]
    fn a_chain_runs_on_past_the_end_of_its_line_and_twists() {
        let fin_of = |twist: f32| {
            let mut scene = Scene::new();
            let a = at(&mut scene, None, [0.0; 3]);
            let b = at(&mut scene, Some(a), [0.0, 1.0, 0.0]);
            let c = at(&mut scene, Some(b), [0.0, 1.0, 0.0]);
            let fin = at(&mut scene, Some(b), [0.0, 0.0, 0.5]);
            let line = vec![Vector3::new(2.0, 0.0, 0.0), Vector3::new(3.0, 0.0, 0.0)];
            let mut rules = Constraints::new();
            rules.add(
                a,
                Constraint::Spline {
                    joints: vec![b, c],
                    points: line,
                    twist,
                },
            );
            rules.solve(&mut scene, 0.0);
            near(place(&scene, c), Vector3::new(4.0, 0.0, 0.0), 1e-5);
            place(&scene, fin) - place(&scene, b)
        };
        // The fin hangs from the second joint, which carries all the twist.
        let (plain, turned) = (fin_of(0.0), fin_of(1.0));
        assert!(plain.x.abs() < 1e-5 && (plain.length() - 0.5).abs() < 1e-5);
        assert!(turned.x.abs() < 1e-5 && (turned.length() - 0.5).abs() < 1e-5);
        let angle = (plain.dot(turned) / 0.25).acos();
        assert!((angle - 1.0).abs() < 1e-4, "{angle}");
        // About the chain's own way, right-handed.
        assert!(plain.cross(turned).x > 0.0);
    }

    #[test]
    fn rules_whose_objects_are_gone_do_nothing() {
        let mut scene = Scene::new();
        let mut other = Scene::new();
        let a = at(&mut scene, None, [1.0, 2.0, 3.0]);
        let _pad = at(&mut other, None, [0.0; 3]);
        let stranger = at(&mut other, None, [9.0; 3]);
        let mut rules = Constraints::new();
        rules.add(
            a,
            Constraint::Point {
                target: stranger,
                offset: Vector3::ZERO,
            },
        );
        rules.add(
            a,
            Constraint::Spline {
                joints: vec![],
                points: vec![],
                twist: 0.0,
            },
        );
        rules.solve(&mut scene, 0.1);
        near(place(&scene, a), Vector3::new(1.0, 2.0, 3.0), 0.0 + 1e-6);
    }
}
