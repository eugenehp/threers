//! Optimal reciprocal collision avoidance (van den Berg, Guy, Lin and
//! Manocha, 2011), on the ground plane.
//!
//! For each neighbour, the velocities that would bring the two discs into
//! contact within a time horizon form a truncated cone in velocity space.
//! If the pair's current relative velocity is inside that cone, the
//! smallest change that takes it out is found, and each agent undertakes
//! half of it: that gives each a half-plane of permitted velocities, and
//! any two velocities chosen from the two agents' half-planes are free of
//! collision for the horizon. An agent then picks, from the intersection of
//! its half-planes and its speed limit, the velocity nearest the one it
//! wanted: a linear program in two dimensions, solved incrementally.
//!
//! When the half-planes have no common point (a dense crowd), the program
//! is relaxed: the velocity that least violates the worst-violated
//! constraint is taken. Walls are *hard* constraints that the relaxation
//! never gives up.

use threers_math::Vector2;

/// A half-plane of permitted velocities: everything on the left of the
/// line through `point` along `direction` (a unit vector).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Line {
    pub point: Vector2,
    pub direction: Vector2,
}

const EPSILON: f32 = 1e-5;

fn det(a: Vector2, b: Vector2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// How far `v` is outside a half-plane; negative inside.
pub(crate) fn violation(line: &Line, v: Vector2) -> f32 {
    det(line.direction, line.point - v)
}

/// The half-plane agent A must keep its velocity in so as not to hit agent
/// B within `horizon` seconds, given that B does the same.
///
/// `offset` is B's position minus A's, the velocities are the current
/// ones, `radius` is the two radii added, and `dt` is the simulation step,
/// used when the discs already overlap: then the half-plane is the one
/// that separates them within a single step.
pub(crate) fn avoidance_line(
    offset: Vector2,
    velocity: Vector2,
    other_velocity: Vector2,
    radius: f32,
    horizon: f32,
    dt: f32,
) -> Line {
    let relative = velocity - other_velocity;
    let dist_sq = offset.length_sq();
    let radius_sq = radius * radius;
    let direction;
    let change;
    if dist_sq > radius_sq {
        // The cone's blunt end is a disc of radius/horizon at offset/horizon.
        let w = relative - offset * (1.0 / horizon);
        let w_len_sq = w.length_sq();
        let along = w.dot(offset);
        if along < 0.0 && along * along > radius_sq * w_len_sq {
            // Nearest the blunt end: push straight out of that disc.
            let w_len = w_len_sq.sqrt();
            let unit = w * (1.0 / w_len);
            direction = Vector2::new(unit.y, -unit.x);
            change = unit * (radius / horizon - w_len);
        } else {
            // Nearest one of the cone's two sides, the tangents from the
            // origin to the disc.
            let leg = (dist_sq - radius_sq).sqrt();
            direction = if det(offset, w) > 0.0 {
                Vector2::new(
                    offset.x * leg - offset.y * radius,
                    offset.x * radius + offset.y * leg,
                ) * (1.0 / dist_sq)
            } else {
                -Vector2::new(
                    offset.x * leg + offset.y * radius,
                    -offset.x * radius + offset.y * leg,
                ) * (1.0 / dist_sq)
            };
            change = direction * relative.dot(direction) - relative;
        }
    } else {
        // Already overlapping: out of the disc for one step, radius/dt at
        // offset/dt.
        let w = relative - offset * (1.0 / dt);
        let w_len = w.length();
        let unit = if w_len > 0.0 {
            w * (1.0 / w_len)
        } else {
            Vector2::new(1.0, 0.0)
        };
        direction = Vector2::new(unit.y, -unit.x);
        change = unit * (radius / dt - w_len);
    }
    Line {
        point: velocity + change * 0.5,
        direction,
    }
}

/// The best velocity on line `index`, within the speed limit and the
/// half-planes before it. `None` if there is no such velocity.
///
/// "Best" is nearest to `wanted`, or, when `directed`, furthest along the
/// direction `wanted`.
fn on_line(
    lines: &[Line],
    index: usize,
    max_speed: f32,
    wanted: Vector2,
    directed: bool,
) -> Option<Vector2> {
    // In double precision: the lines the relaxation builds can pass far
    // from the origin, and the stretch inside the speed circle is then the
    // small difference of large numbers.
    let wide = |v: Vector2| (v.x as f64, v.y as f64);
    let dot = |a: (f64, f64), b: (f64, f64)| a.0 * b.0 + a.1 * b.1;
    let det = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let (point, direction) = (wide(lines[index].point), wide(lines[index].direction));
    // The stretch of the line inside the speed circle, measured from the
    // foot of the perpendicular from the origin.
    let along = dot(point, direction);
    let foot = (point.0 - direction.0 * along, point.1 - direction.1 * along);
    let discriminant = (max_speed as f64).powi(2) - dot(foot, foot);
    if discriminant < 0.0 {
        return None;
    }
    let root = discriminant.sqrt();
    let (mut t_left, mut t_right) = (-root, root);
    for other in &lines[..index] {
        let (other_point, other_direction) = (wide(other.point), wide(other.direction));
        let denominator = det(direction, other_direction);
        let numerator = det(
            other_direction,
            (foot.0 - other_point.0, foot.1 - other_point.1),
        );
        if denominator.abs() <= EPSILON as f64 {
            // Parallel: either all of this line is permitted or none.
            if numerator < 0.0 {
                return None;
            }
            continue;
        }
        let t = numerator / denominator;
        if denominator >= 0.0 {
            t_right = t_right.min(t);
        } else {
            t_left = t_left.max(t);
        }
        if t_left > t_right {
            return None;
        }
    }
    let t = if directed {
        if dot(wide(wanted), direction) > 0.0 {
            t_right
        } else {
            t_left
        }
    } else {
        let w = wide(wanted);
        dot(direction, (w.0 - foot.0, w.1 - foot.1)).clamp(t_left, t_right)
    };
    Some(Vector2::new(
        (foot.0 + direction.0 * t) as f32,
        (foot.1 + direction.1 * t) as f32,
    ))
}

/// The best velocity within the speed limit and every half-plane, taking
/// the half-planes one at a time. If one cannot be satisfied along with
/// those before it, returns its index and the best velocity so far.
fn within_lines(
    lines: &[Line],
    max_speed: f32,
    wanted: Vector2,
    directed: bool,
) -> (Vector2, usize) {
    let mut result = if directed {
        wanted * max_speed
    } else if wanted.length_sq() > max_speed * max_speed {
        wanted.normalize() * max_speed
    } else {
        wanted
    };
    for i in 0..lines.len() {
        if violation(&lines[i], result) > 0.0 {
            match on_line(lines, i, max_speed, wanted, directed) {
                Some(v) => result = v,
                None => return (result, i),
            }
        }
    }
    (result, lines.len())
}

/// From the half-plane that could not be satisfied on: the velocity whose
/// worst violation is smallest, never violating the first `hard` lines.
fn least_violation(
    lines: &[Line],
    hard: usize,
    failed: usize,
    max_speed: f32,
    mut result: Vector2,
) -> Vector2 {
    let mut distance = 0.0;
    for i in failed..lines.len() {
        if violation(&lines[i], result) <= distance {
            continue;
        }
        // The lines on which this line's violation equals each earlier
        // one's: the bisectors.
        let mut projected: Vec<Line> = lines[..hard.min(i)].to_vec();
        for j in hard..i {
            let determinant = det(lines[i].direction, lines[j].direction);
            let point = if determinant.abs() <= EPSILON {
                if lines[i].direction.dot(lines[j].direction) > 0.0 {
                    continue;
                }
                (lines[i].point + lines[j].point) * 0.5
            } else {
                lines[i].point
                    + lines[i].direction
                        * (det(lines[j].direction, lines[i].point - lines[j].point) / determinant)
            };
            projected.push(Line {
                point,
                direction: (lines[j].direction - lines[i].direction).normalize(),
            });
        }
        let into = Vector2::new(-lines[i].direction.y, lines[i].direction.x);
        let (v, failed_at) = within_lines(&projected, max_speed, into, true);
        if failed_at == projected.len() {
            result = v;
        }
        distance = violation(&lines[i], result);
    }
    result
}

/// The velocity nearest `wanted` that is no faster than `max_speed` and
/// inside every half-plane, or, if there is none, the one that violates
/// the half-planes after the first `hard` by the least.
pub(crate) fn solve(lines: &[Line], hard: usize, max_speed: f32, wanted: Vector2) -> Vector2 {
    let (result, failed) = within_lines(lines, max_speed, wanted, false);
    if failed < lines.len() {
        least_violation(lines, hard, failed, max_speed, result)
    } else {
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    fn random_line(rng: &mut Rng) -> Line {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        Line {
            point: Vector2::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)),
            direction: Vector2::new(angle.cos(), angle.sin()),
        }
    }

    /// Against a scan of the whole speed disc on a fine grid: when some
    /// grid velocity satisfies every half-plane with a margin, the answer
    /// satisfies them all and is as near the wanted velocity as the best of
    /// the grid; when none satisfies them even without a margin, the
    /// answer's worst violation is no more than the best grid point's.
    #[test]
    fn the_linear_program_matches_a_scan_of_the_disc() {
        let mut rng = Rng::new(17);
        let (mut feasible, mut infeasible) = (0, 0);
        for round in 0..600 {
            let lines: Vec<Line> = (0..1 + round % 7).map(|_| random_line(&mut rng)).collect();
            let max_speed = rng.range(0.5, 2.0);
            let wanted = Vector2::new(rng.range(-2.0, 2.0), rng.range(-2.0, 2.0));
            let got = solve(&lines, 0, max_speed, wanted);
            assert!(
                got.length() <= max_speed + 1e-4,
                "round {round} got {got:?} max {max_speed} lines {lines:?} wanted {wanted:?}"
            );
            let worst = |v: Vector2| {
                lines
                    .iter()
                    .map(|l| violation(l, v))
                    .fold(f32::NEG_INFINITY, f32::max)
            };

            const N: i32 = 160;
            let step = max_speed / N as f32;
            let (mut nearest, mut least) = (f32::INFINITY, f32::INFINITY);
            let mut any_strict = false;
            for i in -N..=N {
                for j in -N..=N {
                    let v = Vector2::new(i as f32 * step, j as f32 * step);
                    if v.length() > max_speed {
                        continue;
                    }
                    let w = worst(v);
                    least = least.min(w);
                    if w <= 0.0 {
                        nearest = nearest.min((v - wanted).length());
                    }
                    any_strict |= w <= -2.0 * step;
                }
            }
            if any_strict {
                feasible += 1;
                assert!(
                    worst(got) <= 1e-4,
                    "violates a half-plane by {}",
                    worst(got)
                );
                assert!(
                    (got - wanted).length() <= nearest + 1e-4,
                    "{} against {nearest}",
                    (got - wanted).length()
                );
            } else if least > 2.0 * step {
                infeasible += 1;
                assert!(
                    worst(got) <= least + 1e-3,
                    "violation {} against {least}",
                    worst(got)
                );
            }
        }
        assert!(
            feasible > 200 && infeasible > 20,
            "{feasible} feasible, {infeasible} infeasible"
        );
    }

    /// Two discs on any course: if each takes a velocity from its own
    /// half-plane (here the nearest to what it has), they do not touch
    /// within the horizon, checked by the closest approach of the two
    /// straight motions.
    #[test]
    fn velocities_from_both_half_planes_do_not_collide() {
        let mut rng = Rng::new(23);
        for _ in 0..2000 {
            let offset = Vector2::new(rng.range(-6.0, 6.0), rng.range(-6.0, 6.0));
            let radius = rng.range(0.4, 1.5);
            if offset.length() <= radius * 1.01 {
                continue;
            }
            let (va, vb) = (
                Vector2::new(rng.range(-2.0, 2.0), rng.range(-2.0, 2.0)),
                Vector2::new(rng.range(-2.0, 2.0), rng.range(-2.0, 2.0)),
            );
            let horizon = rng.range(0.5, 4.0);
            let la = avoidance_line(offset, va, vb, radius, horizon, 0.1);
            let lb = avoidance_line(-offset, vb, va, radius, horizon, 0.1);
            let new_a = solve(&[la], 0, 100.0, va);
            let new_b = solve(&[lb], 0, 100.0, vb);
            // Closest approach of offset + (new_b - new_a) t over [0, horizon].
            let rel = new_b - new_a;
            let t = if rel.length_sq() > 0.0 {
                (-offset.dot(rel) / rel.length_sq()).clamp(0.0, horizon)
            } else {
                0.0
            };
            let gap = (offset + rel * t).length();
            assert!(
                gap >= radius - 1e-3,
                "discs come within {gap} of each other, radius {radius}"
            );
        }
    }
}
