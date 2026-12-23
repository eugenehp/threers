//! Pool-ball physics, after David Alciatore's ("Dr. Dave") technical proofs
//! for *The Illustrated Principles of Pool and Billiards*
//! (<https://drdavepoolinfo.com/technical-proof/>). Each model below names the
//! proof it comes from, and the tests check the simulation against the
//! numbers the proofs work out.
//!
//! The frame is the table's: `x` along its length, `y` across it, `z` up, the
//! origin at the centre of the bed, a ball's centre at `z = 0`. SI units.
//!
//! - **Cue strike** (TP A.30): stick and ball exchange momentum with an
//!   efficiency set by the tip's coefficient of restitution; the spin is the
//!   angular impulse of a tip offset from centre. Sidespin squirts the cue
//!   ball away from the side struck (TP A.31). The cue is level, so there is
//!   no swerve or massé.
//! - **Cloth** (TP 4.1, B.2): a sliding ball's contact point slows at
//!   `7/2 μ g` until it rolls (5/7 of a stun ball's speed); a rolling ball
//!   decelerates at `μr g`; sidespin dies at 10 rad/s².
//! - **Ball on ball** (TP A.5, A.14, A.27): a normal impulse with restitution
//!   0.94 and a friction impulse at the contact point, limited by friction
//!   that falls with sliding speed (Marlow's data as TP A.14 fits it) and by
//!   the sliding stopping during impact. That one impulse gives cut- and
//!   spin-induced throw and spin transfer.
//! - **Cushions** (TP 7.3, 6.3, B.6): restitution 0.7; the nose meets the ball
//!   above its centre, so the bounce turns topspin into draw as TP 7.3 works
//!   out. Friction along the cushion (what running english uses) is not in
//!   those proofs, which neglect it; here it is the same impulse model as
//!   between balls.
//! - **Pockets** (TP 3.5, 3.6): the proofs' mouths, wall angles, shelves
//!   and holes; a ball drops once its centre is over the hole, which lets a
//!   slow ball into a side pocket up to TP 3.5's 68° and no further.

use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// Ball radius: a 2¼ inch ball.
pub const R: f64 = 0.028575;
/// Ball mass: 6 oz.
pub const M: f64 = 0.170;
const G: f64 = 9.81;

/// Everything the models take, at the proofs' typical values.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Ball–cloth sliding friction (TP 4.1, B.6).
    pub mu_slide: f64,
    /// Ball–cloth rolling resistance (TP B.2, B.6).
    pub mu_roll: f64,
    /// How fast the cloth stops a ball spinning in place, rad/s² (TP B.2).
    pub spin_decel: f64,
    /// Ball–ball coefficient of restitution (TP A.5).
    pub e_ball: f64,
    /// Ball–ball friction `a + b·exp(−c·v)` against sliding speed (TP A.14).
    pub mu_ball: (f64, f64, f64),
    /// Ball–cushion coefficient of restitution (TP 7.3, B.6).
    pub e_rail: f64,
    /// Friction under the ball while the cushion presses it down (TP 7.3).
    pub mu_rail_table: f64,
    /// Height of the cushion nose above the ball's centre (TP 7.3: 0.08 R).
    pub rail_height: f64,
    /// Ball–cushion friction along the cushion. Not from the proofs.
    pub mu_cushion: f64,
    /// Cue tip coefficient of restitution, leather tip (TP A.30).
    pub e_tip: f64,
    /// Ball-to-stick mass ratio: 6 oz ball, 19 oz cue (TP A.30).
    pub stick_ratio: f64,
    /// Ball-to-shaft-endmass ratio, for squirt (TP A.31: 15 is a high-squirt
    /// shaft, 40 a low-squirt one).
    pub endmass_ratio: f64,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            mu_slide: 0.2,
            mu_roll: 0.01,
            spin_decel: 10.0,
            e_ball: 0.94,
            mu_ball: (9.951e-3, 0.108, 1.088),
            e_rail: 0.7,
            mu_rail_table: 0.17,
            rail_height: 0.08 * R,
            mu_cushion: 0.2,
            e_tip: 0.73,
            stick_ratio: 6.0 / 19.0,
            endmass_ratio: 25.0,
        }
    }
}

impl Params {
    /// Ball–ball friction at a sliding speed (TP A.14's fit to Marlow).
    pub fn mu_ball(&self, sliding: f64) -> f64 {
        let (a, b, c) = self.mu_ball;
        a + b * (-c * sliding).exp()
    }

    /// The fraction of the stick's energy a centre-ball hit keeps
    /// (TP A.30, Equation 23).
    pub fn tip_efficiency(&self) -> f64 {
        let (e, mr) = (self.e_tip, self.stick_ratio);
        ((1.0 - mr * e).powi(2) + mr * (1.0 + e).powi(2)) / (1.0 + mr).powi(2)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub const fn v3(x: f64, y: f64, z: f64) -> V3 {
    V3 { x, y, z }
}

const Z: V3 = v3(0.0, 0.0, 1.0);

impl V3 {
    pub fn dot(self, o: V3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: V3) -> V3 {
        v3(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn norm(self) -> V3 {
        let l = self.len();
        if l > 0.0 {
            self * (1.0 / l)
        } else {
            self
        }
    }
    /// The part in the table's plane.
    pub fn flat(self) -> V3 {
        v3(self.x, self.y, 0.0)
    }
    /// Turned by `a` radians about `z`.
    pub fn rotate(self, a: f64) -> V3 {
        let (s, c) = a.sin_cos();
        v3(c * self.x - s * self.y, s * self.x + c * self.y, self.z)
    }
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f64> for V3 {
    type Output = V3;
    fn mul(self, s: f64) -> V3 {
        v3(self.x * s, self.y * s, self.z * s)
    }
}
impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}
impl AddAssign for V3 {
    fn add_assign(&mut self, o: V3) {
        *self = *self + o;
    }
}
impl SubAssign for V3 {
    fn sub_assign(&mut self, o: V3) {
        *self = *self - o;
    }
}

/// Angular velocity change from an impulse `j` at `r` from the centre.
fn spin_from(r: V3, j: V3) -> V3 {
    r.cross(j) * (5.0 / (2.0 * M * R * R))
}

#[derive(Clone, Copy, Debug)]
pub struct Ball {
    pub pos: V3,
    pub vel: V3,
    pub spin: V3,
    /// Orientation, `[w, x, y, z]`, for drawing: integrated from `spin`.
    pub orient: [f64; 4],
    pub on_table: bool,
}

impl Ball {
    pub fn at(pos: V3) -> Self {
        Self {
            pos,
            vel: V3::default(),
            spin: V3::default(),
            orient: [1.0, 0.0, 0.0, 0.0],
            on_table: true,
        }
    }

    /// Velocity of the point touching the cloth.
    pub fn slip(&self) -> V3 {
        self.vel + self.spin.cross(v3(0.0, 0.0, -R))
    }

    pub fn moving(&self) -> bool {
        self.on_table && (self.vel.len() > 0.0 || self.spin.len() > 0.0)
    }

    fn turn(&mut self, dt: f64) {
        let w = self.spin.len();
        if w == 0.0 {
            return;
        }
        let a = self.spin * (1.0 / w);
        let (s, c) = (0.5 * w * dt).sin_cos();
        let d = [c, a.x * s, a.y * s, a.z * s];
        let q = self.orient;
        let mut n = [
            d[0] * q[0] - d[1] * q[1] - d[2] * q[2] - d[3] * q[3],
            d[0] * q[1] + d[1] * q[0] + d[2] * q[3] - d[3] * q[2],
            d[0] * q[2] - d[1] * q[3] + d[2] * q[0] + d[3] * q[1],
            d[0] * q[3] + d[1] * q[2] - d[2] * q[1] + d[3] * q[0],
        ];
        let l = n.iter().map(|v| v * v).sum::<f64>().sqrt();
        n.iter_mut().for_each(|v| *v /= l);
        self.orient = n;
    }
}

/// How the cue meets the ball: TP A.30's level stroke.
#[derive(Clone, Copy, Debug)]
pub struct Stroke {
    /// Unit direction of the stick, in the table's plane.
    pub aim: V3,
    /// Stick speed at impact, m/s.
    pub speed: f64,
    /// Tip offset right of centre, in ball radii.
    pub side: f64,
    /// Tip offset above centre, in ball radii (0.4 is natural roll).
    pub height: f64,
}

/// Past half a radius off centre the tip slips off: a miscue (TP A.30).
pub const MISCUE: f64 = 0.5;

/// Ball speed and spin from a stroke, and the direction the ball leaves in.
pub fn strike(p: &Params, s: &Stroke) -> (V3, V3) {
    let aim = s.aim.flat().norm();
    let off = (s.side * s.side + s.height * s.height).sqrt();
    // TP A.30, Equation 18 solved for the ball speed: momentum, and energy
    // short by the tip's inefficiency, with the spin's share growing as the
    // offset squared.
    let mr = p.stick_ratio;
    let a = 1.0 + mr + 2.5 * off * off;
    let disc = (1.0 - a * (1.0 - p.tip_efficiency()) / mr).max(0.0);
    let vb = s.speed * (1.0 + disc.sqrt()) / a;
    // Equation 6: the angular impulse of the offset tip.
    let right = aim.cross(Z);
    let r = (right * s.side + Z * s.height) * R;
    let spin = r.cross(aim) * (5.0 * vb / (2.0 * R * R));
    // TP A.31, Equation 13: squirt away from the side struck.
    let b = s.side.abs().min(1.0);
    let squirt =
        (2.5 * b * (1.0 - b * b).sqrt()).atan2(1.0 + p.endmass_ratio + 2.5 * (1.0 - b * b));
    let dir = aim.rotate(squirt * s.side.signum());
    (dir * vb, spin)
}

/// A straight piece of cushion nose; `normal` points onto the bed.
#[derive(Clone, Copy, Debug)]
pub struct Cushion {
    pub a: V3,
    pub b: V3,
}

impl Cushion {
    fn closest(&self, p: V3) -> V3 {
        let d = self.b - self.a;
        let t = ((p - self.a).dot(d) / d.dot(d)).clamp(0.0, 1.0);
        self.a + d * t
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pocket {
    /// Centre of the hole.
    pub centre: V3,
    pub radius: f64,
    /// Points out of the table along the pocket's centre line.
    pub out: V3,
}

impl Pocket {
    /// A ball drops once its centre is over the hole (TP 3.5, 3.6).
    fn holds(&self, p: V3) -> bool {
        (p - self.centre).len() < self.radius
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Balls(usize, usize),
    Cushion(usize),
    Pocket(usize, usize),
}

pub struct Table {
    pub params: Params,
    /// Playing surface between the cushion noses: 100 × 50 in, a 9 ft table.
    pub length: f64,
    pub width: f64,
    pub cushions: Vec<Cushion>,
    pub pockets: Vec<Pocket>,
    pub balls: Vec<Ball>,
    pub events: Vec<Event>,
}

/// Fixed simulation step: a ball at break speed moves a sixth of its radius.
pub const DT: f64 = 1.0 / 2000.0;

impl Table {
    pub fn new(params: Params) -> Self {
        let (length, width) = (2.54, 1.27);
        let mut t = Self {
            params,
            length,
            width,
            cushions: Vec::new(),
            pockets: Vec::new(),
            balls: Vec::new(),
            events: Vec::new(),
        };
        t.build_rails();
        t
    }

    /// Cushions and pockets, with TP 3.5's side pocket and TP 3.6's corner:
    /// the mouth `p` between the jaws on the cushion noses, the facings
    /// (walls) at `wall` to the pocket's centre line, closing in, and the
    /// hole's edge the shelf depth `b` behind the mouth.
    fn build_rails(&mut self) {
        let inch = 0.0254;
        let (hl, hw) = (self.length / 2.0, self.width / 2.0);
        // (p, wall, hole radius, b)
        let corner = (4.5875 * inch, 7f64.to_radians(), 2.75 * inch, 1.125 * inch);
        let side = (5.0625 * inch, 14f64.to_radians(), 3.0 * inch, 0.1875 * inch);
        let cj = corner.0 / std::f64::consts::SQRT_2;
        let sj = side.0 / 2.0;
        let hole = |mouth: V3, out: V3, (_, _, r, b): (f64, f64, f64, f64)| mouth + out * (b + r);
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                let out = v3(sx, sy, 0.0).norm();
                let mouth = v3(sx * (hl - cj / 2.0), sy * (hw - cj / 2.0), 0.0);
                self.pockets.push(Pocket {
                    centre: hole(mouth, out, corner),
                    radius: corner.2,
                    out,
                });
            }
        }
        for sy in [-1.0, 1.0] {
            let out = v3(0.0, sy, 0.0);
            self.pockets.push(Pocket {
                centre: hole(v3(0.0, sy * hw, 0.0), out, side),
                radius: side.2,
                out,
            });
        }
        // One rail from jaw to jaw, with a facing at each end running back
        // until it meets its pocket's hole.
        let pockets = self.pockets.clone();
        let mut rail = |j0: V3, j1: V3, k0: usize, k1: usize, w0: f64, w1: f64| {
            let facing = |j: V3, k: &Pocket, wall: f64| {
                // The centre line's direction turned by the wall angle toward
                // the jaw's side, so the facings close in toward the hole.
                let across = (j - k.centre) - k.out * (j - k.centre).dot(k.out);
                let turn = if k.out.cross(across).z > 0.0 {
                    -wall
                } else {
                    wall
                };
                let dir = k.out.rotate(turn);
                // First point within the hole: |j + dir s − c| = r.
                let m = j - k.centre;
                let (b, c) = (m.dot(dir), m.dot(m) - k.radius * k.radius);
                let s = -b - (b * b - c).max(0.0).sqrt();
                j + dir * s.max(0.0)
            };
            let (f0, f1) = (facing(j0, &pockets[k0], w0), facing(j1, &pockets[k1], w1));
            self.cushions.push(Cushion { a: f0, b: j0 });
            self.cushions.push(Cushion { a: j0, b: j1 });
            self.cushions.push(Cushion { a: j1, b: f1 });
        };
        let (wc, ws) = (corner.1, side.1);
        // Pockets 0–3 are the corners (−x−y, −x+y, +x−y, +x+y), 4–5 the sides.
        for (sy, c0, c1, sp) in [(-1.0, 0, 2, 4), (1.0, 1, 3, 5)] {
            rail(
                v3(-hl + cj, sy * hw, 0.0),
                v3(-sj, sy * hw, 0.0),
                c0,
                sp,
                wc,
                ws,
            );
            rail(
                v3(sj, sy * hw, 0.0),
                v3(hl - cj, sy * hw, 0.0),
                sp,
                c1,
                ws,
                wc,
            );
        }
        for (sx, c0, c1) in [(-1.0, 0, 1), (1.0, 2, 3)] {
            rail(
                v3(sx * hl, -hw + cj, 0.0),
                v3(sx * hl, hw - cj, 0.0),
                c0,
                c1,
                wc,
                wc,
            );
        }
    }

    pub fn moving(&self) -> bool {
        self.balls.iter().any(|b| b.moving())
    }

    pub fn shoot(&mut self, cue: usize, stroke: &Stroke) {
        let (vel, spin) = strike(&self.params, stroke);
        self.balls[cue].vel = vel;
        self.balls[cue].spin = spin;
    }

    /// Advance by `DT`.
    pub fn step(&mut self) {
        let p = self.params;
        for b in self.balls.iter_mut().filter(|b| b.on_table) {
            cloth(&p, b, DT);
            b.turn(DT);
        }
        self.collide_balls();
        self.collide_cushions();
        for (i, b) in self.balls.iter_mut().enumerate() {
            if !b.on_table {
                continue;
            }
            if let Some(k) = self.pockets.iter().position(|k| k.holds(b.pos)) {
                b.on_table = false;
                b.vel = V3::default();
                b.spin = V3::default();
                self.events.push(Event::Pocket(i, k));
            }
        }
    }

    fn collide_balls(&mut self) {
        let n = self.balls.len();
        // Sequential impulses, repeated so a frozen rack passes a hit through.
        for _ in 0..16 {
            let mut any = false;
            for i in 0..n {
                for j in i + 1..n {
                    let (bi, bj) = (self.balls[i], self.balls[j]);
                    if !bi.on_table || !bj.on_table {
                        continue;
                    }
                    let d = bj.pos - bi.pos;
                    let dist = d.len();
                    let closing = (bi.vel - bj.vel).dot(d);
                    if dist >= 2.0 * R || closing <= 0.0 {
                        continue;
                    }
                    // Back up to the moment they touched, collide there, and
                    // go on for the time backed up.
                    let dv = bj.vel - bi.vel;
                    let back = touch_time(d, dv, 2.0 * R);
                    let (mut bi, mut bj) = (bi, bj);
                    bi.pos -= bi.vel * back;
                    bj.pos -= bj.vel * back;
                    ball_ball(&self.params, &mut bi, &mut bj);
                    bi.pos += bi.vel * back;
                    bj.pos += bj.vel * back;
                    separate(&mut bi, &mut bj);
                    self.balls[i] = bi;
                    self.balls[j] = bj;
                    self.events.push(Event::Balls(i, j));
                    any = true;
                }
            }
            if !any {
                break;
            }
        }
    }

    fn collide_cushions(&mut self) {
        for (i, b) in self.balls.iter_mut().enumerate() {
            if !b.on_table {
                continue;
            }
            for c in &self.cushions {
                let q = c.closest(b.pos);
                let d = b.pos - q;
                let dist = d.len();
                if dist >= R || dist == 0.0 {
                    continue;
                }
                let into = -(d * (1.0 / dist));
                let vn = b.vel.dot(into);
                if vn <= 0.0 {
                    continue;
                }
                let back = ((R - dist) / vn).min(DT);
                b.pos -= b.vel * back;
                cushion(&self.params, b, into);
                b.pos += b.vel * back;
                let q = c.closest(b.pos);
                let d = b.pos - q;
                if d.len() < R {
                    b.pos = q + d.norm() * R;
                }
                self.events.push(Event::Cushion(i));
            }
        }
    }
}

/// How long ago two centres `d` apart, closing at `-dv`, were `gap` apart.
fn touch_time(d: V3, dv: V3, gap: f64) -> f64 {
    // |d − dv·t|² = gap², the root with t ≥ 0.
    let a = dv.dot(dv);
    if a == 0.0 {
        return 0.0;
    }
    let b = -2.0 * d.dot(dv);
    let c = d.dot(d) - gap * gap;
    let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
    ((-b + disc) / (2.0 * a)).clamp(0.0, DT)
}

fn separate(a: &mut Ball, b: &mut Ball) {
    let d = b.pos - a.pos;
    let dist = d.len();
    if dist < 2.0 * R && dist > 0.0 {
        let push = d * ((2.0 * R - dist) / dist * 0.5);
        a.pos -= push;
        b.pos += push;
    }
}

/// One step of a ball on the cloth (TP 4.1, B.2).
fn cloth(p: &Params, b: &mut Ball, dt: f64) {
    let start = b.vel;
    // Sidespin dies at a constant rate (TP B.2, Equation 17).
    let wz = b.spin.z;
    b.spin.z = wz.signum() * (wz.abs() - p.spin_decel * dt).max(0.0);
    let u = b.slip();
    let ul = u.len();
    let mut rolling_for = dt;
    if ul > 1e-9 {
        // Sliding: friction against the slip slows the contact point at
        // 7/2 μ g (TP 4.1); stop at rolling if it gets there within the step.
        let rate = 3.5 * p.mu_slide * G;
        let t = (ul / rate).min(dt);
        let f = u * (-p.mu_slide * M * G * t / ul);
        b.vel += f * (1.0 / M);
        let w = spin_from(v3(0.0, 0.0, -R), f);
        b.spin.x += w.x;
        b.spin.y += w.y;
        rolling_for = dt - t;
    }
    if rolling_for > 0.0 {
        // Rolling: resistance at μr g (TP B.2, Equation 2), spin following.
        let s = b.vel.len();
        let s2 = (s - p.mu_roll * G * rolling_for).max(0.0);
        b.vel = if s > 0.0 { b.vel * (s2 / s) } else { b.vel };
        b.spin.x = -b.vel.y / R;
        b.spin.y = b.vel.x / R;
    }
    b.vel.z = 0.0;
    if b.vel.len() < 1e-4 && b.slip().len() < 1e-4 {
        b.vel = V3::default();
        b.spin.x = 0.0;
        b.spin.y = 0.0;
    }
    b.pos += (start + b.vel) * (0.5 * dt);
}

/// Ball `a` meets ball `b` (TP A.5, A.14, A.27).
fn ball_ball(p: &Params, a: &mut Ball, b: &mut Ball) {
    let n = (b.pos - a.pos).flat().norm();
    let vn = (a.vel - b.vel).dot(n);
    if vn <= 0.0 {
        return;
    }
    // Normal impulse, with restitution (TP A.5, Equation 8).
    let jn = M * (1.0 + p.e_ball) * vn / 2.0;
    // The contact points slide past each other with the balls' tangential
    // motion and spin (TP A.14, Equation 3); friction acts against it, limited
    // by μ and by the sliding stopping during the impact (Equations 7 and 14).
    let ca = a.vel + a.spin.cross(n * R);
    let cb = b.vel + b.spin.cross(n * -R);
    let rel = ca - cb;
    let rel = rel - n * rel.dot(n);
    let sliding = rel.len();
    let mut jt = V3::default();
    if sliding > 1e-9 {
        let mag = (p.mu_ball(sliding) * jn).min(M * sliding / 7.0);
        jt = rel * (-mag / sliding);
    }
    let on_a = -n * jn + jt;
    a.vel += on_a.flat() * (1.0 / M);
    b.vel -= on_a.flat() * (1.0 / M);
    a.spin += spin_from(n * R, jt);
    b.spin += spin_from(n * -R, -jt);
}

/// A ball meets a cushion; `into` points from the ball into the cushion.
fn cushion(p: &Params, b: &mut Ball, into: V3) {
    let vn = b.vel.dot(into);
    if vn <= 0.0 {
        return;
    }
    let e = p.e_rail;
    let a = p.rail_height;
    // The normal speed comes back at e (TP 6.3).
    b.vel -= into * ((1.0 + e) * vn);
    // TP 7.3: the vertical-plane spin, positive as topspin into the cushion.
    // The cushion's impulse acts `a` above the centre, and the table's
    // friction under the ball, pressed down by it, acts with the spin
    // (topspin) or against it (draw); with no spin (stun) it does not act.
    // Sliding friction is all or nothing, so any spin either way takes the
    // full μ; a twentieth of a roll either side of stun ramps between them
    // so a ball does not jump from one case to the other.
    let k = Z.cross(into);
    let s = b.spin.dot(k);
    let roll = vn / R;
    let sigma = (s / (0.05 * roll)).clamp(-1.0, 1.0);
    let kick = 5.0 * (1.0 + e) * vn / (2.0 * R * R) * (sigma * p.mu_rail_table * R + a);
    b.spin -= k * kick;
    // Along the cushion: friction at the nose against the contact point's
    // slip, limited like the balls' by μ and by the slip stopping.
    let jn = M * (1.0 + e) * vn;
    let r = into * (R * R - a * a).sqrt() + Z * a;
    let u = (b.vel + b.spin.cross(r)).dot(k);
    let mag = (p.mu_cushion * jn).min(2.0 * M * u.abs() / 7.0);
    let jt = k * (-mag * u.signum());
    b.vel += jt * (1.0 / M);
    b.spin += spin_from(r, jt);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(balls: &[V3]) -> Table {
        let mut t = Table::new(Params::default());
        t.balls = balls.iter().map(|p| Ball::at(*p)).collect();
        t
    }

    fn run(t: &mut Table, seconds: f64) {
        for _ in 0..(seconds / DT) as usize {
            t.step();
        }
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * b.abs().max(1e-9)
    }

    /// TP A.30, Equation 22: a centre-ball hit sends the ball off at
    /// (1 + e)/(1 + mr) of the stick's speed.
    #[test]
    fn centre_ball_speed_matches_tip_restitution() {
        let p = Params::default();
        let s = Stroke {
            aim: v3(1.0, 0.0, 0.0),
            speed: 2.0,
            side: 0.0,
            height: 0.0,
        };
        let (v, w) = strike(&p, &s);
        let want = (1.0 + p.e_tip) / (1.0 + p.stick_ratio) * 2.0;
        assert!(close(v.len(), want, 1e-9), "{} vs {want}", v.len());
        assert_eq!(w, V3::default());
    }

    /// TP 4.2: a tip 2/5 R above centre gives natural roll at once.
    #[test]
    fn two_fifths_up_rolls_immediately() {
        let p = Params::default();
        let s = Stroke {
            aim: v3(0.0, 1.0, 0.0),
            speed: 2.0,
            side: 0.0,
            height: 0.4,
        };
        let mut b = Ball::at(V3::default());
        (b.vel, b.spin) = strike(&p, &s);
        assert!(b.slip().len() < 1e-9 * b.vel.len(), "slip {:?}", b.slip());
    }

    /// TP A.31: right english squirts the ball left, by the proof's 3.47° at
    /// half a radius on a shaft with mass ratio 15.
    #[test]
    fn squirt_matches_proof() {
        let p = Params {
            endmass_ratio: 15.0,
            ..Params::default()
        };
        let s = Stroke {
            aim: v3(1.0, 0.0, 0.0),
            speed: 2.0,
            side: 0.5,
            height: 0.0,
        };
        let (v, w) = strike(&p, &s);
        let deg = v.y.atan2(v.x).to_degrees();
        assert!(close(deg, 3.466, 1e-3), "{deg}");
        // Struck right of centre: pushed forward on the right, it turns
        // anticlockwise seen from above.
        assert!(w.z > 0.0);
    }

    /// TP 4.1: a stun ball rolls after 12 v²/(49 μ g), at 5/7 of its speed.
    #[test]
    fn stun_ball_rolls_at_five_sevenths() {
        let v = 2.0;
        let mut t = table(&[v3(-1.0, 0.0, 0.0)]);
        t.balls[0].vel = v3(v, 0.0, 0.0);
        let mut x = None;
        for _ in 0..4000 {
            t.step();
            if x.is_none() && t.balls[0].slip().len() < 1e-6 {
                x = Some((t.balls[0].pos.x + 1.0, t.balls[0].vel.x));
            }
        }
        let (d, speed) = x.expect("it rolls");
        let mu = t.params.mu_slide;
        assert!(close(d, 12.0 * v * v / (49.0 * mu * G), 0.01), "{d}");
        // Rolling resistance acts once it rolls, so a step's worth of slack.
        assert!(close(speed, 5.0 / 7.0 * v, 0.002), "{speed}");
    }

    /// TP B.6: a rolling ball stops after v²/(2 μr g).
    #[test]
    fn rolling_ball_stops_where_rolling_resistance_says() {
        let v = 0.5;
        let mut t = table(&[v3(-1.0, 0.0, 0.0)]);
        t.cushions.clear();
        t.pockets.clear();
        t.balls[0].vel = v3(v, 0.0, 0.0);
        t.balls[0].spin = v3(0.0, v / R, 0.0);
        run(&mut t, 6.0);
        assert!(!t.moving());
        let d = t.balls[0].pos.x + 1.0;
        assert!(close(d, v * v / (2.0 * 0.01 * G), 0.005), "{d}");
    }

    /// TP A.5: a full stun hit leaves the cue ball with (1 − e)/2 of its
    /// speed and gives the object ball (1 + e)/2.
    #[test]
    fn full_stun_hit_passes_the_speed_on() {
        let mut t = table(&[v3(-0.2, 0.0, 0.0), v3(0.2, 0.0, 0.0)]);
        t.balls[0].vel = v3(1.5, 0.0, 0.0);
        let mut seen = None;
        for _ in 0..1000 {
            t.step();
            if t.events.iter().any(|e| matches!(e, Event::Balls(..))) {
                seen = Some((t.balls[0].vel.x, t.balls[1].vel.x));
                break;
            }
        }
        let (cb, ob) = seen.expect("they meet");
        let v = cb + ob; // momentum, before the step's cloth friction
        let e = t.params.e_ball;
        assert!(close(ob / v, (1.0 + e) / 2.0, 1e-3), "{}", ob / v);
        assert!(close(cb / v, (1.0 - e) / 2.0, 1e-2), "{}", cb / v);
    }

    /// Object ball direction for a cut at `phi` with the cue ball at `v`
    /// carrying `spin`, from the simulation, against the line of centres.
    fn throw_degrees(phi: f64, v: f64, spin: V3, e: f64) -> f64 {
        let p = Params {
            e_ball: e,
            ..Params::default()
        };
        let mut a = Ball::at(V3::default());
        let n = v3(phi.cos(), phi.sin(), 0.0);
        let mut b = Ball::at(n * (2.0 * R));
        a.vel = v3(v, 0.0, 0.0);
        a.spin = spin;
        ball_ball(&p, &mut a, &mut b);
        let along = b.vel.dot(n);
        let across = b.vel.dot(Z.cross(n));
        // Positive in the cut's direction is throw that thins the cut.
        -across.atan2(along).to_degrees()
    }

    /// TP A.14, Equations 15–17: throw from the friction model or from the
    /// sliding stopping, whichever is smaller, as the proof writes them (it
    /// assumes an elastic collision, so e = 1 here).
    fn proof_throw(phi: f64, v: f64, wx: f64, wz: f64) -> f64 {
        let p = Params::default();
        let vt = v * phi.sin() - R * wz;
        let vrel = (vt * vt + (R * wx * phi.cos()).powi(2)).sqrt();
        if vrel == 0.0 {
            return 0.0;
        }
        let vobt = (p.mu_ball(vrel) * v * phi.cos() * vt / vrel).min(vt / 7.0);
        vobt.atan2(v * phi.cos()).to_degrees()
    }

    #[test]
    fn cut_induced_throw_matches_proof() {
        for (v, deg) in [(0.447, 15.0), (1.341, 30.0), (1.341, 60.0), (3.129, 45.0)] {
            let phi = f64::to_radians(deg);
            // Stun: no spin at impact.
            let got = throw_degrees(phi, v, V3::default(), 1.0);
            let want = proof_throw(phi, v, 0.0, 0.0);
            assert!(
                close(got, want, 1e-6),
                "stun {v} m/s {deg}°: {got} vs {want}"
            );
            // Natural roll: the rolling spin adds sliding across the contact.
            let got = throw_degrees(phi, v, v3(0.0, v / R, 0.0), 1.0);
            let want = proof_throw(phi, v, v / R, 0.0);
            assert!(
                close(got, want, 1e-6),
                "roll {v} m/s {deg}°: {got} vs {want}"
            );
        }
        // The proof's bottom line: slower shots throw more.
        let phi = 30f64.to_radians();
        assert!(
            throw_degrees(phi, 0.447, V3::default(), 1.0)
                > throw_degrees(phi, 3.129, V3::default(), 1.0)
        );
    }

    /// TP A.14: "gearing" outside english — sidespin that cancels the sliding
    /// at the contact — leaves no throw.
    #[test]
    fn gearing_english_does_not_throw() {
        let (phi, v) = (30f64.to_radians(), 1.341);
        let wz = v * phi.sin() / R;
        let got = throw_degrees(phi, v, v3(0.0, 0.0, wz), 0.94);
        assert!(got.abs() < 1e-9, "{got}");
        assert!(proof_throw(phi, v, 0.0, wz).abs() < 1e-12);
    }

    /// TP A.27: the object ball picks up spin opposite to the cue ball's
    /// english.
    #[test]
    fn spin_transfers_opposite() {
        let mut a = Ball::at(V3::default());
        let mut b = Ball::at(v3(2.0 * R, 0.0, 0.0));
        a.vel = v3(1.0, 0.0, 0.0);
        a.spin = v3(0.0, 0.0, 30.0);
        ball_ball(&Params::default(), &mut a, &mut b);
        assert!(b.spin.z < 0.0 && b.spin.z.abs() < 30.0, "{:?}", b.spin);
    }

    /// TP 7.3's worked numbers: 5 ft/s into a cushion with e 0.7.
    #[test]
    fn cushion_spin_matches_proof() {
        let ft = 0.3048;
        let v = 5.0 * ft;
        let p = Params::default();
        // Rolling in: 3.333 rad/s on a 1.125 in radius, scaled to ours,
        // turning into roll away from the cushion. The spin out comes back
        // in the proof's sign: positive is rolling away.
        let case = |spin: f64| {
            let mut b = Ball::at(V3::default());
            b.vel = v3(v, 0.0, 0.0);
            b.spin = v3(0.0, spin, 0.0);
            cushion(&p, &mut b, v3(1.0, 0.0, 0.0));
            assert!(close(b.vel.x, -0.7 * v, 1e-12));
            -b.spin.y
        };
        let k = 5.0 * 1.7 * v / (2.0 * R * R);
        let (mu, a) = (0.17 * R, 0.08 * R);
        let roll = v / R;
        assert!(close(case(roll), k * (mu + a) - roll, 1e-9));
        assert!(close(case(1.5 * roll), k * (mu + a) - 1.5 * roll, 1e-9));
        assert!(close(case(0.0), k * a, 1e-9));
        assert!(close(case(-0.5 * roll), k * (-mu + a) + 0.5 * roll, 1e-9));
        // And in the proof's units, rolling in at 5 ft/s leaves 3.333 rad/s
        // for a 2.25 in ball (rad/s scale as 1/R at a fixed speed).
        let proof_r = 1.125 * 0.0254;
        assert!(close(case(roll) * R / proof_r, 3.333, 1e-3));
    }

    /// TP 6.3: with no spin the rebound angle opens because e < 1.
    #[test]
    fn bank_rebound_angle_opens() {
        let mut b = Ball::at(V3::default());
        b.vel = v3(1.0, 1.0, 0.0);
        let p = Params {
            mu_cushion: 0.0,
            ..Params::default()
        };
        cushion(&p, &mut b, v3(1.0, 0.0, 0.0));
        let out = b.vel.y.atan2(-b.vel.x).to_degrees();
        assert!(
            close(out, (1.0f64 / 0.7).atan().to_degrees(), 1e-9),
            "{out}"
        );
    }

    /// TP 3.5 and 3.6's pockets: each facing at its wall angle to the centre
    /// line, closing in, and ending on the hole.
    #[test]
    fn pocket_geometry() {
        let t = Table::new(Params::default());
        assert_eq!(t.pockets.len(), 6);
        assert_eq!(t.cushions.len(), 18);
        for c in t
            .cushions
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 3 != 1)
            .map(|(_, c)| c)
        {
            let (jaw, end) = if (c.a - V3::default()).len() > (c.b - V3::default()).len() {
                (c.b, c.a)
            } else {
                (c.a, c.b)
            };
            let k = t
                .pockets
                .iter()
                .min_by(|a, b| (a.centre - end).len().total_cmp(&(b.centre - end).len()))
                .unwrap();
            assert!(
                close((end - k.centre).len(), k.radius, 1e-9),
                "facing ends on the hole"
            );
            let wall = (end - jaw).norm().dot(k.out).acos().to_degrees();
            let corner = k.out.x != 0.0 && k.out.y != 0.0;
            let want = if corner { 7.0 } else { 14.0 };
            assert!(close(wall, want, 1e-6), "wall {wall}°");
            // Closing in: the far end is nearer the centre line.
            let off = |p: V3| ((p - k.centre) - k.out * (p - k.centre).dot(k.out)).len();
            assert!(off(end) < off(jaw));
        }
    }

    /// TP 3.5: a slow ball can go into a side pocket at up to 68.3° from
    /// straight in, and not past it.
    #[test]
    fn side_pocket_entry_angle_limit() {
        let t0 = Table::new(Params::default());
        let k = t0.pockets[5];
        let mouth = v3(0.0, t0.width / 2.0, 0.0);
        let goes_in = |deg: f64| {
            // Lines at this angle across the mouth, a millimetre apart.
            let dir = k.out.rotate(deg.to_radians());
            (-60..=60).any(|mm| {
                let mut t = Table::new(Params::default());
                let through = mouth + v3(mm as f64 * 0.001, 0.0, 0.0);
                let start = through - dir * 0.3;
                if start.y > t.width / 2.0 - R {
                    return false;
                }
                t.balls = vec![Ball::at(start)];
                t.balls[0].vel = dir * 0.5;
                t.balls[0].spin = v3(0.0, 0.0, 1.0).cross(dir) * (0.5 / R);
                run(&mut t, 3.0);
                !t.balls[0].on_table
            })
        };
        for deg in [0.0, 30.0, 50.0, 67.0] {
            assert!(goes_in(deg), "{deg}° should go in");
        }
        for deg in [70.0, 75.0] {
            assert!(!goes_in(deg), "{deg}° should not go in");
        }
    }

    #[test]
    fn straight_shot_into_corner_drops() {
        let hl = 1.27;
        let hw = 0.635;
        let start = v3(hl - 0.5, hw - 0.5, 0.0);
        let mut t = table(&[start]);
        let aim = (v3(hl, hw, 0.0) - start).norm();
        t.shoot(
            0,
            &Stroke {
                aim,
                speed: 1.5,
                side: 0.0,
                height: 0.0,
            },
        );
        run(&mut t, 3.0);
        assert!(t.events.contains(&Event::Pocket(0, 3)), "{:?}", t.events);
    }

    /// TP 3.1 and B.8 in play: after a full hit a stun cue ball stops dead,
    /// one struck with follow runs on after the object ball, and one struck
    /// low comes back.
    #[test]
    fn stun_follow_and_draw() {
        let after = |height: f64| {
            let mut t = table(&[v3(-0.3, 0.0, 0.0), v3(0.0, 0.0, 0.0)]);
            // An open bed, so the object ball does not come back off a cushion.
            t.cushions.clear();
            t.pockets.clear();
            t.shoot(
                0,
                &Stroke {
                    aim: v3(1.0, 0.0, 0.0),
                    speed: 4.0,
                    side: 0.0,
                    height,
                },
            );
            run(&mut t, 0.6);
            // Long gone: off the bed, so it need not be waited for.
            t.balls[1].on_table = false;
            run(&mut t, 30.0);
            assert!(!t.moving());
            t.balls[0].pos.x + 2.0 * R
        };
        // Struck a tenth of a radius low, what draw is left at the object
        // ball (the cloth turns spin toward roll at 5 μ g / 2R, TP 4.1) and
        // the impact's own friction leave the cue ball a few centimetres to
        // go: next to stun. Centre ball still carries a little roll.
        let stun = after(-0.1);
        assert!(stun.abs() < 0.05, "stun moved {stun}");
        let centre = after(0.0);
        assert!(centre > 0.0 && centre < 0.3, "centre ball went {centre}");
        let follow = after(0.4);
        assert!(follow > 0.3, "follow went {follow}");
        let draw = after(-0.3);
        assert!(draw < -0.3, "draw went {draw}");
    }

    #[test]
    fn rack_break_keeps_balls_on_the_bed_and_apart() {
        let mut balls = vec![v3(-0.635, 0.0, 0.0)];
        for row in 0..5 {
            for k in 0..=row {
                let x = 0.635 + row as f64 * 2.0 * R * 0.866;
                let y = (k as f64 - row as f64 / 2.0) * 2.0 * R;
                balls.push(v3(x, y, 0.0));
            }
        }
        let mut t = table(&balls);
        t.shoot(
            0,
            &Stroke {
                aim: v3(1.0, 0.0, 0.0),
                speed: 7.0,
                side: 0.0,
                height: 0.0,
            },
        );
        run(&mut t, 20.0);
        assert!(!t.moving(), "still moving after 20 s");
        let on: Vec<_> = t.balls.iter().filter(|b| b.on_table).collect();
        for b in &on {
            assert!(
                b.pos.x.abs() < 1.27 + R && b.pos.y.abs() < 0.635 + R,
                "{:?}",
                b.pos
            );
        }
        for (i, a) in on.iter().enumerate() {
            for b in &on[i + 1..] {
                assert!((a.pos - b.pos).len() > 2.0 * R * 0.99);
            }
        }
        // The rack spread: the balls cover far more than the rack did.
        let spread = on.iter().map(|b| b.pos.x).fold(f64::MAX, f64::min);
        assert!(spread < 0.5, "{spread}");
    }
}
