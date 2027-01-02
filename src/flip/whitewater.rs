//! Whitewater: the spray, foam and bubbles a rough liquid makes.
//!
//! A liquid's particles are too few and too big to be the white of a
//! breaking wave. These are made where the liquid is rough and follow it
//! without pushing back (Ihmsen et al., *Unified Spray, Foam and Bubbles
//! for Particle-Based Fluids*, 2012):
//!
//! - they are **made** where the liquid churns — where the flow turns on
//!   itself and traps air — and at crests, where the surface is moving
//!   outward fast; more of them the faster the liquid is going;
//! - in the air they are **spray**, and fall; at the surface they are
//!   **foam**, ride the liquid, and burst after a while; under it they are
//!   **bubbles**, dragged by the liquid and rising through it.
//!
//! What a particle is changes with where it is: a bubble that reaches the
//! surface is foam from then on.
//!
//! ```
//! use threers::flip::{FlipLiquid, FlipOptions, Whitewater, WhitewaterOptions};
//! use threers::math::Vector3;
//!
//! let mut tank = FlipLiquid::new(
//!     Vector3::new(0.0, 0.0, 0.0),
//!     Vector3::new(1.0, 0.6, 0.2),
//!     0.05,
//!     FlipOptions::default(),
//! );
//! tank.fill(&|p: Vector3| (p.x - 0.3).max(p.y - 0.5));
//! let mut white = Whitewater::new(WhitewaterOptions::default());
//! for _ in 0..30 {
//!     tank.step(1.0 / 60.0);
//!     white.step(&tank, 1.0 / 60.0);
//! }
//! // The dam has broken, and thrown up some white.
//! assert!(white.count() > 0);
//! ```

use super::{hash, FlipLiquid};
use crate::math::Vector3;

/// What a whitewater particle is just now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WhiteKind {
    /// In the air.
    Spray,
    /// At the surface.
    Foam,
    /// Under it.
    Bubble,
}

/// How whitewater is made and how it moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WhitewaterOptions {
    /// Particles made in a second by a cell of liquid that is churning as
    /// hard as counts.
    pub churn_rate: f32,
    /// Particles made in a second by a cell at a crest.
    pub crest_rate: f32,
    /// The churning — the flow's turning, in radians a second — at which
    /// particles begin to be made, and at which as many are made as will
    /// be.
    pub churn: [f32; 2],
    /// The speeds between which the liquid makes none and all of its
    /// whitewater: slow water, however it turns, makes none.
    pub speed: [f32; 2],
    /// How long foam lasts, in seconds: each particle between half and
    /// all of it.
    pub lifetime: f32,
    /// How hard bubbles rise: 1 is as hard as gravity pulls.
    pub buoyancy: f32,
    /// How much of the way to the liquid's velocity a bubble goes in a
    /// second.
    pub drag: f32,
    /// How much of its speed spray loses to the air in a second.
    pub air_drag: f32,
    /// No more particles than this: the oldest go first.
    pub max_particles: usize,
}

impl Default for WhitewaterOptions {
    fn default() -> Self {
        WhitewaterOptions {
            churn_rate: 400.0,
            crest_rate: 400.0,
            churn: [8.0, 40.0],
            speed: [0.8, 4.0],
            lifetime: 2.0,
            buoyancy: 2.0,
            drag: 8.0,
            air_drag: 0.1,
            max_particles: 1_000_000,
        }
    }
}

/// Spray, foam and bubbles.
#[derive(Debug, Clone)]
pub struct Whitewater {
    pub options: WhitewaterOptions,
    x: Vec<Vector3>,
    v: Vec<Vector3>,
    /// Seconds left as foam.
    life: Vec<f32>,
    kind: Vec<WhiteKind>,
    steps: u64,
}

/// How full the liquid is about a point below which it is air, and above
/// which the point is under the surface.
const AIR_BELOW: f32 = 0.2;
const UNDER_ABOVE: f32 = 0.85;

fn ramp(x: f32, [from, to]: [f32; 2]) -> f32 {
    if !(to > from) {
        return f32::from(x >= to);
    }
    ((x - from) / (to - from)).clamp(0.0, 1.0)
}

impl Whitewater {
    pub fn new(options: WhitewaterOptions) -> Whitewater {
        Whitewater {
            options,
            x: Vec::new(),
            v: Vec::new(),
            life: Vec::new(),
            kind: Vec::new(),
            steps: 0,
        }
    }

    pub fn count(&self) -> usize {
        self.x.len()
    }

    pub fn positions(&self) -> &[Vector3] {
        &self.x
    }

    pub fn velocities(&self) -> &[Vector3] {
        &self.v
    }

    /// What each particle is.
    pub fn kinds(&self) -> &[WhiteKind] {
        &self.kind
    }

    /// How long each has left as foam, in seconds.
    pub fn lives(&self) -> &[f32] {
        &self.life
    }

    /// How many of one kind there are.
    pub fn count_of(&self, kind: WhiteKind) -> usize {
        self.kind.iter().filter(|k| **k == kind).count()
    }

    /// Puts a particle in by hand, with a full life.
    pub fn add(&mut self, position: Vector3, velocity: Vector3) {
        if position.to_array().iter().all(|p| p.is_finite())
            && velocity.to_array().iter().all(|p| p.is_finite())
        {
            self.x.push(position);
            self.v.push(velocity);
            self.life.push(self.options.lifetime.max(0.0));
            self.kind.push(WhiteKind::Spray);
        }
    }

    pub fn clear(&mut self) {
        self.x.clear();
        self.v.clear();
        self.life.clear();
        self.kind.clear();
    }

    /// How full of liquid the tank is at `p`: 0 in the air, 1 well inside.
    fn fullness(liquid: &FlipLiquid, p: Vector3) -> f32 {
        liquid.full.at(liquid.grid(p).map(|g| g - 0.5))
    }

    /// Moves what there is on by `dt` and makes more, from a liquid that
    /// has just been stepped by the same.
    pub fn step(&mut self, liquid: &FlipLiquid, dt: f32) {
        if !(dt > 0.0) || !dt.is_finite() {
            return;
        }
        self.steps += 1;
        self.advance(liquid, dt);
        self.emit(liquid, dt);
        let most = self.options.max_particles;
        if self.x.len() > most {
            let over = self.x.len() - most;
            self.x.drain(..over);
            self.v.drain(..over);
            self.life.drain(..over);
            self.kind.drain(..over);
        }
    }

    fn advance(&mut self, liquid: &FlipLiquid, dt: f32) {
        let o = self.options;
        let gravity = liquid.options.gravity;
        let (lo, hi) = liquid.bounds();
        let edge = 1e-3 * liquid.cell;
        let mut keep = vec![true; self.x.len()];
        for i in 0..self.x.len() {
            let full = Self::fullness(liquid, self.x[i]);
            let flow = liquid.velocity_at(self.x[i]);
            let kind = if full < AIR_BELOW {
                WhiteKind::Spray
            } else if full > UNDER_ABOVE {
                WhiteKind::Bubble
            } else {
                WhiteKind::Foam
            };
            self.kind[i] = kind;
            match kind {
                WhiteKind::Spray => {
                    let slow = (-o.air_drag.max(0.0) * dt).exp();
                    self.v[i] = self.v[i] * slow + gravity * dt;
                }
                WhiteKind::Foam => {
                    self.v[i] = flow;
                    self.life[i] -= dt;
                }
                WhiteKind::Bubble => {
                    let pull = 1.0 - (-o.drag.max(0.0) * dt).exp();
                    self.v[i] = self.v[i] + (flow - self.v[i]) * pull - gravity * (o.buoyancy * dt);
                }
            }
            let mut to = self.x[i] + self.v[i] * dt;
            // Out of the solids; and what hits a dry wall or the dry floor
            // is a wet mark, not a particle.
            let free = liquid.outside(to);
            let hit = (free - to).length() > edge;
            to = free;
            let at_wall = (0..3).any(|a| {
                let (t, l, h) = (to.to_array()[a], lo.to_array()[a], hi.to_array()[a]);
                t <= l + 2.0 * edge || t >= h - 2.0 * edge
            });
            if kind == WhiteKind::Spray && (hit || at_wall) {
                keep[i] = false;
            }
            if hit && kind == WhiteKind::Bubble {
                self.v[i] = flow;
            }
            self.x[i] = to;
            if self.life[i] <= 0.0 || !to.to_array().iter().all(|p| p.is_finite()) {
                keep[i] = false;
            }
        }
        let mut k = keep.iter();
        self.x.retain(|_| *k.next().unwrap());
        let mut k = keep.iter();
        self.v.retain(|_| *k.next().unwrap());
        let mut k = keep.iter();
        self.life.retain(|_| *k.next().unwrap());
        let mut k = keep.iter();
        self.kind.retain(|_| *k.next().unwrap());
    }

    fn emit(&mut self, liquid: &FlipLiquid, dt: f32) {
        let o = self.options;
        let n = liquid.n;
        let h = liquid.cell;
        let [w, d, _] = n;
        let middle = |c: [usize; 3]| {
            liquid.lo + Vector3::new(c[0] as f32 + 0.5, c[1] as f32 + 0.5, c[2] as f32 + 0.5) * h
        };
        for i in 0..liquid.kinds.len() {
            if liquid.held[i] == 0 {
                continue;
            }
            let c = [i % w, i / w % d, i / (w * d)];
            let p = middle(c);
            let flow = liquid.velocity_at(p);
            let fast = ramp(flow.length(), o.speed);
            if fast <= 0.0 {
                continue;
            }
            // How the flow and the fullness change across the cell.
            let mut dv = [Vector3::ZERO; 3];
            let mut slope = [0.0f32; 3];
            for a in 0..3 {
                let mut e = [0.0f32; 3];
                e[a] = 0.5 * h;
                let e = Vector3::new(e[0], e[1], e[2]);
                dv[a] = (liquid.velocity_at(p + e) - liquid.velocity_at(p - e)) * (1.0 / h);
                slope[a] = (Self::fullness(liquid, p + e) - Self::fullness(liquid, p - e)) / h;
            }
            let curl = Vector3::new(dv[1].z - dv[2].y, dv[2].x - dv[0].z, dv[0].y - dv[1].x);
            let churn = ramp(curl.length(), o.churn);
            // A crest: at the surface, and the liquid going out through it.
            let out = Vector3::new(-slope[0], -slope[1], -slope[2]);
            let steep = out.length() * h;
            let full = liquid.full.of[i];
            let mut crest = 0.0;
            if steep > 0.25 && full < UNDER_ABOVE && flow.length() > 1e-6 {
                let along = out.normalize().dot(flow) / flow.length();
                crest = ramp(along, [0.4, 0.9]);
            }
            let want = (churn * o.churn_rate.max(0.0) + crest * o.crest_rate.max(0.0)) * fast * dt;
            if !(want > 0.0) {
                continue;
            }
            let mut r = hash(i as u64 ^ (self.steps << 32), 0x77_68_69_74_65);
            let mut next = || {
                r = r
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (r >> 40) as f32 / (1u64 << 24) as f32
            };
            // A part of a particle is a chance of one.
            let count = want.floor() as usize + usize::from(next() < want.fract());
            for _ in 0..count.min(64) {
                let at = p + Vector3::new(next() - 0.5, next() - 0.5, next() - 0.5) * h;
                let at = liquid.outside(at);
                let life = o.lifetime.max(0.0) * (0.5 + 0.5 * next());
                if life <= 0.0 {
                    continue;
                }
                self.x.push(at);
                self.v.push(liquid.velocity_at(at));
                self.life.push(life);
                self.kind.push(WhiteKind::Foam);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flip::FlipOptions;

    fn v(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::new(x, y, z)
    }

    /// A tank half full of water that has come to rest.
    fn pool() -> FlipLiquid {
        let mut l = FlipLiquid::new(
            v(0.0, 0.0, 0.0),
            v(0.6, 0.8, 0.3),
            0.05,
            FlipOptions::default(),
        );
        l.fill(&|p: Vector3| p.y - 0.4);
        for _ in 0..3 {
            l.step(1.0 / 60.0);
        }
        l
    }

    #[test]
    fn still_water_makes_none() {
        let mut l = pool();
        let mut white = Whitewater::new(WhitewaterOptions::default());
        for _ in 0..10 {
            l.step(1.0 / 60.0);
            white.step(&l, 1.0 / 60.0);
        }
        assert_eq!(white.count(), 0);
    }

    #[test]
    fn a_breaking_dam_makes_some_and_no_more_than_allowed() {
        let run = |most: usize| {
            let mut l = FlipLiquid::new(
                v(0.0, 0.0, 0.0),
                v(1.0, 0.8, 0.2),
                0.05,
                FlipOptions::default(),
            );
            l.fill(&|p: Vector3| (p.x - 0.3).max(p.y - 0.7));
            let mut white = Whitewater::new(WhitewaterOptions {
                max_particles: most,
                ..WhitewaterOptions::default()
            });
            let mut most_seen = 0;
            for _ in 0..40 {
                l.step(1.0 / 60.0);
                white.step(&l, 1.0 / 60.0);
                most_seen = most_seen.max(white.count());
            }
            (white, most_seen, l)
        };
        let (white, seen, l) = run(1_000_000);
        assert!(seen > 50, "{seen}");
        // All in the tank, all finite, all accounted for.
        let (lo, hi) = l.bounds();
        for p in white.positions() {
            assert!(
                p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y,
                "{p:?}"
            );
            assert!(p.z >= lo.z && p.z <= hi.z, "{p:?}");
        }
        assert_eq!(white.kinds().len(), white.count());
        assert_eq!(white.lives().len(), white.count());
        assert_eq!(white.velocities().len(), white.count());
        assert_eq!(
            white.count_of(WhiteKind::Spray)
                + white.count_of(WhiteKind::Foam)
                + white.count_of(WhiteKind::Bubble),
            white.count()
        );
        // The same again is the same.
        let (again, _, _) = run(1_000_000);
        assert_eq!(again.positions(), white.positions());
        // And a limit is kept.
        let (few, seen, _) = run(20);
        assert!(seen <= 20 && few.count() <= 20, "{seen}");
        assert!(seen > 0);
    }

    #[test]
    fn spray_falls_bubbles_rise_and_foam_bursts() {
        let l = pool();
        let dt = 1.0 / 60.0;
        let mut white = Whitewater::new(WhitewaterOptions {
            churn_rate: 0.0,
            crest_rate: 0.0,
            lifetime: 0.5,
            air_drag: 0.0,
            ..WhitewaterOptions::default()
        });
        // One in the air, one deep down.
        white.add(v(0.3, 0.7, 0.15), Vector3::ZERO);
        white.add(v(0.3, 0.1, 0.15), Vector3::ZERO);
        white.step(&l, dt);
        assert_eq!(white.kinds(), [WhiteKind::Spray, WhiteKind::Bubble]);
        for _ in 1..6 {
            white.step(&l, dt);
        }
        // Six steps of falling: g·dt²·(1+2+…+6).
        let fell = 0.7 - white.positions()[0].y;
        let want = 9.81 * dt * dt * 21.0;
        assert!((fell - want).abs() < 0.02 * want, "{fell} against {want}");
        assert!(
            white.positions()[1].y > 0.1 + 0.01,
            "{:?}",
            white.positions()[1]
        );
        assert_eq!(white.lives(), [0.5, 0.5]);
        // Both reach the surface and are foam there, at the water's level.
        let mut foamed = 0;
        for _ in 0..40 {
            white.step(&l, dt);
            if white.count() == 2 && white.kinds().iter().all(|k| *k == WhiteKind::Foam) {
                foamed += 1;
                for p in white.positions() {
                    assert!((p.y - 0.4).abs() < 0.08, "{p:?}");
                }
            }
        }
        assert!(foamed > 5, "{foamed}");
        // And half a second of being foam later there is none.
        for _ in 0..40 {
            white.step(&l, dt);
        }
        assert_eq!(white.count(), 0);
    }

    #[test]
    fn spray_that_hits_the_dry_floor_is_gone_and_odd_input_is_harmless() {
        let mut l = FlipLiquid::new(
            v(0.0, 0.0, 0.0),
            v(0.6, 0.6, 0.3),
            0.05,
            FlipOptions::default(),
        );
        l.fill(&|p: Vector3| (p.x - 0.1).max(p.y - 0.1));
        l.step(1e-4);
        let mut white = Whitewater::new(WhitewaterOptions {
            churn_rate: 0.0,
            crest_rate: 0.0,
            ..WhitewaterOptions::default()
        });
        white.add(v(0.5, 0.1, 0.15), v(0.0, -3.0, 0.0));
        white.add(v(f32::NAN, 0.1, 0.15), Vector3::ZERO);
        white.add(v(0.5, 0.1, 0.15), v(f32::INFINITY, 0.0, 0.0));
        assert_eq!(white.count(), 1);
        white.step(&l, 0.0);
        white.step(&l, f32::NAN);
        assert_eq!(white.count(), 1);
        for _ in 0..10 {
            white.step(&l, 1.0 / 60.0);
        }
        assert_eq!(white.count(), 0);
        // An empty tank is no trouble either.
        let empty = FlipLiquid::new(
            v(0.0, 0.0, 0.0),
            v(0.6, 0.6, 0.3),
            0.05,
            FlipOptions::default(),
        );
        white.add(v(0.3, 0.3, 0.15), Vector3::ZERO);
        white.step(&empty, 1.0 / 60.0);
        assert_eq!(white.count(), 1);
        white.clear();
        assert_eq!(white.count(), 0);
    }
}
