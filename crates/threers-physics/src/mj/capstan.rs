//! Belt friction at a tendon's bends (`mj_capstanSolveBlock` and the rest
//! of MuJoCo's capstan block solver): the tension may change across a bend
//! by at most the Euler-Eytelwein ratio `e^β`, so the bends of one tendon
//! are one coupled block of constraint rows, solved exactly by an active-set
//! walk along the chain of segments.

/// `mjMAXCAPBEND`.
pub const MAX: usize = 8;
const N1: usize = MAX + 1;
/// `mjCAPBETAMAX`.
const BETA_MAX: f64 = 36.0;
const MINVAL: f64 = 1e-15;
type B = [f64; MAX];
type S = [f64; N1];

/// What a bend is at: strictly inside its bounds, at `e^β`, at `e^−β`, or
/// without an angle.
const FREE: u8 = 0;
const UP: u8 = 1;
const LO: u8 = 2;
const EQ: u8 = 3;

fn max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// One block's bends: `e^β − 1`, `e^−β − 1`, `e^−β` (`capstanRatios`).
struct Ratios {
    up: B,
    dn: B,
    em: B,
}

impl Ratios {
    fn new(m: usize, beta: &B) -> Self {
        let (mut up, mut dn, mut em) = ([0.0; MAX], [0.0; MAX], [0.0; MAX]);
        for k in 0..m {
            up[k] = if beta[k] > 0.0 { beta[k].exp_m1() } else { 0.0 };
            dn[k] = if beta[k] > 0.0 {
                (-beta[k]).exp_m1()
            } else {
                0.0
            };
            em[k] = 1.0 / (1.0 + up[k]);
        }
        Self { up, dn, em }
    }

    /// A linked bend's ratio less one (`capstanGain`).
    fn gain(&self, sig: &[u8; MAX], k: usize) -> f64 {
        match sig[k] {
            UP => self.up[k],
            LO => self.dn[k],
            _ => 0.0,
        }
    }
}

fn linked(m: usize, sig: &[u8; MAX]) -> bool {
    sig[..m].iter().any(|s| *s == UP || *s == LO)
}

/// Each segment's tension relative to the largest of the cluster its
/// linked bends join it to (`capstanBasis`).
fn basis(m: usize, sig: &[u8; MAX], r: &Ratios) -> S {
    let mut u = [1.0; N1];
    if !linked(m, sig) {
        return u;
    }
    let mut g0 = 0;
    for k in 0..=m {
        if k == m || sig[k] == FREE {
            let mut top = 0.0;
            for g in g0..=k {
                top = max(top, u[g]);
            }
            if top != 1.0 {
                let inv = 1.0 / top;
                for x in &mut u[g0..=k] {
                    *x *= inv;
                }
            }
            g0 = k + 1;
            continue;
        }
        u[k + 1] = match sig[k] {
            UP => u[k] * (1.0 + r.up[k]),
            LO => u[k] * r.em[k],
            _ => u[k],
        };
        if u[k + 1] > 1e30 {
            for x in &mut u[g0..=k + 1] {
                *x *= 1e-30;
            }
        }
    }
    u
}

/// The sweeps' affine maps across free bends.
#[derive(Default)]
struct Sweep {
    phi: B,
    psi: B,
    rho: B,
}

/// A block's face problem: which bends are linked, and its data.
struct Face<'a> {
    m: usize,
    sig: &'a [u8; MAX],
    r: &'a Ratios,
    w: &'a S,
    c: f64,
    rr: &'a B,
    x: &'a B,
}

/// The minimizer on a face: tensions, jumps, the multiplier of `w·T = c`,
/// the basis, and the weights rescaled in it when they are tiny.
#[derive(Clone)]
struct Solved {
    t: S,
    f: B,
    nu: f64,
    u: S,
    wu: S,
    scaled: bool,
}

impl Face<'_> {
    /// Towards the anchor cluster along an unweighted tail
    /// (`capstanSweepTailIn`).
    fn tail_in(
        &self,
        ks: impl Iterator<Item = usize>,
        left: bool,
        u: &S,
        s: &mut Sweep,
    ) -> (f64, f64) {
        let (rr, x) = (self.rr, self.x);
        let (mut a_, mut b_) = (0.0, 0.0);
        for k in ks {
            if self.sig[k] == FREE {
                let (a, b) = if left {
                    (u[k], u[k + 1])
                } else {
                    (u[k + 1], u[k])
                };
                let dd = rr[k] * a * a + a_;
                let inv = 1.0 / if dd > 0.0 { dd } else { MINVAL };
                let an = rr[k] * b * b * a_ * inv;
                let bn =
                    b * (if left {
                        rr[k] * a * b_ + x[k] * a_
                    } else {
                        rr[k] * a * b_ - x[k] * a_
                    }) * inv;
                s.phi[k] = rr[k] * a * b * inv;
                s.psi[k] = if left { b * a_ * inv } else { -b * a_ * inv };
                s.rho[k] = (if left {
                    x[k] * a - b_
                } else {
                    -(x[k] * a + b_)
                }) * inv;
                a_ = an;
                b_ = bn;
            } else {
                let d = self.r.gain(self.sig, k) * u[k];
                a_ += rr[k] * d * d;
                b_ += x[k] * d;
            }
        }
        (a_, b_)
    }

    /// And back out (`capstanSweepTailOut`); whether it stayed finite.
    fn tail_out(
        &self,
        ks: impl Iterator<Item = usize>,
        left: bool,
        mut tau: f64,
        u: &S,
        s: &Sweep,
        (t, f): (&mut S, &mut B),
    ) -> bool {
        for k in ks {
            let next = if left { k } else { k + 1 };
            if self.sig[k] == FREE {
                f[k] = if left {
                    s.psi[k] * tau - u[k] * s.rho[k]
                } else {
                    s.psi[k] * tau + u[k + 1] * s.rho[k]
                };
                let diff = u[k] == 1.0
                    && u[k + 1] == 1.0
                    && if left {
                        s.psi[k] <= 0.5
                    } else {
                        s.psi[k] >= -0.5
                    };
                tau = if diff {
                    if left {
                        tau - f[k]
                    } else {
                        tau + f[k]
                    }
                } else {
                    s.phi[k] * tau + s.rho[k]
                };
            } else {
                f[k] = self.r.gain(self.sig, k) * u[k] * tau;
            }
            t[next] = tau * u[next];
            if !f[k].is_finite() || !t[next].is_finite() {
                return false;
            }
        }
        true
    }

    /// When the first segment's weight is (nearly) nothing
    /// (`capstanFaceAnchored`): the weights rescaled, and the whole face
    /// solved from the one cluster that carries them all, if one does.
    /// `Some(solved)`, or `None` for the general sweep.
    fn anchored(&self, wmin: f64, out: &mut Solved, cs_out: &mut f64) -> Option<bool> {
        let (m, w, u) = (self.m, self.w, out.u);
        let wu = &mut out.wu;
        wu[0] = w[0] * u[0];
        let mut wumax = wu[0];
        let mut lo = if wu[0] > 0.0 { 0 } else { m + 1 };
        let mut hi = 0;
        for g in 1..=m {
            wu[g] = w[g] * u[g];
            if wu[g] > 0.0 {
                if g < lo {
                    lo = g;
                }
                hi = g;
                wumax = max(wumax, wu[g]);
            }
        }
        if wumax <= 0.0 {
            return Some(false);
        }
        let mut cs = self.c;
        if wumax < wmin {
            for x in &mut wu[..=m] {
                *x /= wumax;
            }
            cs = self.c / wumax;
            if !cs.is_finite() {
                return Some(false);
            }
            out.scaled = true;
        }
        *cs_out = cs;
        if lo == 0 || (lo..hi).any(|k| self.sig[k] == FREE) {
            return None;
        }
        let (mut g0, mut g1) = (lo, hi);
        while g0 > 0 && self.sig[g0 - 1] != FREE {
            g0 -= 1;
        }
        while g1 < m && self.sig[g1] != FREE {
            g1 += 1;
        }
        if g0 == 0 {
            return None;
        }
        let mut wsum = 0.0;
        for x in &wu[g0..=g1] {
            wsum += x;
        }
        let tauc = cs / wsum;
        if !tauc.is_finite() {
            return Some(false);
        }
        let mut s = Sweep::default();
        let (al, bl) = self.tail_in(0..g0, true, &u, &mut s);
        let (mut ac, mut bc) = (0.0, 0.0);
        for g in g0..=g1 {
            out.t[g] = tauc * u[g];
        }
        for k in g0..g1 {
            let d = self.r.gain(self.sig, k) * u[k];
            out.f[k] = d * tauc;
            if !out.f[k].is_finite() {
                return Some(false);
            }
            ac += self.rr[k] * d * d;
            bc += self.x[k] * d;
        }
        let (ar, br) = self.tail_in((g1..m).rev(), false, &u, &mut s);
        out.nu = ((al + ac + ar) * tauc + (bl + bc + br)) / wsum;
        if !out.nu.is_finite() {
            return Some(false);
        }
        let ok = self.tail_out((0..g0).rev(), true, tauc, &u, &s, (&mut out.t, &mut out.f))
            && self.tail_out(g1..m, false, tauc, &u, &s, (&mut out.t, &mut out.f));
        Some(ok)
    }

    fn wu(&self, s: &Solved, g: usize) -> f64 {
        if s.scaled {
            s.wu[g]
        } else {
            self.w[g] * s.u[g]
        }
    }

    /// `Σ w·u·∂τ/∂(1, τ₀, ν)` along the chain (`capstanFaceForward`):
    /// `(sa, samax, sb, se)`.
    fn forward(&self, s: &Solved, w: &Sweep, eps: &B) -> (f64, f64, f64, f64) {
        let u = &s.u;
        let (mut a, mut b, mut e) = (0.0, 1.0, 0.0);
        let (mut sa, mut samax, mut sb, mut se) = (0.0, 0.0, self.wu(s, 0), 0.0);
        for k in 0..self.m {
            if self.sig[k] == FREE {
                let diff = u[k] == 1.0 && u[k + 1] == 1.0 && w.psi[k].abs() <= 0.5;
                a = if diff {
                    a + (w.psi[k] * a + w.rho[k])
                } else {
                    w.phi[k] * a + w.rho[k]
                };
                b = if diff { b + w.psi[k] * b } else { w.phi[k] * b };
                e = if diff {
                    e + (w.psi[k] * e + eps[k])
                } else {
                    w.phi[k] * e + eps[k]
                };
            }
            let wuk = self.wu(s, k + 1);
            sa += wuk * a;
            samax += (wuk * a).abs();
            sb += wuk * b;
            se += wuk * e;
        }
        (sa, samax, sb, se)
    }

    /// `capstanFace`; `None` when it under- or overflows.
    fn solve(&self) -> (Solved, bool) {
        let (m, w, rr, x, sig) = (self.m, self.w, self.rr, self.x, self.sig);
        let mut s = Solved {
            t: [0.0; N1],
            f: [0.0; MAX],
            nu: 0.0,
            u: basis(m, sig, self.r),
            wu: [0.0; N1],
            scaled: false,
        };
        let mut cs = self.c;
        if w[0] * s.u[0] < 1e-12
            && let Some(ok) = self.anchored(1e-12, &mut s, &mut cs)
        {
            return (s, ok);
        }
        let u = s.u;
        let (mut sw, mut eps, mut inva) = (Sweep::default(), [0.0; MAX], [0.0; MAX]);
        let (mut a_, mut b_, mut e_) = (0.0, 0.0, -self.wu(&s, m));
        for k in (0..m).rev() {
            if sig[k] == FREE {
                let (a, b) = (u[k + 1], u[k]);
                let dd = rr[k] * a * a + a_;
                let inv = 1.0 / if dd > 0.0 { dd } else { MINVAL };
                let an = rr[k] * b * b * a_ * inv;
                let bn = b * (rr[k] * a * b_ - x[k] * a_) * inv;
                inva[k] = inv;
                sw.phi[k] = rr[k] * a * b * inv;
                sw.psi[k] = -b * a_ * inv;
                sw.rho[k] = -(x[k] * a + b_) * inv;
                eps[k] = -e_ * inv;
                e_ = rr[k] * a * b * e_ * inv;
                a_ = an;
                b_ = bn;
            } else {
                let d = self.r.gain(sig, k) * u[k];
                a_ += rr[k] * d * d;
                b_ += x[k] * d;
            }
            e_ -= self.wu(&s, k);
        }
        let (sa, samax, sb, se) = self.forward(&s, &sw, &eps);
        let det = a_ * se - e_ * sb;
        s.nu = 0.0;
        let Some((mut tau, nu)) = root(a_, b_, e_, sb, se, cs - sa, det) else {
            return (s, false);
        };
        s.nu = nu;
        // Once more about ν when sliding that large cancels.
        let mut dnu = nu;
        if se > 0.0 && nu != 0.0 && samax > 4.0 * (cs.abs() + (sb * tau).abs()) {
            let nu0 = nu;
            let shifted = |g: usize| {
                if s.scaled {
                    nu0 * s.wu[g]
                } else {
                    nu0 * w[g] * u[g]
                }
            };
            let mut two = Sweep {
                phi: sw.phi,
                psi: sw.psi,
                rho: [0.0; MAX],
            };
            let mut b2 = -shifted(m);
            let mut ok2 = b2.is_finite();
            for k in (0..m).rev() {
                if !ok2 {
                    break;
                }
                if sig[k] == FREE {
                    two.rho[k] = -(x[k] * u[k + 1] + b2) * inva[k];
                    b2 = sw.phi[k] * b2 + sw.psi[k] * x[k];
                    ok2 = two.rho[k].is_finite() && b2.is_finite();
                } else {
                    let d = self.r.gain(sig, k) * u[k];
                    b2 += x[k] * d;
                    ok2 = b2.is_finite();
                }
                b2 -= shifted(k);
            }
            if ok2 && b2.is_finite() {
                let (sa2, samax2, ..) = self.forward(&s, &two, &eps);
                if sa2.is_finite()
                    && samax2 < samax
                    && let Some((t2, dn2)) = root(a_, b2, e_, sb, se, cs - sa2, det)
                    && (nu0 + dn2).is_finite()
                {
                    tau = t2;
                    dnu = dn2;
                    s.nu = nu0 + dn2;
                    for k in 0..m {
                        if sig[k] == FREE {
                            sw.rho[k] = two.rho[k];
                        }
                    }
                }
            }
        }
        s.t[0] = tau * u[0];
        let mut ok = true;
        for k in 0..m {
            if sig[k] == FREE {
                s.f[k] = sw.psi[k] * tau + u[k + 1] * sw.rho[k] + u[k + 1] * (dnu * eps[k]);
                let diff = u[k] == 1.0 && u[k + 1] == 1.0 && sw.psi[k].abs() <= 0.5;
                tau = if diff {
                    tau + s.f[k]
                } else {
                    sw.phi[k] * tau + sw.rho[k] + dnu * eps[k]
                };
            } else {
                s.f[k] = self.r.gain(sig, k) * u[k] * tau;
            }
            s.t[k + 1] = tau * u[k + 1];
            if !s.f[k].is_finite() || !s.t[k + 1].is_finite() {
                ok = false;
            }
        }
        (s, ok)
    }

    /// The linked bends' signed multipliers, the size of their terms, and
    /// the scale of the side each was found from (`capstanMultipliers`).
    fn multipliers(&self, s: &Solved, tol_d: f64, base: f64) -> (B, B, B) {
        let (m, w, rr, x, sig) = (self.m, self.w, self.rr, self.x, self.sig);
        let (u, nu) = (&s.u, s.nu);
        let (mut mu, mut mag, mut sc) = ([0.0; MAX], [0.0; MAX], [0.0; MAX]);
        sc[..m].copy_from_slice(&u[1..=m]);
        if !linked(m, sig) {
            return (mu, mag, sc);
        }
        let free_scale = f64::EPSILON / tol_d;
        let (mut y, mut ya) = ([0.0; MAX], [0.0; MAX]);
        for k in 0..m {
            let rf = rr[k] * s.f[k];
            let mut rfa = rf.abs();
            if sig[k] == FREE {
                rfa = max(
                    rfa,
                    (free_scale * rr[k]) * max(s.t[k].abs(), s.t[k + 1].abs()),
                );
            }
            y[k] = rf + x[k];
            ya[k] = rfa + x[k].abs();
        }
        let nw = |nu: f64, g: usize| {
            if s.scaled {
                nu * s.wu[g]
            } else {
                nu * w[g] * u[g]
            }
        };
        // From the tensions after the bend.
        let mut q = nw(nu, m);
        let mut qa = q.abs();
        let mut sb = u[m];
        for k in (0..m).rev() {
            if sig[k] != FREE {
                let d = self.r.gain(sig, k) * u[k];
                mu[k] = q - u[k + 1] * y[k];
                mag[k] = qa + u[k + 1] * ya[k];
                sc[k] = sb;
                q = q - d * y[k] + nw(nu, k);
                qa = qa + (u[k] + u[k + 1]) * ya[k] + nw(nu.abs(), k);
                sb = max(sb, u[k]);
            } else {
                let uk = u[k];
                let side = |y: f64, nu: f64| {
                    if s.scaled {
                        (if uk > 0.0 { uk * y } else { 0.0 }) + nu * s.wu[k]
                    } else if uk > 0.0 {
                        uk * (y + nu * w[k])
                    } else {
                        0.0
                    }
                };
                q = side(y[k], nu);
                qa = side(ya[k], nu.abs());
                sb = uk;
            }
        }
        // From the tensions before it.
        let (mut p, mut pa, mut sf, mut yp, mut ypa) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for k in 0..m {
            if sig[k] != FREE {
                let uk = u[k];
                if uk > 0.0 {
                    if s.scaled {
                        p += uk * (yp - y[k]) - nu * s.wu[k];
                        pa += uk * (ypa + ya[k]) + nu.abs() * s.wu[k];
                    } else {
                        p += uk * (yp - y[k] - nu * w[k]);
                        pa += uk * (ypa + ya[k] + nu.abs() * w[k]);
                    }
                } else if s.scaled {
                    p -= nu * s.wu[k];
                    pa += nu.abs() * s.wu[k];
                }
                sf = max(sf, uk);
                if sf > 0.0 && (sc[k] == 0.0 || pa + base * sf < mag[k] + base * sc[k]) {
                    mu[k] = p;
                    mag[k] = pa;
                    sc[k] = sf;
                }
            } else {
                (p, pa, sf) = (0.0, 0.0, 0.0);
            }
            yp = y[k];
            ypa = ya[k];
        }
        (mu, mag, sc)
    }
}

/// The 2×2 root system of a face (`capstanFaceRoot`): `(τ, ν)`.
fn root(a: f64, b: f64, e: f64, sb: f64, se: f64, r2: f64, det: f64) -> Option<(f64, f64)> {
    let (mut tau, mut nu) = (0.0, 0.0);
    if se == 0.0 {
        tau = r2 / sb;
        nu = (-b - a * tau) / e;
    } else {
        let mut scale = !(det > 0.0 && det.is_finite());
        if !scale {
            tau = (-b * se - e * r2) / det;
            nu = (a * r2 + sb * b) / det;
            scale = !tau.is_finite() || !nu.is_finite();
        }
        if scale {
            let (s0, s1) = (max(a, -e), max(sb, se));
            let (a0, e0, b0) = (a / s0, e / s0, -b / s0);
            let (b1, e1, r1) = (sb / s1, se / s1, r2 / s1);
            let dets = a0 * e1 - e0 * b1;
            tau = (b0 * e1 - e0 * r1) / dets;
            nu = (a0 * r1 - b1 * b0) / dets;
        }
    }
    (tau.is_finite() && nu.is_finite()).then_some((tau, nu))
}

/// The active set in two bits a bend (`capstanPackSig`).
fn pack(m: usize, sig: &[u8; MAX]) -> i32 {
    (0..m).fold(0, |p, k| p | (i32::from(sig[k] & 3) << (2 * k)))
}

/// Where the projection ended: the active set, jumps, tensions, what it
/// costs, and the face's free bends if it settled.
struct Projected {
    sig: [u8; MAX],
    f: B,
    t: S,
    cost: f64,
    rank: Option<usize>,
}

/// The exact projection onto the ratio bounds under diagonal `R`
/// (`capstanProjectChain`).
fn project_chain(
    m: usize,
    w: &S,
    beta: &B,
    c: f64,
    rr: &B,
    x: &B,
    strict_primal: bool,
) -> Projected {
    let (tol_p, tol_d) = (1e-12, 1e-11);
    let r = Ratios::new(m, beta);
    let mut p = Projected {
        sig: [FREE; MAX],
        f: [0.0; MAX],
        t: [0.0; N1],
        cost: 0.0,
        rank: None,
    };
    p.t[..=m].fill(c);
    let mut xmax = 0.0;
    for k in 0..m {
        p.sig[k] = if beta[k] > 0.0 { FREE } else { EQ };
        xmax = max(xmax, x[k].abs());
    }
    let (mut done, mut last_vsig, mut dbl_vsig) = (false, -1, -1);
    let em = &r.em;
    for _ in 0..8 * m + 20 {
        let sig = p.sig;
        let face = Face {
            m,
            sig: &sig,
            r: &r,
            w,
            c,
            rr,
            x,
        };
        let (s, ok) = face.solve();
        if !ok {
            return p;
        }
        let (tt, ft) = (&s.t, &s.f);
        // The first bound the step to the face's minimizer crosses.
        let (mut scale, mut tmin) = (c, tt[0]);
        for g in 0..=m {
            scale = max(scale, max(p.t[g].abs(), tt[g].abs()));
            tmin = min(tmin, tt[g]);
        }
        let strict = strict_primal || tmin < -tol_p * scale;
        let mut amin = 1.0;
        let mut hit: Option<(usize, u8)> = None;
        for k in (0..m).filter(|&k| sig[k] == FREE) {
            let half = em[k] <= 0.5;
            let hp = |t: &S, f: &B| {
                if half {
                    t[k] - em[k] * t[k + 1]
                } else {
                    -r.dn[k] * t[k] - em[k] * f[k]
                }
            };
            let hm = |t: &S, f: &B| {
                if half {
                    t[k + 1] - em[k] * t[k]
                } else {
                    f[k] - r.dn[k] * t[k]
                }
            };
            let (hp_t, hm_t) = (hp(tt, ft), hm(tt, ft));
            let sp = if half {
                tt[k].abs() + em[k] * tt[k + 1].abs()
            } else {
                (-r.dn[k]) * tt[k].abs() + em[k] * ft[k].abs()
            };
            let sm = if half {
                tt[k + 1].abs() + em[k] * tt[k].abs()
            } else {
                ft[k].abs() + (-r.dn[k]) * tt[k].abs()
            };
            let mut cross = |h_t: f64, h_c: f64, thr: f64, code: u8| {
                if h_t < thr {
                    let h_c = max(0.0, h_c);
                    let a = h_c / (h_c - h_t);
                    if a < amin || hit.is_none() {
                        amin = a;
                        hit = Some((k, code));
                    }
                }
            };
            let thr = |s: f64| if strict { 0.0 } else { -tol_p * s };
            cross(hp_t, hp(&p.t, &p.f), thr(sp), UP);
            cross(hm_t, hm(&p.t, &p.f), thr(sm), LO);
        }
        if let Some((k, code)) = hit {
            for k in 0..m {
                p.f[k] = (1.0 - amin) * p.f[k] + amin * ft[k];
            }
            for g in 0..=m {
                p.t[g] = (1.0 - amin) * p.t[g] + amin * tt[g];
            }
            p.sig[k] = code;
            continue;
        }
        // Stationary on the face: let go of the most negative multiplier.
        p.f = s.f;
        p.t = s.t;
        let nu = s.nu;
        let mut rfmax = 0.0;
        for k in 0..m {
            rfmax = max(rfmax, (rr[k] * p.f[k]).abs());
        }
        let base = xmax + rfmax + MINVAL;
        let (mu, mag, ms) = face.multipliers(&s, tol_d, base);
        let (mut lmin, mut jm) = (0.0, None);
        for k in 0..m {
            if sig[k] == UP || sig[k] == LO {
                let bterm = if ms[k] > 0.0 { base * ms[k] } else { 0.0 };
                let lam = (if sig[k] == UP { mu[k] } else { -mu[k] }) + tol_d * (mag[k] + bterm);
                if lam < lmin {
                    lmin = lam;
                    jm = Some(k);
                }
            }
        }
        if let Some(j) = jm {
            p.sig[j] = FREE;
            continue;
        }
        // A valley, down then up, can pass the single-bend test by
        // cancellation.
        let mut pair = None;
        let (mut in_lo, mut klo) = (false, 0);
        let (mut vmin, mut ylo, mut yalo, mut umid, mut wacc, mut wuacc) =
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for k in 0..m {
            let rf = rr[k] * p.f[k];
            if in_lo && sig[k] == UP {
                let (y, ya) = (rf + x[k], rf.abs() + x[k].abs());
                let v = if !s.scaled {
                    ylo - y - nu * wacc + tol_d * (yalo + ya + nu.abs() * wacc + base)
                } else if wacc == 0.0 {
                    ylo - y + tol_d * (yalo + ya + base)
                } else {
                    umid * (ylo - y) - nu * wuacc
                        + tol_d * (umid * (yalo + ya + base) + nu.abs() * wuacc)
                };
                if v < vmin {
                    vmin = v;
                    pair = Some((klo, k));
                }
            }
            if sig[k] == LO {
                in_lo = true;
                klo = k;
                ylo = rf + x[k];
                yalo = rf.abs() + x[k].abs();
                umid = s.u[k + 1];
                wacc = w[k + 1];
                wuacc = if s.scaled { s.wu[k + 1] } else { 0.0 };
            } else if in_lo && sig[k] == EQ {
                wacc += w[k + 1];
                wuacc += if s.scaled { s.wu[k + 1] } else { 0.0 };
            } else {
                in_lo = false;
            }
        }
        let Some((jlo, jup)) = pair else {
            done = true;
            break;
        };
        let vsig = pack(m, &sig);
        let (dlo, dup) = (-mu[jlo] < 0.0, mu[jup] < 0.0);
        if dlo != dup && vsig != last_vsig {
            last_vsig = vsig;
            p.sig[if dlo { jlo } else { jup }] = FREE;
        } else if vsig != dbl_vsig {
            dbl_vsig = vsig;
            p.sig[jlo] = FREE;
            p.sig[jup] = FREE;
        } else {
            break;
        }
    }
    let mut s = 0.0;
    for k in 0..m {
        s -= x[k] * p.f[k] + rr[k] * p.f[k] * p.f[k] / 2.0;
    }
    p.cost = s;
    if done && s.is_finite() {
        p.rank = Some(p.sig[..m].iter().filter(|s| **s == FREE).count());
    }
    p
}

/// The face's Hessian `−∂f/∂x` as `FᵀF`, by pivoted Cholesky, up to
/// `rank` rows of `m` (`capstanFaceFactor`).
fn face_factor(
    m: usize,
    sig: &[u8; MAX],
    w: &S,
    beta: &B,
    rr: &B,
    rank: usize,
) -> ([f64; MAX * MAX], usize) {
    let r = Ratios::new(m, beta);
    let mut out = [0.0; MAX * MAX];
    let mut h = [0.0; MAX * MAX];
    for j in 0..m {
        let mut e = [0.0; MAX];
        e[j] = 1.0;
        let (s, ok) = Face {
            m,
            sig,
            r: &r,
            w,
            c: 0.0,
            rr,
            x: &e,
        }
        .solve();
        if !ok {
            return (out, 0);
        }
        for k in 0..m {
            h[k * m + j] = -s.f[k];
        }
    }
    for i in 0..m {
        for j in 0..i {
            let v = h[i * m + j] / 2.0 + h[j * m + i] / 2.0;
            h[i * m + j] = v;
            h[j * m + i] = v;
        }
    }
    let mut used = [false; MAX];
    for u in 0..rank {
        let mut p = None;
        for k in 0..m {
            if !used[k] && p.is_none_or(|p: usize| h[k * m + k] > h[p * m + p]) {
                p = Some(k);
            }
        }
        let Some(p) = p.filter(|&p| h[p * m + p] > MINVAL && h[p * m + p].is_finite()) else {
            return (out, u);
        };
        used[p] = true;
        let inv = 1.0 / h[p * m + p].sqrt();
        for k in 0..m {
            out[u * m + k] = h[p * m + k] * inv;
        }
        for i in 0..m {
            for j in 0..m {
                h[i * m + j] -= out[u * m + i] * out[u * m + j];
            }
        }
    }
    (out, rank)
}

/// The bends of one tendon's block: exponents, tail weights, and the
/// reference tension.
#[derive(Debug, Clone, Copy)]
pub struct Block {
    pub m: usize,
    pub beta: B,
    pub weight: B,
    pub tref: f64,
}

/// The consecutive capstan rows of row `i`'s tendon, and what bends them
/// (`mj_capstanBlockLen`, `mj_capstanGather`).
pub fn block(d: &super::Data, i: usize) -> Block {
    let end = d.ne + d.nf;
    let t = d.cap_tendonid[d.efc_id[i]];
    let mut b = Block {
        m: 0,
        beta: [0.0; MAX],
        weight: [0.0; MAX],
        tref: d.ten_tref[t],
    };
    while i + b.m < end
        && d.efc_type[i + b.m] == super::constraint::EfcType::FrictionCapstan
        && d.cap_tendonid[d.efc_id[i + b.m]] == t
    {
        let c = d.efc_id[i + b.m];
        b.beta[b.m] = d.cap_beta[c];
        b.weight[b.m] = d.cap_weight[c];
        b.m += 1;
    }
    b
}

fn load(v: &[f64], m: usize) -> B {
    let mut out = [0.0; MAX];
    out[..m].copy_from_slice(&v[..m]);
    out
}

impl Block {
    /// Clamped exponents, and the weight of each segment's tension in the
    /// reference (the start of `capstanSolveBlock`).
    fn groups(&self) -> (B, S) {
        let m = self.m;
        let (mut beta, mut w) = ([0.0; MAX], [0.0; N1]);
        for k in 0..m {
            beta[k] = if self.beta[k] > 0.0 {
                min(self.beta[k], BETA_MAX)
            } else {
                0.0
            };
        }
        w[0] = max(0.0, 1.0 - self.weight[0]);
        for g in 1..m {
            w[g] = max(0.0, self.weight[g - 1] - self.weight[g]);
        }
        w[m] = max(0.0, self.weight[m - 1]);
        let mut sum = 0.0;
        for x in &w[..=m] {
            sum += x;
        }
        for x in &mut w[..=m] {
            *x = if sum > MINVAL {
                *x / sum
            } else {
                1.0 / (m + 1) as f64
            };
        }
        (beta, w)
    }

    fn solve(&self, x: &[f64], r: &[f64], strict: bool) -> (Projected, B, S, B) {
        let m = self.m;
        let (beta, w) = self.groups();
        let (x, r) = (load(x, m), load(r, m));
        let mut p = project_chain(m, &w, &beta, self.tref, &r, &x, strict);
        if p.rank.is_none() {
            // The last finite iterate that does not gain, or nothing.
            let mut s = 0.0;
            for k in 0..m {
                s -= x[k] * p.f[k] + r[k] * p.f[k] * p.f[k] / 2.0;
            }
            let ok = p.f[..m].iter().chain(&p.t[..=m]).all(|v| v.is_finite());
            if !ok || !s.is_finite() || s < 0.0 {
                p.f = [0.0; MAX];
                p.t = [self.tref; N1];
                s = 0.0;
            }
            p.cost = s;
        }
        p.cost = max(0.0, p.cost);
        (p, beta, w, r)
    }

    /// Whether the tendon pulls at all.
    pub fn taut(&self) -> bool {
        self.tref > 0.0
    }

    /// The bends' forces and their cost (`mj_capstanSolveBlock`).
    pub fn force(&self, x: &[f64], r: &[f64]) -> (B, f64) {
        if !(self.tref > 0.0 && self.tref.is_finite()) {
            return ([0.0; MAX], 0.0);
        }
        let (p, ..) = self.solve(x, r, false);
        (p.f, p.cost)
    }

    /// The block's Hessian's factor and its rows.
    pub fn factor(&self, x: &[f64], r: &[f64]) -> ([f64; MAX * MAX], usize) {
        if !(self.tref > 0.0 && self.tref.is_finite()) {
            return ([0.0; MAX * MAX], 0);
        }
        let (p, beta, w, r) = self.solve(x, r, false);
        match p.rank {
            Some(rank) if rank > 0 => face_factor(self.m, &p.sig, &w, &beta, &r, rank),
            _ => ([0.0; MAX * MAX], 0),
        }
    }

    /// The forces, the Hessian times `dir`, and the active set, −1 when it
    /// did not settle (`mj_capstanSolveBlockDir`).
    pub fn force_dir(&self, x: &[f64], r: &[f64], dir: &[f64]) -> (B, B, i32) {
        let mut hdir = [0.0; MAX];
        if !(self.tref > 0.0 && self.tref.is_finite()) {
            return ([0.0; MAX], hdir, -1);
        }
        let m = self.m;
        let (p, beta, w, r) = self.solve(x, r, false);
        let mut ok = true;
        if p.rank.is_some_and(|r| r > 0) {
            let ratios = Ratios::new(m, &beta);
            let e = load(dir, m);
            let (s, good) = Face {
                m,
                sig: &p.sig,
                r: &ratios,
                w: &w,
                c: 0.0,
                rr: &r,
                x: &e,
            }
            .solve();
            ok = good;
            if ok {
                for k in 0..m {
                    hdir[k] = -s.f[k];
                }
            }
        }
        let sig = if p.rank.is_some() && ok {
            pack(m, &p.sig)
        } else {
            -1
        };
        (p.f, hdir, sig)
    }

    /// For the dual solvers, bounds held strictly
    /// (`mj_capstanProjectStrict`): forces and tensions, if it settled.
    pub fn project_strict(&self, x: &[f64], r: &[f64]) -> Option<(B, S)> {
        if !(self.tref > 0.0 && self.tref.is_finite()) {
            return self.tref.is_finite().then_some(([0.0; MAX], [0.0; N1]));
        }
        let (p, ..) = self.solve(x, r, true);
        p.rank.map(|_| (p.f, p.t))
    }
}
