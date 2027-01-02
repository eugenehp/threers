//! Strands that move: hair that hangs, swings after the head and lies on
//! the shoulders.
//!
//! The shader bends every strand the same way for wind and gravity, which
//! is enough for a coat. A [`HairSim`] moves each strand as a chain of
//! points instead: pulled down, carried by its root, kept at its length,
//! drawn back towards the shape it was groomed in, and pushed out of
//! [`HairCollider`]s. Simulate the guide strands of a groom, or all of them.
//!
//! ```
//! use threers::fur::dynamics::{HairCollider, HairSim, HairSimOptions};
//! use threers::fur::strands::grow_strands;
//! use threers::fur::FurGroom;
//! use threers::{Matrix4, SphereGeometry, Vector3};
//!
//! let head = SphereGeometry::new(1.0, 24, 16);
//! let groom = FurGroom { length: 0.8, ..Default::default() };
//! let mut hair = grow_strands(&head, &groom, 200, 8);
//!
//! let mut sim = HairSim::new(&hair, HairSimOptions::default());
//! sim.colliders.push(HairCollider::Sphere { center: Vector3::ZERO, radius: 1.0 });
//! let head_in_world = Matrix4::identity();
//! for _ in 0..30 {
//!     sim.step(1.0 / 60.0, &head_in_world);
//! }
//! sim.write(&mut hair); // then draw `hair` under the head, as before
//! ```
//!
//! Set the groom's own `gravity` to zero when strands are simulated, or the
//! shader bends them a second time.
//!
//! Strands feel each other when [`HairSimOptions::cell`] is set: those
//! close together take up each other's speed
//! ([`cohesion`](HairSimOptions::cohesion)), so a lock moves as one, and
//! where they are pressed closer than they were groomed they push apart
//! ([`volume`](HairSimOptions::volume)), so hair keeps its body over a
//! shoulder. Both are worked out from how many points fall in each cell
//! of a grid, not strand against strand (Petrovic et al. 2005): the cost
//! stays one pass over the points however thick the hair.

use super::strands::HairStrands;
use crate::brush::Surface;
use crate::math::{Matrix4, Vector3};

/// How strands move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HairSimOptions {
    /// In the world, units per second squared.
    pub gravity: Vector3,
    /// How fast swinging dies away, per second.
    pub damping: f32,
    /// The pull back to the groomed shape, per second squared for each unit
    /// away: 0 is limp, some hundreds is stiff.
    pub stiffness: f32,
    /// How much of the pull reaches the tip, as a share of what the root
    /// gets: below 1, tips are looser than roots.
    pub tip_stiffness: f32,
    /// How thick a strand is to colliders.
    pub radius: f32,
    /// How much a strand is slowed along what it touches, 0 to 1.
    pub friction: f32,
    /// Times the lengths and colliders are put right each step: more is
    /// truer and slower.
    pub iterations: usize,
    /// The size of the cells in which strands feel each other, in the
    /// space they were grown in: a few times the gap between strands. At
    /// 0, the default, each strand moves alone.
    pub cell: f32,
    /// How fast a strand takes up the speed of those around it, per
    /// second: 0 not at all, 10 or more and a lock moves as one.
    pub cohesion: f32,
    /// How fast strands pressed closer than they were groomed move apart,
    /// in cells per second. 0 lets them be pressed flat.
    pub volume: f32,
}

impl Default for HairSimOptions {
    fn default() -> Self {
        HairSimOptions {
            gravity: Vector3::new(0.0, -9.81, 0.0),
            damping: 2.0,
            stiffness: 30.0,
            tip_stiffness: 0.2,
            radius: 0.005,
            friction: 0.3,
            iterations: 2,
            cell: 0.0,
            cohesion: 0.0,
            volume: 0.0,
        }
    }
}

/// What strands are kept out of. Each is in the space the strands were
/// grown in, and so is carried with the surface they grow on.
#[derive(Debug, Clone)]
pub enum HairCollider {
    Sphere {
        center: Vector3,
        radius: f32,
    },
    Capsule {
        a: Vector3,
        b: Vector3,
        radius: f32,
    },
    /// A closed mesh whose triangles face out: see
    /// [`Surface::new`](crate::brush::Surface::new). Slower than the others;
    /// use it where a ball or two will not do.
    Mesh(Surface),
}

impl HairCollider {
    /// `p` moved `radius` clear of this, if it is not.
    fn clear(&self, p: Vector3, radius: f32) -> Option<Vector3> {
        let ball = |centre: Vector3, r: f32| {
            let off = p - centre;
            let far = off.length();
            (far < r + radius && far > 1e-12).then(|| centre + off * ((r + radius) / far))
        };
        match self {
            HairCollider::Sphere { center, radius } => ball(*center, *radius),
            HairCollider::Capsule { a, b, radius } => {
                let ab = *b - *a;
                let t = if ab.length_sq() > 0.0 {
                    ((p - *a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ball(*a + ab * t, *radius)
            }
            HairCollider::Mesh(surface) => {
                let touch = surface.nearest(p);
                let out = (p - touch.at).dot(touch.normal);
                (out < radius).then(|| p + touch.normal * (radius - out))
            }
        }
    }
}

/// Strands as chains of points, moving in the world.
#[derive(Debug, Clone)]
pub struct HairSim {
    pub options: HairSimOptions,
    pub colliders: Vec<HairCollider>,
    /// Points per strand.
    per: usize,
    /// The groomed shape, where it was grown.
    rest: Vec<Vector3>,
    /// Each point's distance from the one before it in its strand.
    lengths: Vec<f32>,
    now: Vec<Vector3>,
    was: Vec<Vector3>,
    /// What the surface was in at the last step; none before the first.
    frame: Option<Matrix4>,
    /// How crowded each point is as groomed, and the cell that was
    /// measured with.
    crowd: (f32, Vec<f32>),
}

/// How many points are where, and how they move: each point shared among
/// the eight corners of the cell it is in.
struct Crowd {
    cell: f32,
    corners: std::collections::HashMap<[i32; 3], (f32, Vector3)>,
}

impl Crowd {
    /// A point's cell, and how far across it the point is.
    fn within(&self, p: Vector3) -> ([i32; 3], [f32; 3]) {
        let at = p.to_array().map(|c| (c / self.cell).clamp(-1e9, 1e9));
        (at.map(|c| c.floor() as i32), at.map(|c| c - c.floor()))
    }

    fn share(f: [f32; 3], corner: usize) -> f32 {
        (0..3)
            .map(|k| {
                if corner >> k & 1 == 1 {
                    f[k]
                } else {
                    1.0 - f[k]
                }
            })
            .product()
    }

    fn of(cell: f32, at: &[Vector3], speeds: &[Vector3]) -> Crowd {
        let mut crowd = Crowd {
            cell,
            corners: std::collections::HashMap::with_capacity(at.len()),
        };
        for (p, v) in at.iter().zip(speeds) {
            let (base, f) = crowd.within(*p);
            for corner in 0..8 {
                let key = [0, 1, 2].map(|k| base[k] + (corner >> k & 1) as i32);
                let w = Crowd::share(f, corner);
                let slot = crowd.corners.entry(key).or_insert((0.0, Vector3::ZERO));
                *slot = (slot.0 + w, slot.1 + *v * w);
            }
        }
        crowd
    }

    /// At a point: how crowded it is, the speed of the crowd, and which
    /// way it gets more crowded, by how much a cell.
    fn at(&self, p: Vector3) -> (f32, Vector3, Vector3) {
        let (base, f) = self.within(p);
        let (mut many, mut speed, mut slope) = (0.0, Vector3::ZERO, [0.0f32; 3]);
        for corner in 0..8 {
            let key = [0, 1, 2].map(|k| base[k] + (corner >> k & 1) as i32);
            let Some(&(m, v)) = self.corners.get(&key) else {
                continue;
            };
            many += m * Crowd::share(f, corner);
            speed = speed + v * Crowd::share(f, corner);
            for (k, slope) in slope.iter_mut().enumerate() {
                // The share with this axis left out, up or down the axis.
                let mut rest = f;
                rest[k] = 1.0;
                let side = if corner >> k & 1 == 1 { 1.0 } else { -1.0 };
                *slope += side * m * Crowd::share(rest, corner | 1 << k);
            }
        }
        let speed = if many > 1e-12 {
            speed * (1.0 / many)
        } else {
            speed
        };
        (many, speed, Vector3::new(slope[0], slope[1], slope[2]))
    }
}

/// The longest step taken at once, in seconds.
const STEP: f32 = 1.0 / 120.0;

impl HairSim {
    /// From strands as grown and groomed: the shape they keep.
    pub fn new(strands: &HairStrands, options: HairSimOptions) -> HairSim {
        let per = strands.segments + 1;
        let whole = strands.points.len() / per * per;
        let rest = strands.points[..whole].to_vec();
        let lengths = (0..rest.len())
            .map(|i| {
                if i % per == 0 {
                    0.0
                } else {
                    (rest[i] - rest[i - 1]).length()
                }
            })
            .collect();
        HairSim {
            options,
            colliders: Vec::new(),
            per,
            now: rest.clone(),
            was: rest.clone(),
            rest,
            lengths,
            frame: None,
            crowd: (0.0, Vec::new()),
        }
    }

    /// Every point, in the world, strand after strand.
    pub fn points(&self) -> &[Vector3] {
        &self.now
    }

    /// Puts every strand in its groomed shape, at rest, on the surface at
    /// `frame`: after a cut, or to start somewhere other than the origin.
    pub fn reset(&mut self, frame: &Matrix4) {
        self.now = self.rest.iter().map(|p| p.apply_matrix4(frame)).collect();
        self.was = self.now.clone();
        self.frame = Some(*frame);
    }

    /// Moves the strands on by `dt` seconds. `frame` is the world matrix of
    /// the surface they grow on, as it is now: roots go with it, and the
    /// rest follow.
    pub fn step(&mut self, dt: f32, frame: &Matrix4) {
        if self.frame.is_none() {
            self.reset(frame);
        }
        self.frame = Some(*frame);
        if !(dt > 0.0 && dt.is_finite()) || self.per < 2 {
            return;
        }
        let o = self.options;
        let back = frame.invert();
        let steps = (dt / STEP).ceil().clamp(1.0, 64.0) as usize;
        let h = dt / steps as f32;
        let keep = (-o.damping.max(0.0) * h).exp();
        let homes: Vec<Vector3> = self.rest.iter().map(|p| p.apply_matrix4(frame)).collect();
        for _ in 0..steps {
            for strand in 0..self.now.len() / self.per {
                let first = strand * self.per;
                (self.now[first], self.was[first]) = (homes[first], homes[first]);
                for k in 1..self.per {
                    let i = first + k;
                    let along = k as f32 / (self.per - 1) as f32;
                    let stiff = o.stiffness.max(0.0) * (1.0 + (o.tip_stiffness - 1.0) * along);
                    let pull = (homes[i] - self.now[i]) * stiff.max(0.0) + o.gravity;
                    let next = self.now[i] + (self.now[i] - self.was[i]) * keep + pull * (h * h);
                    self.was[i] = self.now[i];
                    self.now[i] = next;
                }
                for _ in 0..o.iterations.max(1) {
                    for k in 1..self.per {
                        let i = first + k;
                        // Its length from the point before, which is nearer
                        // the root and so has the say.
                        let off = self.now[i] - self.now[i - 1];
                        let far = off.length();
                        if far > 1e-12 {
                            self.now[i] = self.now[i - 1] + off * (self.lengths[i] / far);
                        }
                        if self.colliders.is_empty() {
                            continue;
                        }
                        let local = self.now[i].apply_matrix4(&back);
                        let mut moved = local;
                        for c in &self.colliders {
                            if let Some(clear) = c.clear(moved, o.radius) {
                                moved = clear;
                            }
                        }
                        if moved != local {
                            let out = moved.apply_matrix4(frame);
                            // Slowed along what it touches.
                            let push = out - self.now[i];
                            let slide = self.now[i] - self.was[i];
                            let n = push.normalize();
                            let along = slide - n * slide.dot(n);
                            self.was[i] = self.was[i] + along * o.friction.clamp(0.0, 1.0);
                            self.now[i] = out;
                        }
                    }
                }
            }
            self.crowd(h, frame, &back);
        }
        if self.now.iter().any(|p| !p.length_sq().is_finite()) {
            self.reset(frame);
        }
    }

    /// Strands on each other, over `h` seconds: speeds shared, and the
    /// crowded moved apart. In the space the strands were grown in, so
    /// that hair carried about as groomed is as crowded as it was.
    fn crowd(&mut self, h: f32, frame: &Matrix4, back: &Matrix4) {
        let o = self.options;
        let on = o.cell > 0.0 && o.cell.is_finite() && (o.cohesion > 0.0 || o.volume > 0.0);
        if !on {
            return;
        }
        if self.crowd.0 != o.cell || self.crowd.1.len() != self.rest.len() {
            let still = vec![Vector3::ZERO; self.rest.len()];
            let groomed = Crowd::of(o.cell, &self.rest, &still);
            self.crowd = (o.cell, self.rest.iter().map(|p| groomed.at(*p).0).collect());
        }
        let own: Vec<Vector3> = self.now.iter().map(|p| p.apply_matrix4(back)).collect();
        let speeds: Vec<Vector3> = (self.now.iter().zip(&self.was))
            .map(|(n, w)| *n - *w)
            .collect();
        let crowd = Crowd::of(o.cell, &own, &speeds);
        let share = 1.0 - (-o.cohesion.max(0.0) * h).exp();
        let step = (o.volume.max(0.0) * h).min(0.5) * o.cell;
        for i in (0..self.now.len()).filter(|i| i % self.per != 0) {
            let (many, speed, slope) = crowd.at(own[i]);
            if share > 0.0 {
                self.was[i] = self.now[i] - speeds[i].lerp(speed, share);
            }
            let over = many - self.crowd.1[i];
            if step > 0.0 && over > 0.0 && many > 0.0 {
                // Down the slope, by how much too crowded it is.
                let way = slope * (1.0 / many);
                let far = way.length();
                let way = if far > 1.0 { way * (1.0 / far) } else { way };
                let moved = (own[i] - way * (step * over / many)).apply_matrix4(frame);
                // Moved, not thrown: it has no more speed for it.
                self.was[i] = self.was[i] + (moved - self.now[i]);
                self.now[i] = moved;
            }
        }
        for i in (0..self.now.len()).filter(|i| i % self.per != 0) {
            let off = self.now[i] - self.now[i - 1];
            let far = off.length();
            if far > 1e-12 {
                self.now[i] = self.now[i - 1] + off * (self.lengths[i] / far);
            }
        }
    }

    /// Writes the strands as they are now into `strands`, in the space of
    /// the surface they grow on, to draw under it as grown strands are.
    /// `strands` are those the simulation was made from.
    pub fn write(&self, strands: &mut HairStrands) {
        let back = self.frame.map_or(Matrix4::identity(), |f| f.invert());
        for (to, p) in strands.points.iter_mut().zip(&self.now) {
            *to = p.apply_matrix4(&back);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::SphereGeometry;
    use crate::math::Quaternion;

    /// `count` strands of `segments` pieces, each going `way` from a root on
    /// the x axis.
    fn strands(count: usize, segments: usize, piece: f32, way: Vector3) -> HairStrands {
        let mut points = Vec::new();
        for s in 0..count {
            let root = Vector3::new(s as f32 * 0.3, 0.0, 0.0);
            points.extend((0..=segments).map(|k| root + way * (piece * k as f32)));
        }
        HairStrands {
            segments,
            points,
            tints: vec![[1.0; 3]; count],
            randoms: vec![0.5; count],
            normals: vec![way; count],
            lengths: vec![piece * segments as f32; count],
        }
    }

    fn run(sim: &mut HairSim, seconds: f32, frame: &Matrix4) {
        for _ in 0..(seconds * 60.0) as usize {
            sim.step(1.0 / 60.0, frame);
        }
    }

    #[test]
    fn limp_strands_hang_straight_down_at_their_lengths() {
        let hair = strands(3, 6, 0.1, Vector3::new(1.0, 0.0, 0.0));
        let options = HairSimOptions {
            stiffness: 0.0,
            damping: 4.0,
            ..HairSimOptions::default()
        };
        let mut sim = HairSim::new(&hair, options);
        run(&mut sim, 12.0, &Matrix4::identity());
        for s in 0..3 {
            for k in 0..=6 {
                let want = Vector3::new(s as f32 * 0.3, -0.1 * k as f32, 0.0);
                let got = sim.points()[s * 7 + k];
                assert!((got - want).length() < 2e-3, "{got:?} {want:?}");
            }
        }
    }

    #[test]
    fn stiff_strands_keep_their_shape_and_go_with_the_head() {
        let mut hair = strands(2, 5, 0.1, Vector3::new(0.0, 1.0, 0.0));
        let groomed = hair.points.clone();
        let options = HairSimOptions {
            gravity: Vector3::ZERO,
            stiffness: 300.0,
            tip_stiffness: 1.0,
            damping: 8.0,
            ..HairSimOptions::default()
        };
        let mut sim = HairSim::new(&hair, options);
        let frame = Matrix4::compose(
            Vector3::new(2.0, 1.0, -3.0),
            Quaternion::from_euler_xyz(0.5, 1.0, -0.7).normalize(),
            Vector3::new(1.0, 1.0, 1.0),
        );
        // Started there, nothing moves.
        run(&mut sim, 0.5, &frame);
        for (p, g) in sim.points().iter().zip(&groomed) {
            assert!((*p - g.apply_matrix4(&frame)).length() < 1e-5);
        }
        // The head jumps: the roots go at once, the tips late, and all
        // arrive. Lengths hold throughout.
        let there = Matrix4::translation(Vector3::new(0.0, 0.0, 0.4)).multiply(&frame);
        sim.step(1.0 / 60.0, &there);
        let tip = sim.points()[5];
        assert!((sim.points()[0] - groomed[0].apply_matrix4(&there)).length() < 1e-6);
        assert!((tip - groomed[5].apply_matrix4(&there)).length() > 0.1);
        for k in 1..=5 {
            let piece = (sim.points()[k] - sim.points()[k - 1]).length();
            assert!((piece - 0.1).abs() < 1e-5, "{piece}");
        }
        run(&mut sim, 5.0, &there);
        sim.write(&mut hair);
        for (p, g) in hair.points.iter().zip(&groomed) {
            assert!((*p - *g).length() < 2e-3, "{p:?} {g:?}");
        }
    }

    #[test]
    fn strands_lie_on_a_ball_and_not_in_it() {
        // Strands that start along x over a ball under them, and fall on it.
        let mut hair = strands(1, 12, 0.1, Vector3::new(1.0, 0.0, 0.0));
        hair.points
            .iter_mut()
            .for_each(|p| *p = *p + Vector3::new(-0.6, 0.62, 0.0));
        let ball = (Vector3::new(0.0, 0.0, 0.05), 0.6);
        let options = HairSimOptions {
            stiffness: 0.0,
            radius: 0.01,
            iterations: 4,
            ..HairSimOptions::default()
        };
        for mesh in [false, true] {
            let mut sim = HairSim::new(&hair, options);
            sim.colliders.push(if mesh {
                let mut g = SphereGeometry::new(ball.1, 48, 32);
                let at: Vec<f32> = (g.positions().unwrap())
                    .flat_map(|p| (p + ball.0).to_array())
                    .collect();
                g.set_attribute("position", crate::core::BufferAttribute::new(at, 3));
                HairCollider::Mesh(Surface::new(&g).unwrap())
            } else {
                HairCollider::Sphere {
                    center: ball.0,
                    radius: ball.1,
                }
            });
            let mut least = f32::INFINITY;
            for _ in 0..360 {
                sim.step(1.0 / 60.0, &Matrix4::identity());
                for p in &sim.points()[1..] {
                    least = least.min((*p - ball.0).length());
                }
            }
            // Never inside (a mesh ball's faces lie a little within it).
            assert!(least > 0.6, "{mesh} {least}");
            // It has fallen over the ball, and kept its length to a hundredth.
            let tip = sim.points()[12];
            assert!(tip.y < 0.3, "{tip:?}");
            let length: f32 = sim
                .points()
                .windows(2)
                .map(|w| (w[1] - w[0]).length())
                .sum();
            assert!((length - 1.2).abs() < 0.012, "{length}");
        }
    }

    #[test]
    fn a_capsule_keeps_strands_off_and_nothing_breaks_on_odd_input() {
        let c = HairCollider::Capsule {
            a: Vector3::new(-1.0, 0.0, 0.0),
            b: Vector3::new(1.0, 0.0, 0.0),
            radius: 0.5,
        };
        let out = c.clear(Vector3::new(0.3, 0.2, 0.0), 0.1).unwrap();
        assert!((out - Vector3::new(0.3, 0.6, 0.0)).length() < 1e-6);
        assert!(c.clear(Vector3::new(1.7, 0.0, 0.0), 0.1).is_none());
        let hair = strands(2, 3, 0.1, Vector3::new(0.0, 1.0, 0.0));
        let mut sim = HairSim::new(&hair, HairSimOptions::default());
        sim.step(0.0, &Matrix4::identity());
        sim.step(f32::NAN, &Matrix4::identity());
        sim.step(100.0, &Matrix4::identity());
        assert!(sim.points().iter().all(|p| p.length_sq().is_finite()));
        let none = HairStrands {
            points: Vec::new(),
            tints: Vec::new(),
            randoms: Vec::new(),
            normals: Vec::new(),
            lengths: Vec::new(),
            segments: 4,
        };
        HairSim::new(&none, HairSimOptions::default()).step(0.1, &Matrix4::identity());
    }

    /// A tuft of strands hanging side by side, a few to each cell.
    fn tuft() -> HairStrands {
        let mut hair = strands(0, 6, 0.05, Vector3::new(0.0, -1.0, 0.0));
        for (x, z) in (0..6).flat_map(|x| (0..6).map(move |z| (x, z))) {
            let root = Vector3::new(x as f32 * 0.02, 0.0, z as f32 * 0.02);
            hair.points
                .extend((0..=6).map(|k| root + Vector3::new(0.0, -0.05 * k as f32, 0.0)));
        }
        hair.tints = vec![[1.0; 3]; 36];
        hair.randoms = vec![0.5; 36];
        hair.normals = vec![Vector3::new(0.0, -1.0, 0.0); 36];
        hair.lengths = vec![0.3; 36];
        hair
    }

    fn loose(cell: f32, cohesion: f32, volume: f32) -> HairSimOptions {
        HairSimOptions {
            gravity: Vector3::ZERO,
            damping: 0.0,
            stiffness: 0.0,
            cell,
            cohesion,
            volume,
            ..HairSimOptions::default()
        }
    }

    /// Every other strand is given a push. Alone, the rest hang where
    /// they were; with cohesion they are carried along, and those pushed
    /// are held back.
    #[test]
    fn strands_close_together_carry_each_other() {
        let hair = tuft();
        let swing = |cohesion: f32| {
            let mut sim = HairSim::new(&hair, loose(0.05, cohesion, 0.0));
            sim.reset(&Matrix4::identity());
            for strand in (0..36).step_by(2) {
                for k in 1..7 {
                    // Faster towards the tip, as a strand swings.
                    sim.was[strand * 7 + k].x -= 0.002 * k as f32;
                }
            }
            run(&mut sim, 0.1, &Matrix4::identity());
            let tip = |strand: usize| sim.now[strand * 7 + 6].x - hair.points[strand * 7 + 6].x;
            let mean = |from: usize| (from..36).step_by(2).map(tip).sum::<f32>() / 18.0;
            (mean(0), mean(1))
        };
        let (pushed, others) = swing(0.0);
        assert!(pushed > 0.05 && others.abs() < 1e-6, "{pushed} {others}");
        let (held, carried) = swing(30.0);
        assert!(carried > 0.02 && held < pushed - 0.01, "{held} {carried}");
        // What they have between them is shared, not made.
        assert!(held + carried < pushed + 0.01, "{held} {carried} {pushed}");
    }

    /// A tuft pressed to a fifth of its width spreads again when strands
    /// keep their volume, and stays pressed when they do not.
    #[test]
    fn strands_pressed_together_push_apart() {
        let hair = tuft();
        let width_after = |volume: f32| {
            let mut sim = HairSim::new(&hair, loose(0.04, 0.0, volume));
            sim.reset(&Matrix4::identity());
            for (i, p) in sim.now.iter_mut().enumerate() {
                if i % 7 != 0 {
                    p.z = 0.05 + (p.z - 0.05) * 0.2;
                }
            }
            sim.was = sim.now.clone();
            run(&mut sim, 1.0, &Matrix4::identity());
            let tips: Vec<f32> = (0..36).map(|s| sim.now[s * 7 + 6].z).collect();
            tips.iter().cloned().fold(f32::MIN, f32::max)
                - tips.iter().cloned().fold(f32::MAX, f32::min)
        };
        let (flat, full) = (width_after(0.0), width_after(20.0));
        // Pressed, its lengths put right: still about a fifth of 0.1.
        assert!(flat < 0.045, "{flat}");
        assert!(full > flat * 1.5 && full < 0.2, "{flat} {full}");
    }

    /// Hair as it was groomed is as crowded as it was groomed, wherever
    /// the head is: nothing moves of itself.
    #[test]
    fn groomed_strands_are_left_alone_by_each_other() {
        let hair = tuft();
        let frame = Matrix4::compose(
            Vector3::new(3.3, -1.7, 0.41),
            Quaternion::from_euler_xyz(0.5, 1.1, -0.3),
            Vector3::new(1.0, 1.0, 1.0),
        );
        let mut sim = HairSim::new(&hair, loose(0.05, 20.0, 20.0));
        run(&mut sim, 0.5, &frame);
        for (now, rest) in sim.points().iter().zip(&hair.points) {
            assert!((*now - rest.apply_matrix4(&frame)).length() < 1e-4);
        }
        // Cells of no size, or of none that is a number: strands alone.
        for cell in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut sim = HairSim::new(&hair, loose(cell, 20.0, 20.0));
            sim.reset(&Matrix4::identity());
            sim.was.iter_mut().for_each(|p| p.x -= 0.001);
            run(&mut sim, 0.1, &Matrix4::identity());
            assert!(sim.points().iter().all(|p| p.length_sq().is_finite()));
        }
        // Far from the origin, and one strand alone.
        let far = Matrix4::compose(
            Vector3::new(1e7, 0.0, 0.0),
            Quaternion::identity(),
            Vector3::new(1.0, 1.0, 1.0),
        );
        let mut sim = HairSim::new(
            &strands(1, 4, 0.1, Vector3::new(0.0, -1.0, 0.0)),
            loose(1e-6, 5.0, 5.0),
        );
        run(&mut sim, 0.1, &far);
        assert!(sim.points().iter().all(|p| p.length_sq().is_finite()));
    }
}
