//! A whole figure posed by a few goals at once.
//!
//! A limb solver moves one limb. A figure that reaches for something with
//! both hands while its feet stay planted has to lean, twist its spine and
//! bend its knees together, and no limb can be solved without the others.
//! [`FullBodyIk`] takes any number of [`Goal`]s on the joints of one
//! skeleton and turns every joint a little, again and again, until all are
//! met as nearly as they can be together (damped least squares over every
//! joint's rotation, and the root's position).
//!
//! ```
//! use threers::rigging::{FullBodyIk, Goal};
//! use threers::{Object3D, Scene, Vector3};
//!
//! let mut scene = Scene::new();
//! let mut joint = |scene: &mut Scene, parent, p: [f32; 3]| {
//!     let mut o = Object3D::group();
//!     o.position = Vector3::new(p[0], p[1], p[2]);
//!     scene.add_to(parent, o)
//! };
//! let top = scene.root;
//! let hips = joint(&mut scene, top, [0.0, 1.0, 0.0]);
//! let chest = joint(&mut scene, hips, [0.0, 0.5, 0.0]);
//! let hand = joint(&mut scene, chest, [0.6, 0.0, 0.0]);
//! let foot = joint(&mut scene, hips, [0.0, -1.0, 0.0]);
//!
//! let mut body = FullBodyIk::new(&mut scene, hips)?;
//! let goals = [
//!     Goal::hold(&scene, foot),                               // stays where it is
//!     Goal::reach(hand, Vector3::new(0.9, 1.0, 0.3)),
//! ];
//! let left = body.solve(&mut scene, &goals);
//! assert!(left < 1e-3);
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

use super::constraints::{place, set_place, set_turn, turn};
use super::{fail, RigError};
use crate::core::ObjectId;
use crate::math::{Quaternion, Vector3};
use crate::scene::Scene;

/// Where a joint should be, and how it should be turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Goal {
    pub joint: ObjectId,
    /// In the world.
    pub target: Vector3,
    /// A rotation in the world for the joint to have too, if any: a palm
    /// flat on a table, a foot flat on the floor.
    pub turn: Option<Quaternion>,
    /// How much this goal counts against the others when they cannot all
    /// be met: 1 as a rule, more for what must not give way.
    pub weight: f32,
}

impl Goal {
    /// The joint brought to a place.
    pub fn reach(joint: ObjectId, target: Vector3) -> Goal {
        Goal {
            joint,
            target,
            turn: None,
            weight: 1.0,
        }
    }

    /// The joint kept where it is now and turned as it is now: a planted
    /// foot. It counts for more than a reach, so that reaching does not
    /// drag it. Update the scene's world matrices first.
    pub fn hold(scene: &Scene, joint: ObjectId) -> Goal {
        Goal {
            joint,
            target: place(scene, joint),
            turn: Some(turn(scene, joint)),
            weight: 4.0,
        }
    }

    pub fn turned(mut self, turn: Quaternion) -> Goal {
        self.turn = Some(turn);
        self
    }

    pub fn weighted(mut self, weight: f32) -> Goal {
        self.weight = weight;
        self
    }
}

/// A skeleton to pose by goals.
#[derive(Debug, Clone)]
pub struct FullBodyIk {
    /// Parents before children; the first is the root.
    joints: Vec<ObjectId>,
    parents: Vec<Option<usize>>,
    /// How readily each joint turns: 1 as a rule, 0 not at all.
    ease: Vec<f32>,
    /// How readily the root moves, against a joint turning: 0 keeps it
    /// where it is.
    pub root_moves: f32,
    /// The most rounds a solve takes.
    pub rounds: usize,
    /// How near is near enough, as a share of the figure's size.
    pub tolerance: f32,
}

impl FullBodyIk {
    /// For `root` and everything under it.
    pub fn new(scene: &mut Scene, root: ObjectId) -> Result<FullBodyIk, RigError> {
        scene.update_world();
        if scene.get(root).is_none() {
            return fail("the skeleton is not in the scene");
        }
        let (mut joints, mut parents) = (Vec::new(), Vec::new());
        let mut stack = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            let Some(o) = scene.get(id) else { continue };
            let n = joints.len();
            joints.push(id);
            parents.push(parent);
            stack.extend(o.children.iter().rev().map(|&c| (c, Some(n))));
        }
        Ok(FullBodyIk {
            ease: vec![1.0; joints.len()],
            joints,
            parents,
            root_moves: 1.0,
            rounds: 60,
            tolerance: 1e-4,
        })
    }

    /// How readily a joint turns against the others: 1 as a rule, less for
    /// a spine that should give only when the arms cannot reach, 0 for a
    /// joint that must not turn.
    pub fn set_ease(&mut self, joint: ObjectId, ease: f32) {
        if let Some(i) = self.joints.iter().position(|&j| j == joint) {
            self.ease[i] = ease.max(0.0);
        }
    }

    pub fn joints(&self) -> &[ObjectId] {
        &self.joints
    }

    /// Poses the skeleton to meet the goals, from the pose it has, and
    /// returns how far it is from them at the end: the largest miss of any
    /// goal's place, in the world's units. Goals on joints that are not of
    /// this skeleton are passed over. Bones keep their lengths: only
    /// rotations change, and the root's position.
    pub fn solve(&mut self, scene: &mut Scene, goals: &[Goal]) -> f32 {
        scene.update_world();
        let index = |j: ObjectId| self.joints.iter().position(|&k| k == j);
        let goals: Vec<(usize, Goal)> = (goals.iter())
            .filter(|g| g.weight > 0.0 && g.target.length_sq().is_finite())
            .filter_map(|g| Some((index(g.joint)?, *g)))
            .filter(|g| scene.get(g.1.joint).is_some())
            .collect();
        if goals.is_empty() || self.joints.iter().any(|&j| scene.get(j).is_none()) {
            return 0.0;
        }
        // Which joints carry each goal: the goal's joint and all above it.
        let carried: Vec<Vec<bool>> = (goals.iter())
            .map(|g| {
                let mut on = vec![false; self.joints.len()];
                let mut at = Some(g.0);
                while let Some(j) = at {
                    on[j] = true;
                    at = self.parents[j];
                }
                on
            })
            .collect();
        let miss = |scene: &Scene| {
            (goals.iter())
                .map(|g| (g.1.target - place(scene, g.1.joint)).length())
                .fold(0.0, f32::max)
        };
        let rows: usize = goals
            .iter()
            .map(|g| if g.1.turn.is_some() { 6 } else { 3 })
            .sum();
        let n = self.joints.len();
        let mut last = f32::INFINITY;
        for _ in 0..self.rounds {
            let at: Vec<Vector3> = self.joints.iter().map(|&j| place(scene, j)).collect();
            // The figure's size, to measure steps and nearness by.
            let size = (at.iter())
                .map(|p| (*p - at[0]).length())
                .fold(1e-6, f32::max);
            let now = miss(scene);
            if now <= self.tolerance * size || (last - now).abs() <= 1e-7 * size {
                break;
            }
            last = now;
            // What is wanted, a row of three a goal's place and three its
            // turn; and for each what each joint's turning does to it.
            let mut want = vec![0.0f64; rows];
            // `cols[c]` is one way of moving: (joint or root move, axis).
            let cols = 3 * n + 3;
            let mut jac = vec![vec![0.0f64; cols]; rows];
            let mut row = 0;
            for (g, on) in goals.iter().zip(&carried) {
                let here = at[g.0];
                let w = g.1.weight as f64;
                // No further in one round than a fifth of the figure.
                let mut off = g.1.target - here;
                let far = off.length();
                if far > 0.2 * size {
                    off = off * (0.2 * size / far);
                }
                for (k, c) in off.to_array().into_iter().enumerate() {
                    want[row + k] = c as f64 * w;
                }
                for j in (0..n).filter(|&j| on[j] && j != g.0) {
                    // Turning about `axis` at the joint moves the goal by
                    // `axis × arm`.
                    let arm = here - at[j];
                    for axis in 0..3 {
                        let mut a = [0.0; 3];
                        a[axis] = 1.0;
                        let moved = Vector3::new(a[0], a[1], a[2]).cross(arm).to_array();
                        for k in 0..3 {
                            jac[row + k][3 * j + axis] = moved[k] as f64 * w;
                        }
                    }
                }
                for k in 0..3 {
                    jac[row + k][3 * n + k] = w;
                }
                row += 3;
                if let Some(to) = g.1.turn {
                    let d = (to * turn(scene, g.1.joint).invert()).normalize();
                    let d = if d.w < 0.0 {
                        Quaternion::new(-d.x, -d.y, -d.z, -d.w)
                    } else {
                        d
                    };
                    let v = Vector3::new(d.x, d.y, d.z);
                    let sine = v.length();
                    let angle = 2.0 * sine.atan2(d.w);
                    // Measured in the figure's size, so that a turn counts
                    // with a move; and no more than a third of a radian.
                    let by = if sine > 1e-9 {
                        angle.min(0.35) / sine
                    } else {
                        0.0
                    };
                    let scale = (size * 0.5) as f64 * w;
                    for (k, c) in v.to_array().into_iter().enumerate() {
                        want[row + k] = (c * by) as f64 * scale;
                    }
                    for j in (0..n).filter(|&j| on[j]) {
                        for k in 0..3 {
                            jac[row + k][3 * j + k] = scale;
                        }
                    }
                    row += 3;
                }
            }
            // How readily each way moves.
            let mut ease = vec![0.0f64; cols];
            for j in 0..n {
                for k in 0..3 {
                    ease[3 * j + k] = self.ease[j] as f64;
                }
            }
            for k in 0..3 {
                // A move counts as a turn at the figure's size does.
                ease[3 * n + k] = (self.root_moves.max(0.0) * size * size) as f64;
            }
            // step = E Jᵀ (J E Jᵀ + λ² I)⁻¹ want
            let mut m = vec![vec![0.0f64; rows]; rows];
            for a in 0..rows {
                for b in a..rows {
                    let s: f64 = (0..cols).map(|c| jac[a][c] * ease[c] * jac[b][c]).sum();
                    (m[a][b], m[b][a]) = (s, s);
                }
            }
            let damp = (0.05 * size as f64).powi(2);
            (0..rows).for_each(|a| m[a][a] += damp);
            let Some(y) = solve(m, want) else { break };
            let step: Vec<f64> = (0..cols)
                .map(|c| ease[c] * (0..rows).map(|r| jac[r][c] * y[r]).sum::<f64>())
                .collect();
            if step.iter().any(|s| !s.is_finite()) {
                break;
            }
            // The root moved, then each joint turned, parents first.
            let shift = Vector3::new(
                step[3 * n] as f32,
                step[3 * n + 1] as f32,
                step[3 * n + 2] as f32,
            );
            if shift.length_sq() > 0.0 {
                set_place(scene, self.joints[0], at[0] + shift);
            }
            for j in 0..n {
                let w = Vector3::new(
                    step[3 * j] as f32,
                    step[3 * j + 1] as f32,
                    step[3 * j + 2] as f32,
                );
                let angle = w.length();
                if angle > 1e-9 {
                    let q = Quaternion::from_axis_angle(w * (1.0 / angle), angle);
                    let now = turn(scene, self.joints[j]);
                    set_turn(scene, self.joints[j], q * now);
                }
            }
        }
        scene.update_world();
        miss(scene)
    }
}

/// `m x = b`, or `None` if `m` has no inverse.
fn solve(mut m: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let pivot = (c..n).max_by(|&x, &y| m[x][c].abs().total_cmp(&m[y][c].abs()))?;
        if m[pivot][c].is_nan() || m[pivot][c].abs() < 1e-300 {
            return None;
        }
        m.swap(c, pivot);
        b.swap(c, pivot);
        for r in c + 1..n {
            let f = m[r][c] / m[c][c];
            if f != 0.0 {
                for k in c..n {
                    m[r][k] -= f * m[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    for c in (0..n).rev() {
        let sum: f64 = (c + 1..n).map(|k| m[c][k] * b[k]).sum();
        b[c] = (b[c] - sum) / m[c][c];
    }
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;

    fn joint(scene: &mut Scene, parent: Option<ObjectId>, p: [f32; 3]) -> ObjectId {
        let mut o = Object3D::group();
        o.position = Vector3::new(p[0], p[1], p[2]);
        match parent {
            Some(parent) => scene.add_to(parent, o),
            None => scene.add(o),
        }
    }

    struct Figure {
        hips: ObjectId,
        spine: ObjectId,
        hands: [ObjectId; 2],
        feet: [ObjectId; 2],
        all: Vec<ObjectId>,
    }

    /// A figure 1.7 high: hips, two spine joints, two arms and two legs of
    /// three joints each.
    fn figure(scene: &mut Scene) -> Figure {
        let hips = joint(scene, None, [0.0, 0.95, 0.0]);
        let spine = joint(scene, Some(hips), [0.0, 0.2, 0.0]);
        let chest = joint(scene, Some(spine), [0.0, 0.25, 0.0]);
        let mut all = vec![hips, spine, chest];
        let mut limb = |scene: &mut Scene, from: ObjectId, at: [[f32; 3]; 3]| {
            let a = joint(scene, Some(from), at[0]);
            let b = joint(scene, Some(a), at[1]);
            let c = joint(scene, Some(b), at[2]);
            all.extend([a, b, c]);
            c
        };
        let hands = [1.0f32, -1.0].map(|s| {
            limb(
                scene,
                chest,
                [
                    [0.18 * s, 0.1, 0.0],
                    [0.28 * s, -0.02, 0.0],
                    [0.26 * s, 0.02, 0.0],
                ],
            )
        });
        let feet = [1.0f32, -1.0].map(|s| {
            limb(
                scene,
                hips,
                [
                    [0.1 * s, -0.05, 0.0],
                    [0.0, -0.44, 0.03],
                    [0.0, -0.44, -0.03],
                ],
            )
        });
        scene.update_world();
        Figure {
            hips,
            spine,
            hands,
            feet,
            all,
        }
    }

    fn lengths(scene: &Scene, f: &Figure) -> Vec<f32> {
        (f.all.iter())
            .filter_map(|&j| {
                let p = scene.get(j)?.parent?;
                f.all
                    .contains(&p)
                    .then(|| (place(scene, j) - place(scene, p)).length())
            })
            .collect()
    }

    #[test]
    fn both_hands_reach_while_both_feet_stay() {
        let mut scene = Scene::new();
        let f = figure(&mut scene);
        let before = lengths(&scene, &f);
        let feet = f.feet.map(|j| place(&scene, j));
        let mut body = FullBodyIk::new(&mut scene, f.hips).unwrap();
        assert_eq!(body.joints().len(), 15);
        // Something low and ahead, out of reach without leaning and
        // bending the knees.
        let targets = [Vector3::new(0.25, 0.55, 0.45), Vector3::new(-0.2, 0.5, 0.5)];
        let goals = [
            Goal::hold(&scene, f.feet[0]),
            Goal::hold(&scene, f.feet[1]),
            Goal::reach(f.hands[0], targets[0]),
            Goal::reach(f.hands[1], targets[1]),
        ];
        let left = body.solve(&mut scene, &goals);
        assert!(left < 2e-3, "{left}");
        for k in 0..2 {
            assert!((place(&scene, f.hands[k]) - targets[k]).length() < 2e-3);
            assert!((place(&scene, f.feet[k]) - feet[k]).length() < 2e-3);
        }
        // It had to come down and forward to do it, and no bone changed length.
        let hips = place(&scene, f.hips);
        assert!(hips.y < 0.93 || hips.z > 0.02, "{hips:?}");
        for (a, b) in before.iter().zip(lengths(&scene, &f)) {
            assert!((a - b).abs() < 1e-4, "{a} {b}");
        }
    }

    #[test]
    fn what_cannot_be_reached_is_reached_for_and_nothing_breaks() {
        let mut scene = Scene::new();
        let f = figure(&mut scene);
        let before = lengths(&scene, &f);
        let feet = f.feet.map(|j| place(&scene, j));
        let mut body = FullBodyIk::new(&mut scene, f.hips).unwrap();
        let far = Vector3::new(5.0, 3.0, 0.0);
        let goals = [
            Goal::hold(&scene, f.feet[0]),
            Goal::hold(&scene, f.feet[1]),
            Goal::reach(f.hands[0], far),
        ];
        let start = (far - place(&scene, f.hands[0])).length();
        let left = body.solve(&mut scene, &goals);
        assert!(left.is_finite() && left < start - 0.5, "{left} {start}");
        // The feet count for more, and give little.
        for k in 0..2 {
            assert!((place(&scene, f.feet[k]) - feet[k]).length() < 0.15);
        }
        for (a, b) in before.iter().zip(lengths(&scene, &f)) {
            assert!((a - b).abs() < 1e-3);
        }
        // Nothing to do, and goals that are no one's.
        assert_eq!(body.solve(&mut scene, &[]), 0.0);
        let stranger = joint(&mut scene, None, [0.0; 3]);
        assert_eq!(body.solve(&mut scene, &[Goal::reach(stranger, far)]), 0.0);
        let nowhere = Goal::reach(f.hands[0], Vector3::new(f32::NAN, 0.0, 0.0));
        assert_eq!(body.solve(&mut scene, &[nowhere]), 0.0);
        // A skeleton that is gone: nothing to make, and nothing to solve.
        scene.arena.remove_subtree(stranger);
        assert!(FullBodyIk::new(&mut scene, stranger).is_err());
        scene.arena.remove_subtree(f.hands[0]);
        assert_eq!(body.solve(&mut scene, &goals), 0.0);
    }

    #[test]
    fn a_stiff_spine_gives_less_and_a_held_root_stays() {
        let spine_turn = |ease: f32, root_moves: f32| {
            let mut scene = Scene::new();
            let f = figure(&mut scene);
            let mut body = FullBodyIk::new(&mut scene, f.hips).unwrap();
            body.set_ease(f.spine, ease);
            body.root_moves = root_moves;
            let was = place(&scene, f.hips);
            let target = place(&scene, f.hands[0]) + Vector3::new(-0.1, 0.1, 0.35);
            let left = body.solve(&mut scene, &[Goal::reach(f.hands[0], target)]);
            assert!(left < 2e-3, "{left}");
            let q = scene.get(f.spine).unwrap().quaternion;
            let moved = (place(&scene, f.hips) - was).length();
            (2.0 * q.w.abs().min(1.0).acos(), moved)
        };
        let (loose, moved) = spine_turn(1.0, 1.0);
        let (stiff, _) = spine_turn(0.02, 1.0);
        let (locked, held) = spine_turn(0.0, 0.0);
        assert!(loose > 0.01 && stiff < loose * 0.3, "{loose} {stiff}");
        assert!(
            locked < 1e-6 && held < 1e-6 && moved > 1e-3,
            "{locked} {held} {moved}"
        );
    }

    #[test]
    fn a_hand_is_turned_as_well_as_placed() {
        let mut scene = Scene::new();
        let f = figure(&mut scene);
        let mut body = FullBodyIk::new(&mut scene, f.hips).unwrap();
        let palm = Quaternion::from_euler_xyz(0.4, -0.9, 0.6).normalize();
        let target = place(&scene, f.hands[1]) + Vector3::new(0.1, 0.15, 0.2);
        let goals = [
            Goal::hold(&scene, f.feet[0]),
            Goal::hold(&scene, f.feet[1]),
            Goal::reach(f.hands[1], target).turned(palm),
        ];
        let left = body.solve(&mut scene, &goals);
        assert!(left < 2e-3, "{left}");
        assert!(turn(&scene, f.hands[1]).dot(palm).abs() > 0.9999);
    }
}
