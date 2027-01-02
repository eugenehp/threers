//! A skeleton put in an animal that stands on four legs.
//!
//! The mesh is looked at from its feet up. What touches the ground falls
//! into four places, two ahead and two behind, two on each side: the feet.
//! Between them, above the belly, is the trunk; what is ahead of the front
//! legs is neck and head, and what is far behind the hind legs a tail. The
//! joints go on the middles of those parts.

use super::{add, cross, dot, fail, norm, scale, sub, unit, Joint, Rig, RigError, Skin, V3};
use crate::core::BufferGeometry;

/// How [`Rig::fit_quadruped`] looks at a mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadrupedOptions {
    /// Which way is up in the mesh.
    pub up: V3,
    /// Which way the animal looks. `None` takes the long way of its body,
    /// towards the end with more of it beyond the legs: its head and neck,
    /// against a tail.
    pub front: Option<V3>,
    /// How many joints a tail gets, if there is one.
    pub tail: usize,
}

impl Default for QuadrupedOptions {
    fn default() -> Self {
        QuadrupedOptions {
            up: [0.0, 1.0, 0.0],
            front: None,
            tail: 3,
        }
    }
}

/// A bit of the mesh's surface: where, and how much of it.
#[derive(Clone, Copy)]
struct Bit {
    /// Along the body, to its left, and up.
    at: V3,
    area: f64,
}

/// The middle of some bits, by how much surface each is, and the most and
/// least of their heights.
fn middle<'a>(bits: impl Iterator<Item = &'a Bit>) -> Option<(V3, f64, f64)> {
    let (mut sum, mut all) = ([0.0; 3], 0.0);
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    for b in bits {
        sum = add(sum, scale(b.at, b.area));
        all += b.area;
        low = low.min(b.at[2]);
        high = high.max(b.at[2]);
    }
    (all > 0.0).then(|| (scale(sum, 1.0 / all), low, high))
}

impl Rig {
    /// A skeleton for an animal standing on four legs with its head ahead
    /// of them: a dog, a horse, a cow, a cat.
    ///
    /// The joints are `Hips`, `Spine`, `Chest`, `Neck` and `Head` along the
    /// back; `FrontLeftUpLeg`, `FrontLeftLeg` and `FrontLeftFoot` and the
    /// same for `FrontRight`, `HindLeft` and `HindRight`; and `Tail1`
    /// onwards where there is a tail that stands away from the body. Left
    /// is the animal's own left. [`Rig::walk_legs`] finds the legs again
    /// for a gait.
    ///
    /// The legs must be apart down to the ground and the belly clear of
    /// it. A neck held straight up, a tail that hangs down along the legs,
    /// and wings or riders are not understood: look at [`Rig::joints`] and
    /// move what is off.
    ///
    /// # Errors
    /// If the mesh has no four feet on the ground.
    pub fn fit_quadruped(
        geometry: &BufferGeometry,
        options: &QuadrupedOptions,
    ) -> Result<Rig, RigError> {
        let skin = Skin::new(geometry)?;
        let up = unit(options.up);
        if norm(options.up) < 1e-12 {
            return fail("up has no length");
        }
        let heights: Vec<f64> = skin.points.iter().map(|p| dot(*p, up)).collect();
        let ground = heights.iter().copied().fold(f64::MAX, f64::min);
        let tall = heights.iter().copied().fold(f64::MIN, f64::max) - ground;
        if tall.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return fail("the mesh is flat");
        }
        // The surface in bits no larger than a fiftieth of its height.
        let grain = tall / 48.0;
        let mut raw: Vec<(V3, f64)> = Vec::new();
        for [a, b, c] in skin.corners() {
            let area = 0.5 * norm(cross(sub(b, a), sub(c, a)));
            if area <= 0.0 {
                continue;
            }
            let long = norm(sub(b, a)).max(norm(sub(c, a))).max(norm(sub(c, b)));
            let n = ((long / grain).ceil() as usize).clamp(1, 24);
            let part = area / (n * n) as f64;
            let at = |i: f64, j: f64| {
                let (u, w) = (i / n as f64, j / n as f64);
                add(a, add(scale(sub(b, a), u), scale(sub(c, a), w)))
            };
            for i in 0..n {
                for j in 0..n - i {
                    let (i, j) = (i as f64, j as f64);
                    raw.push((at(i + 1.0 / 3.0, j + 1.0 / 3.0), part));
                    if (j as usize) < n - i as usize - 1 {
                        raw.push((at(i + 2.0 / 3.0, j + 2.0 / 3.0), part));
                    }
                }
            }
        }
        // The long way of the body: given, or the way the surface is spread
        // most, seen from above.
        let flat = |p: V3| sub(p, scale(up, dot(p, up)));
        let centre = {
            let all: f64 = raw.iter().map(|r| r.1).sum();
            scale(
                raw.iter().fold([0.0; 3], |s, r| add(s, scale(r.0, r.1))),
                1.0 / all,
            )
        };
        let mut sure = options.front.is_some();
        let mut front = match options.front {
            Some(f) if norm(flat(f)) > 1e-9 => unit(flat(f)),
            Some(_) => return fail("front is along up"),
            None => {
                // The spread's long axis, by turning a guess towards it.
                let any = if up[0].abs() < 0.9 {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                };
                let mut axis = unit(flat(any));
                let other = cross(up, axis);
                let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
                for (p, area) in &raw {
                    let d = sub(*p, centre);
                    let (x, y) = (dot(d, axis), dot(d, other));
                    xx += area * x * x;
                    xy += area * x * y;
                    yy += area * y * y;
                }
                let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
                axis = add(scale(axis, angle.cos()), scale(other, angle.sin()));
                unit(axis)
            }
        };
        let mut bits = Vec::new();
        let mut feet = [[None; 2]; 2];
        let (mut split, mut legs_at) = (0.0, [0.0; 2]);
        // Where left parts from right, at the front and at the hind.
        let mut sides = [0.0; 2];
        // Twice where the front was not given: once to find it, once with it.
        for _ in 0..2 {
            let left = cross(up, front);
            bits = raw
                .iter()
                .map(|(p, area)| {
                    let d = sub(*p, centre);
                    Bit {
                        at: [dot(d, front), dot(d, left), dot(*p, up) - ground],
                        area: *area,
                    }
                })
                .collect::<Vec<Bit>>();
            // What is near the ground, along the body: the widest gap in it
            // parts the front feet from the hind.
            let mut low: Vec<f64> = bits
                .iter()
                .filter(|b| b.at[2] < 0.1 * tall)
                .map(|b| b.at[0])
                .collect();
            low.sort_by(f64::total_cmp);
            let gap = low
                .windows(2)
                .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
            let Some(gap) = gap.filter(|g| g[1] - g[0] > 0.08 * tall) else {
                return fail("nothing parts front feet from hind feet on the ground");
            };
            split = 0.5 * (gap[0] + gap[1]);
            // At each end, a gap across the body parts the left foot from
            // the right: one leg in the middle is not two.
            for (e, ahead) in [true, false].into_iter().enumerate() {
                let mut across: Vec<f64> = bits
                    .iter()
                    .filter(|b| b.at[2] < 0.1 * tall && (b.at[0] > split) == ahead)
                    .map(|b| b.at[1])
                    .collect();
                across.sort_by(f64::total_cmp);
                let gap = across
                    .windows(2)
                    .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
                let Some(gap) = gap.filter(|g| g[1] - g[0] > 0.03 * tall) else {
                    return fail("there are no four feet on the ground");
                };
                sides[e] = 0.5 * (gap[0] + gap[1]);
                let down = |side: f64| {
                    middle(bits.iter().filter(|b| {
                        b.at[2] < 0.1 * tall
                            && (b.at[0] > split) == ahead
                            && (b.at[1] - sides[e]) * side > 0.0
                    }))
                };
                feet[e] = [down(1.0), down(-1.0)];
            }
            if feet.iter().flatten().any(Option::is_none) {
                return fail("there are no four feet on the ground");
            }
            let along = |pair: &[Option<(V3, f64, f64)>; 2]| {
                0.5 * (pair[0].expect("checked").0[0] + pair[1].expect("checked").0[0])
            };
            legs_at = [along(&feet[0]), along(&feet[1])];
            if sure {
                break;
            }
            // More of the animal beyond the legs at its head than at its tail.
            let beyond = |ahead: bool| -> f64 {
                let reach = 0.15 * (legs_at[0] - legs_at[1]);
                let out = |b: &&Bit| {
                    if ahead {
                        b.at[0] > legs_at[0] + reach
                    } else {
                        b.at[0] < legs_at[1] - reach
                    }
                };
                bits.iter().filter(out).map(|b| b.area).sum()
            };
            sure = true;
            if beyond(false) > beyond(true) {
                front = scale(front, -1.0);
            } else {
                break;
            }
        }
        let left = cross(up, front);
        let [fore, hind] = legs_at;
        let long = fore - hind;
        // The trunk between the legs: its underside is the belly.
        let trunk = middle(
            bits.iter()
                .filter(|b| b.at[0] > hind + 0.3 * long && b.at[0] < fore - 0.3 * long),
        );
        let Some((_, belly, back)) = trunk else {
            return fail("there is nothing between the front legs and the hind legs");
        };
        if belly < 0.1 * tall {
            return fail("the belly is on the ground");
        }
        let place = |at: V3| {
            add(
                add(centre, scale(front, at[0])),
                add(
                    scale(left, at[1]),
                    scale(up, at[2] + ground - dot(centre, up)),
                ),
            )
        };
        // The middle of what is above the belly in a slice across the body.
        let slice = |from: f64, to: f64| {
            middle(
                bits.iter()
                    .filter(|b| b.at[0] >= from && b.at[0] < to && b.at[2] > belly),
            )
        };
        let wide = 0.12 * long;
        // The back runs in the upper part of the trunk.
        let spine = |at: f64| -> V3 {
            match slice(at - wide, at + wide) {
                Some((mid, low, high)) => {
                    let low = low.max(belly);
                    [at, mid[1], low + 0.7 * (high - low)]
                }
                None => [at, 0.0, belly + 0.7 * (back - belly)],
            }
        };
        let mut joints = vec![
            Joint::new("Hips", None, place(spine(hind))),
            Joint::new("Spine", Some(0), place(spine(0.5 * (hind + fore)))),
            Joint::new("Chest", Some(1), place(spine(fore))),
        ];
        // Neck and head: what is ahead of the front legs.
        let ahead = |b: &&Bit| b.at[0] > fore + wide && b.at[2] > belly;
        let tip = bits
            .iter()
            .filter(ahead)
            .map(|b| b.at[0])
            .fold(f64::MIN, f64::max);
        let mut last = 2;
        if tip > fore + 2.0 * wide {
            let reach = tip - fore;
            let part =
                |from: f64, to: f64| slice(fore + from * reach, fore + to * reach).map(|m| m.0);
            if let (Some(neck), Some(head), Some(end)) =
                (part(0.2, 0.45), part(0.5, 0.8), part(0.9, 1.01))
            {
                joints.push(Joint::new("Neck", Some(2), place(neck)));
                joints.push(Joint::new("Head", Some(3), place(head)).end(place(end)));
                last = 4;
            }
        }
        if last == 2 {
            // No head found ahead: a short one, on the chest.
            let chest = spine(fore);
            let neck = [fore + wide, chest[1], chest[2]];
            let head = [fore + 2.0 * wide, chest[1], chest[2]];
            joints.push(Joint::new("Neck", Some(2), place(neck)));
            let end = place([head[0] + wide, head[1], head[2]]);
            joints.push(Joint::new("Head", Some(3), place(head)).end(end));
        }
        // The legs, each through the middle of its own column.
        for (e, end) in ["Front", "Hind"].into_iter().enumerate() {
            for (s, side) in ["Left", "Right"].into_iter().enumerate() {
                let (foot, _, _) = feet[e][s].expect("checked");
                let sign = if s == 0 { 1.0 } else { -1.0 };
                let column = |from: f64, to: f64| {
                    middle(bits.iter().filter(|b| {
                        b.at[2] >= from
                            && b.at[2] < to
                            && (b.at[0] > split) == (e == 0)
                            && (b.at[1] - sides[e]) * sign > 0.0
                            && (b.at[0] - foot[0]).abs() < 0.35 * long
                    }))
                    .map(|m| m.0)
                };
                // The hip in the body, over where the leg leaves it.
                let top = belly + 0.35 * (back - belly);
                let leave = column(belly - 0.15 * belly, belly).unwrap_or(foot);
                let hip = [leave[0], leave[1], top];
                let at_height = |share: f64| {
                    let h = share * top;
                    let mid = column(h - 0.06 * top, h + 0.06 * top).unwrap_or(foot);
                    [mid[0], mid[1], h]
                };
                let mut knee = at_height(0.55);
                let ankle = at_height(0.14);
                // A leg that stands straight still bends one way when it
                // steps: a hind leg's hock back, a front leg's knee forward.
                let line = unit(sub(ankle, hip));
                let off = sub(sub(knee, hip), scale(line, dot(sub(knee, hip), line)));
                let leg = norm(sub(knee, hip)) + norm(sub(ankle, knee));
                if off[0].abs() < 0.02 * leg {
                    knee[0] += if e == 0 { 0.03 } else { -0.03 } * leg;
                }
                let parent = if e == 0 { 2 } else { 0 };
                let at = joints.len();
                joints.push(Joint::new(
                    format!("{end}{side}UpLeg"),
                    Some(parent),
                    place(hip),
                ));
                joints.push(Joint::new(format!("{end}{side}Leg"), Some(at), place(knee)));
                let toe = place([foot[0] + 0.1 * top, foot[1], 0.0]);
                joints.push(
                    Joint::new(format!("{end}{side}Foot"), Some(at + 1), place(ankle)).end(toe),
                );
            }
        }
        // A tail: what goes on well behind the hind legs.
        let behind = |b: &&Bit| b.at[0] < hind - wide && b.at[2] > belly;
        let tip = bits
            .iter()
            .filter(behind)
            .map(|b| b.at[0])
            .fold(f64::MAX, f64::min);
        let reach = hind - tip;
        if options.tail > 0 && tip < f64::MAX && reach > 0.45 * long {
            let n = options.tail;
            // From where the rump ends to the tip.
            let from = hind - 0.3 * reach;
            let step = (from - tip) / n as f64;
            let mut parent = 0;
            for k in 0..n {
                let (a, b) = (from - step * (k as f64 + 1.0), from - step * k as f64);
                let Some((mid, _, _)) = slice(a, b) else {
                    break;
                };
                let mut joint = Joint::new(
                    format!("Tail{}", k + 1),
                    Some(parent),
                    place([b, mid[1], mid[2]]),
                );
                if k + 1 == n {
                    joint = joint.end(place([tip, mid[1], mid[2]]));
                }
                parent = joints.len();
                joints.push(joint);
            }
        }
        Rig::new(joints)
    }
}

#[cfg(test)]
mod tests;
