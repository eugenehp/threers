//! Liquid splashes as meshes: a crown thrown up where something drops into
//! liquid, its rim breaking into jets that each end in a drop, with spray
//! flying off — the moment an ad freezes.
//!
//! A splash is liquid held in shape by surface tension, so it has no edges:
//! every part flows into the next. That is built here the way it looks — as a
//! smooth union of simple pieces (tapered capsules for the sheet and the
//! jets, spheres and a torus for the rim and the drops) in a signed-distance
//! field, filleted where they meet, then meshed by surface nets
//! ([`crate::sdf::Sdf3::to_surface_nets`]). The shapes follow what
//! high-speed photographs of a crown splash show (Worthington's): a thin
//! sheet flaring out as it rises, a thicker rim, regularly spaced cusps on
//! the rim drawn into jets, a drop pinching off each jet's tip, and finer
//! spray beyond. It is procedural, not a fluid simulation: it looks like the
//! frozen frame, it does not compute one.
//!
//! Render it with a refracting liquid —
//! `water_material`, or a tinted
//! [`PhysicalMaterial`](crate::materials::PhysicalMaterial) with attenuation
//! for a drink.

use crate::core::BufferGeometry;
use crate::math::Vector3;
use crate::sdf::{smooth_union, Sdf3};

/// The shape of a [`crown_splash`]. Lengths in world units; the defaults are
/// a drop into a glass, in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct CrownSplash {
    /// The crown's radius where it leaves the liquid.
    pub radius: f32,
    /// How high the sheet rises to the rim.
    pub height: f32,
    /// The rim's radius over the base's: above 1 the sheet flares out.
    pub flare: f32,
    /// The sheet's thickness where it leaves the liquid; it thins towards
    /// the rim as it stretches.
    pub thickness: f32,
    /// The radius of the rim — the rolled-up bead of liquid round the top
    /// of the sheet, thicker than it.
    pub rim: f32,
    /// How corrugated the rim is, 0..1: the Rayleigh–Plateau swelling at the
    /// crests the jets grow from, and the thinning between.
    pub corrugation: f32,
    /// Jets round the rim.
    pub jets: u32,
    /// How far a jet reaches beyond the rim.
    pub jet_length: f32,
    /// The most drops a jet has broken into at its tip.
    pub chain: u32,
    /// Spray drops flying beyond the crown.
    pub spray: u32,
    /// The radius of a pool of liquid the crown rises from, 0 for none — a
    /// disturbed surface round the splash.
    pub pool: f32,
    /// The mesh's resolution: a cell of the field, in world units. A third of
    /// `thickness` keeps the sheet whole.
    pub cell: f32,
    pub seed: u64,
}

impl Default for CrownSplash {
    fn default() -> Self {
        Self {
            radius: 0.035,
            height: 0.03,
            flare: 1.35,
            thickness: 0.0025,
            rim: 0.0022,
            corrugation: 0.3,
            jets: 22,
            jet_length: 0.018,
            chain: 3,
            spray: 40,
            pool: 0.0,
            cell: 0.0008,
            seed: 1,
        }
    }
}

/// A drop striking a thin layer of liquid: what [`CrownSplash::from_impact`]
/// works the crown out from. SI units; the defaults are water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    /// The drop's diameter, m.
    pub diameter: f32,
    /// Its speed at impact, m/s.
    pub speed: f32,
    /// The moment frozen, s after impact.
    pub time: f32,
    /// kg/m³, N/m, Pa·s.
    pub density: f32,
    pub surface_tension: f32,
    pub viscosity: f32,
}

impl Default for Impact {
    /// A 4 mm drop of water at 3 m/s, 4 ms after it hits.
    fn default() -> Self {
        Self {
            diameter: 0.004,
            speed: 3.0,
            time: 0.004,
            density: 1000.0,
            surface_tension: 0.072,
            viscosity: 0.001,
        }
    }
}

impl CrownSplash {
    /// The crown a drop throws up, by the physics of the crown-splash
    /// regime, then scaled by `scale` (1 for life size; a product shot's
    /// splash is often many times life).
    ///
    /// With D the drop's diameter, U its speed, Weber number We = ρU²D/σ,
    /// Reynolds number Re = ρUD/μ and τ = Ut/D the time in drop transits:
    ///
    /// - the sheet leaves the liquid e₀ ≈ 0.7·D·Re^−½ thick, and its rim
    ///   grows linearly, r = e₀/2 + (13/We)·U·t — Agbaglah and Deegan's fits
    ///   (*Growth and instability of the liquid rim in the crown splash
    ///   regime*, JFM 2014);
    /// - the crown's radius grows as √τ and its height as 0.6·U·t (the same
    ///   paper), so height goes as the radius squared, which is the wall's
    ///   flare;
    /// - the rim is a liquid cylinder, and Rayleigh–Plateau's fastest-growing
    ///   wavelength is 9.02 of its radii: that many jets fit round the crown;
    /// - no drops break off before τ ≈ 2.7 (ibid.); after it the jets grow,
    ///   and break into drops about 1.89 jet diameters across (Rayleigh's
    ///   jet breakup).
    ///
    /// The sheet is held to at least a third of the rim's radius so the mesh
    /// can keep it whole: the real one is thinner than a mesh cell at any
    /// scale a product shot uses.
    pub fn from_impact(impact: &Impact, scale: f32) -> Self {
        let i = impact;
        let (d, u) = (i.diameter.max(1e-5), i.speed.max(1e-3));
        let we = i.density * u * u * d / i.surface_tension.max(1e-6);
        let re = i.density * u * d / i.viscosity.max(1e-9);
        let tau = u * i.time.max(0.0) / d;
        let e0 = 0.7 * d / re.sqrt();
        let rim = e0 * 0.5 + 13.0 / we * u * i.time;
        let crown = d * (0.5 + 0.9 * tau.sqrt());
        let base = d * (0.5 + 0.6 * tau.sqrt());
        let height = 0.6 * u * i.time;
        let jets = ((std::f32::consts::TAU * crown) / (9.02 * rim.max(1e-7)))
            .round()
            .clamp(6.0, 64.0) as u32;
        let grown = (tau - 2.7).max(0.0);
        let jet_length = (rim * 4.0 * grown).min(height * 0.8);
        let chain = (grown * 1.2).ceil().min(3.0) as u32;
        Self {
            radius: base * scale,
            height: height * scale,
            flare: crown / base,
            thickness: (e0 * 1.5).max(rim * 0.35) * scale,
            rim: rim * scale,
            corrugation: (0.15 + 0.1 * tau).min(0.5),
            jets,
            jet_length: jet_length * scale,
            chain,
            spray: (jets as f32 * grown.min(3.0)) as u32,
            pool: 0.0,
            cell: rim * scale * 0.4,
            seed: 1,
        }
    }
}

/// A crown splash rising from y = 0 round the y axis, as [`CrownSplash`]
/// shapes it: an indexed mesh with normals, closed wherever it does not run
/// into the pool.
pub fn crown_splash(s: &CrownSplash) -> BufferGeometry {
    let field = SplashField::crown(s);
    let (lo, hi) = field.bounds(s.cell * 2.0);
    field
        .to_surface_nets_par(s.cell.max(1e-5), lo, hi)
        .to_geometry()
}

/// A liquid surface round simulated particles — a fluid solver's points
/// (the geometry nodes' SPH, a pour, a swirl) made a mesh to render: each
/// particle a sphere of `radius`, their union filleted over `radius` so
/// neighbours flow together as liquid does, meshed at `cell`. Particles are
/// binned, so each sample of the field looks only at its neighbours, and
/// tens of thousands of particles mesh in seconds.
pub fn liquid_from_particles(points: &[Vector3], radius: f32, cell: f32) -> BufferGeometry {
    if points.is_empty() {
        return BufferGeometry::new();
    }
    let field = ParticleField::new(points, radius.max(1e-6));
    let (lo, hi) = field.bounds();
    field
        .to_surface_nets_par(cell.max(1e-6), lo, hi)
        .to_geometry()
}

/// Spheres binned in cubes, smoothly joined.
struct ParticleField {
    points: Vec<Vector3>,
    radius: f32,
    k: f32,
    bin: f32,
    bins: std::collections::HashMap<(i32, i32, i32), Vec<u32>>,
}

impl ParticleField {
    fn new(points: &[Vector3], radius: f32) -> Self {
        let k = radius;
        // A bin holds what can reach a sample in it: a sphere plus the fillet.
        let bin = (radius + k) * 2.0;
        let mut bins: std::collections::HashMap<(i32, i32, i32), Vec<u32>> =
            std::collections::HashMap::new();
        for (i, p) in points.iter().enumerate() {
            bins.entry(Self::key_of(*p, bin))
                .or_default()
                .push(i as u32);
        }
        Self {
            points: points.to_vec(),
            radius,
            k,
            bin,
            bins,
        }
    }

    fn key_of(p: Vector3, bin: f32) -> (i32, i32, i32) {
        (
            (p.x / bin).floor() as i32,
            (p.y / bin).floor() as i32,
            (p.z / bin).floor() as i32,
        )
    }

    fn bounds(&self) -> (Vector3, Vector3) {
        let mut lo = Vector3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = Vector3::new(f32::MIN, f32::MIN, f32::MIN);
        for p in &self.points {
            lo = Vector3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Vector3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        let m = self.radius * 2.0 + self.k;
        (lo - Vector3::new(m, m, m), hi + Vector3::new(m, m, m))
    }
}

impl Sdf3 for ParticleField {
    fn distance(&self, p: Vector3) -> f32 {
        let (cx, cy, cz) = Self::key_of(p, self.bin);
        let mut d = f32::MAX;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in self
                        .bins
                        .get(&(cx + dx, cy + dy, cz + dz))
                        .into_iter()
                        .flatten()
                    {
                        let s = (p - self.points[i as usize]).length() - self.radius;
                        d = if d == f32::MAX {
                            s
                        } else {
                            smooth_union(d, s, self.k)
                        };
                    }
                }
            }
        }
        // Nothing near: at least a bin away.
        if d == f32::MAX {
            self.bin
        } else {
            d.min(self.bin)
        }
    }
}

/// The pieces a splash is built from.
#[derive(Debug, Clone, Copy)]
enum Piece {
    /// A capsule from `a` to `b`, radius `ra` at `a` and `rb` at `b`.
    Capsule {
        a: Vector3,
        b: Vector3,
        ra: f32,
        rb: f32,
    },
    /// A sphere.
    Ball { c: Vector3, r: f32 },
    /// An ellipsoid with radii `r` along the axes, at `c`.
    Flat { c: Vector3, r: Vector3 },
}

impl Piece {
    fn distance(&self, p: Vector3) -> f32 {
        match *self {
            Piece::Capsule { a, b, ra, rb } => crate::sdf::d3::tapered_capsule(p, a, b, ra, rb),
            Piece::Ball { c, r } => (p - c).length() - r,
            Piece::Flat { c, r } => crate::sdf::d3::ellipsoid(p - c, r),
        }
    }

    /// A sphere that holds the piece: centre and radius.
    fn bound(&self) -> (Vector3, f32) {
        match *self {
            Piece::Capsule { a, b, ra, rb } => ((a + b) * 0.5, (b - a).length() * 0.5 + ra.max(rb)),
            Piece::Ball { c, r } => (c, r),
            Piece::Flat { c, r } => (c, r.x.max(r.y).max(r.z)),
        }
    }
}

/// The splash's field: its pieces, filleted together over `k`, each skipped
/// where it is too far away to change the answer.
struct SplashField {
    pieces: Vec<(Piece, Vector3, f32)>,
    k: f32,
    /// The pieces binned in cubes of `bin`: each in every bin its sphere,
    /// grown by the fillet and a bin, reaches — so a sample sees every
    /// piece that can matter within a bin of the surface, and nothing else.
    bin: f32,
    bins: std::collections::HashMap<(i32, i32, i32), Vec<u32>>,
    /// Ripples on the liquid's skin: amplitude and feature size.
    ripple: (f32, f32),
}

impl SplashField {
    fn new(pieces: Vec<Piece>, k: f32, ripple: (f32, f32)) -> Self {
        let pieces: Vec<(Piece, Vector3, f32)> = pieces
            .into_iter()
            .map(|p| {
                let (c, r) = p.bound();
                (p, c, r)
            })
            .collect();
        let bin = (k * 4.0).max(1e-5);
        let mut bins: std::collections::HashMap<(i32, i32, i32), Vec<u32>> =
            std::collections::HashMap::new();
        for (i, &(_, c, r)) in pieces.iter().enumerate() {
            let reach = r + k + bin;
            let lo = |v: f32| ((v - reach) / bin).floor() as i32;
            let hi = |v: f32| ((v + reach) / bin).floor() as i32;
            for x in lo(c.x)..=hi(c.x) {
                for y in lo(c.y)..=hi(c.y) {
                    for z in lo(c.z)..=hi(c.z) {
                        bins.entry((x, y, z)).or_default().push(i as u32);
                    }
                }
            }
        }
        Self {
            pieces,
            k,
            bin,
            bins,
            ripple,
        }
    }

    /// The union of the pieces near `p`, filleted, before the ripple.
    fn body(&self, p: Vector3) -> f32 {
        let key = (
            (p.x / self.bin).floor() as i32,
            (p.y / self.bin).floor() as i32,
            (p.z / self.bin).floor() as i32,
        );
        let Some(list) = self.bins.get(&key) else {
            return self.bin;
        };
        let mut d = f32::MAX;
        for &i in list {
            let (piece, c, r) = self.pieces[i as usize];
            // Further than the fillet's reach beyond the nearest so far: this
            // piece cannot change the union.
            if (p - c).length() - r > d + self.k {
                continue;
            }
            d = if d == f32::MAX {
                piece.distance(p)
            } else {
                smooth_union(d, piece.distance(p), self.k)
            };
        }
        d.min(self.bin)
    }

    /// Fine ripples on the skin, as surface tension leaves on a fast sheet.
    fn ripple_at(&self, p: Vector3) -> f32 {
        let (amp, size) = self.ripple;
        if amp <= 0.0 {
            return 0.0;
        }
        (value_noise3(p * (1.0 / size)) - 0.5) * 2.0 * amp
    }

    fn crown(s: &CrownSplash) -> Self {
        let mut rng = Rng(s.seed ^ 0x6a09_e667_f3bc_c909);
        let mut pieces = Vec::new();
        let tau = std::f32::consts::TAU;
        let t = s.thickness.max(1e-5);
        let rim = s.rim.max(1e-5);
        let rim_r = s.radius * s.flare;
        let h = s.height.max(1e-5);
        // The wall's profile: height going as radius squared (Agbaglah and
        // Deegan), so it flares more the higher it rises.
        let wall_radius = |z: f32| {
            let f = (z / h).clamp(0.0, 1.0);
            s.radius * (1.0 + f * (s.flare * s.flare - 1.0)).sqrt()
        };
        // A slow wobble of the whole crown: no two splashes are lathes.
        let phases: Vec<f32> = (0..3).map(|_| rng.unit() * tau).collect();
        let wobble = |a: f32| {
            0.035
                * ((2.0 * a + phases[0]).sin()
                    + 0.6 * (3.0 * a + phases[1]).sin()
                    + 0.4 * (5.0 * a + phases[2]).sin())
        };
        let at = |a: f32, z: f32| {
            let r = wall_radius(z) * (1.0 + wobble(a) * z / h);
            Vector3::new(a.sin() * r, z * (1.0 + wobble(a)), a.cos() * r)
        };
        // The jets' angles: the fastest-growing Rayleigh–Plateau mode, the
        // crests not quite even.
        let n = s.jets.max(3);
        let crests: Vec<f32> = (0..n)
            .map(|j| (j as f32 + (rng.unit() - 0.5) * 0.3) / n as f32 * tau)
            .collect();
        // The rim's corrugation at angle `a`: swollen at the crests, thinned
        // between them.
        let corrugated = |a: f32| {
            let phase = crests
                .iter()
                .map(|&c| ((a - c + tau * 1.5) % tau - tau * 0.5).abs())
                .fold(f32::MAX, f32::min);
            let k = (phase / (tau / n as f32) * std::f32::consts::PI * 2.0).cos();
            1.0 + s.corrugation * k
        };
        // The sheet: walls round the circle, close enough to fill in as one,
        // each in three pieces up the flaring profile, thinning as it rises.
        let walls = ((tau * s.radius / (t * 1.1)).ceil() as usize).max(12);
        for i in 0..walls {
            let a = i as f32 / walls as f32 * tau;
            let zs = [0.0, h * 0.4, h * 0.75, h];
            for k in 0..3 {
                let thin = |z: f32| t * (1.0 - 0.45 * z / h);
                pieces.push(Piece::Capsule {
                    a: at(a, zs[k]),
                    b: at(a, zs[k + 1]),
                    ra: thin(zs[k]),
                    rb: thin(zs[k + 1]),
                });
            }
        }
        // The rim: a corrugated bead along the top.
        let beads = walls * 2;
        for i in 0..beads {
            let (a0, a1) = (
                i as f32 / beads as f32 * tau,
                (i + 1) as f32 / beads as f32 * tau,
            );
            pieces.push(Piece::Capsule {
                a: at(a0, h),
                b: at(a1, h),
                ra: rim * corrugated(a0),
                rb: rim * corrugated(a1),
            });
        }
        // The jets, from the crests: out along the flare and up, thinning;
        // their tips broken into drops about 1.89 jet diameters across
        // (Rayleigh), each further out and smaller.
        for &a in &crests {
            if s.jet_length <= 0.0 {
                break;
            }
            let root = at(a, h);
            let out = Vector3::new(a.sin(), 0.0, a.cos());
            // The jet leaves along the wall's own slope at the top.
            let slope = (wall_radius(h) - wall_radius(h * 0.9)) / (h * 0.1);
            let dir = (out * slope + Vector3::new(0.0, 1.0, 0.0)).normalize();
            let dir = (dir + Vector3::new((rng.unit() - 0.5) * 0.2, 0.0, (rng.unit() - 0.5) * 0.2))
                .normalize();
            let len = s.jet_length * (0.55 + rng.unit() * 0.8);
            let tip = root + dir * len;
            let r_jet = rim * (0.45 + rng.unit() * 0.25);
            pieces.push(Piece::Capsule {
                a: root,
                b: tip,
                ra: rim * (1.0 + s.corrugation),
                rb: r_jet,
            });
            let mut at_tip = tip;
            let mut r = r_jet * 1.89;
            let chain = if s.chain == 0 {
                0
            } else {
                1 + (rng.unit() * s.chain as f32) as u32
            }
            .min(s.chain);
            for k in 0..chain {
                let gap = r * (if k == 0 { 0.3 } else { 1.0 } + rng.unit() * 1.2);
                let c = at_tip + dir * (gap + r);
                pieces.push(Piece::Ball { c, r });
                at_tip = c + dir * r;
                r *= 0.6 + rng.unit() * 0.25;
            }
        }
        // Spray: small drops flung beyond the jets, along their headings.
        for _ in 0..s.spray {
            let a =
                crests[(rng.unit() * n as f32) as usize % n as usize] + (rng.unit() - 0.5) * 0.25;
            let out = Vector3::new(a.sin(), 0.0, a.cos());
            let reach = rim_r + s.jet_length * (0.8 + rng.unit() * 1.6);
            let y = h + s.jet_length * (0.6 + rng.unit() * 1.2);
            let c = out * reach + Vector3::new(0.0, y, 0.0);
            let r = rim * (0.25 + rng.unit().powi(2) * 0.8);
            let dir = (out * 0.6 + Vector3::new(0.0, 1.0, 0.0)).normalize();
            pieces.push(Piece::Capsule {
                a: c - dir * r * 0.6,
                b: c + dir * r * 0.6,
                ra: r,
                rb: r * 0.85,
            });
        }
        // The pool: a shallow disc of liquid the crown rises from.
        if s.pool > 0.0 {
            pieces.push(Piece::Flat {
                c: Vector3::new(0.0, -t * 0.5, 0.0),
                r: Vector3::new(s.pool, t * 1.5, s.pool),
            });
        }
        Self::new(pieces, t.min(rim) * 0.9, (t * 0.12, t * 2.5))
    }

    fn bounds(&self, margin: f32) -> (Vector3, Vector3) {
        let mut lo = Vector3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = Vector3::new(f32::MIN, f32::MIN, f32::MIN);
        for &(_, c, r) in &self.pieces {
            let e = Vector3::new(r, r, r);
            let (a, b) = (c - e, c + e);
            lo = Vector3::new(lo.x.min(a.x), lo.y.min(a.y), lo.z.min(a.z));
            hi = Vector3::new(hi.x.max(b.x), hi.y.max(b.y), hi.z.max(b.z));
        }
        let m = Vector3::new(margin + self.k, margin + self.k, margin + self.k);
        (lo - m, hi + m)
    }
}

impl Sdf3 for SplashField {
    fn distance(&self, p: Vector3) -> f32 {
        self.body(p) + self.ripple_at(p)
    }
}

/// Smooth value noise in 3D, 0..1, feature size 1.
fn value_noise3(p: Vector3) -> f32 {
    let c = [p.x.floor(), p.y.floor(), p.z.floor()];
    let f = [p.x - c[0], p.y - c[1], p.z - c[2]].map(|t| t * t * (3.0 - 2.0 * t));
    let h = |x: i32, y: i32, z: i32| {
        let mut v = (x as u32).wrapping_mul(0x8da6_b343)
            ^ (y as u32).wrapping_mul(0xd816_3841)
            ^ (z as u32).wrapping_mul(0xcb1a_b31f);
        v ^= v >> 16;
        v = v.wrapping_mul(0x7feb_352d);
        v ^= v >> 15;
        (v >> 8) as f32 / (1u32 << 24) as f32
    };
    let (x, y, z) = (c[0] as i32, c[1] as i32, c[2] as i32);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = l(h(x, y, z), h(x + 1, y, z), f[0]);
    let x10 = l(h(x, y + 1, z), h(x + 1, y + 1, z), f[0]);
    let x01 = l(h(x, y, z + 1), h(x + 1, y, z + 1), f[0]);
    let x11 = l(h(x, y + 1, z + 1), h(x + 1, y + 1, z + 1), f[0]);
    l(l(x00, x10, f[1]), l(x01, x11, f[1]), f[2])
}

/// A small generator, so a seed gives the same splash.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> CrownSplash {
        CrownSplash {
            cell: 0.0012,
            spray: 12,
            ..Default::default()
        }
    }

    #[test]
    fn a_crown_is_a_closed_ring_with_jets_reaching_above_it() {
        let s = small();
        let g = crown_splash(&s);
        let pos = &g.get_attribute("position").unwrap().array;
        assert!(g.index.as_ref().unwrap().len() / 3 > 2000);
        let ys: Vec<f32> = pos.chunks(3).map(|v| v[1]).collect();
        let top = ys.iter().cloned().fold(f32::MIN, f32::max);
        assert!(
            top > s.height * 1.2,
            "jets should rise above the rim: {top}"
        );
        // The middle is open: the crown is a ring, not a column.
        let field = SplashField::crown(&s);
        assert!(field.distance(Vector3::new(0.0, s.height * 0.5, 0.0)) > 0.0);
        // The sheet is there all the way round, half way up.
        for k in 0..36 {
            let a = k as f32 / 36.0 * std::f32::consts::TAU;
            let r = s.radius * (1.0 + (s.flare - 1.0) * 0.5);
            let d = field.distance(Vector3::new(a.sin() * r, s.height * 0.5, a.cos() * r));
            assert!(d < s.thickness, "a hole in the sheet at {a}: {d}");
        }
    }

    #[test]
    fn close_particles_flow_into_one_body_and_far_ones_stay_drops() {
        let r = 0.01;
        // A line of particles a radius apart, and one far off.
        let mut pts: Vec<Vector3> = (0..10)
            .map(|i| Vector3::new(i as f32 * r, 0.0, 0.0))
            .collect();
        pts.push(Vector3::new(0.0, 0.2, 0.0));
        let field = ParticleField::new(&pts, r);
        // Between neighbours the field is inside: joined.
        assert!(field.distance(Vector3::new(r * 4.5, 0.0, 0.0)) < -r * 0.5);
        // Between the line and the lone drop it is outside.
        assert!(field.distance(Vector3::new(0.0, 0.1, 0.0)) > 0.0);
        let g = liquid_from_particles(&pts, r, r * 0.4);
        assert!(g.index.as_ref().unwrap().len() / 3 > 100);
    }

    #[test]
    fn an_impact_gives_the_crown_the_papers_predict() {
        // 4 mm of water at 3 m/s, 4 ms on: We 500, τ = 3 — just past the
        // onset of breakup.
        let c = CrownSplash::from_impact(&Impact::default(), 1.0);
        let we: f32 = 1000.0 * 9.0 * 0.004 / 0.072;
        assert!((we - 500.0).abs() < 1.0);
        // Rim: e0/2 + 13/We · U t.
        let re = 1000.0f32 * 3.0 * 0.004 / 0.001;
        let rim = 0.7 * 0.004 / re.sqrt() * 0.5 + 13.0 / we * 3.0 * 0.004;
        assert!((c.rim - rim).abs() < 1e-7, "{} {}", c.rim, rim);
        // Height 0.6 U t; jets the circumference over 9.02 rim radii.
        assert!((c.height - 0.6 * 3.0 * 0.004).abs() < 1e-6);
        let crown = c.radius * c.flare;
        let n = (std::f32::consts::TAU * crown / (9.02 * c.rim)).round() as u32;
        assert_eq!(c.jets, n);
        assert!((12..=40).contains(&c.jets), "{} jets", c.jets);
        // Before τ = 2.7 the jets have not grown; after it they have.
        let early = CrownSplash::from_impact(
            &Impact {
                time: 0.003,
                ..Impact::default()
            },
            1.0,
        );
        assert_eq!(early.jet_length, 0.0);
        assert!(c.jet_length > 0.0);
        // Scaled, every length scales and nothing else.
        let big = CrownSplash::from_impact(&Impact::default(), 20.0);
        assert!((big.radius / c.radius - 20.0).abs() < 1e-3 && big.jets == c.jets);
    }

    #[test]
    fn culling_does_not_change_the_field() {
        let field = SplashField::crown(&small());
        let full = |p: Vector3| {
            field.pieces.iter().fold(f32::MAX, |d, (piece, _, _)| {
                if d == f32::MAX {
                    piece.distance(p)
                } else {
                    smooth_union(d, piece.distance(p), field.k)
                }
            }) + field.ripple_at(p)
        };
        let mut rng = Rng(5);
        for _ in 0..2000 {
            let p =
                Vector3::new(rng.unit() - 0.5, rng.unit() * 0.1 - 0.01, rng.unit() - 0.5) * 0.12;
            let (a, b) = (field.distance(p), full(p));
            // Near the surface, where it matters, they agree.
            if b.abs() < field.bin * 0.9 {
                assert!((a - b).abs() < 1e-4, "{a} against {b} at {p:?}");
            }
        }
    }
}

/// A splash the way a fluid simulator makes one: particles of liquid thrown
/// out of an impact and flown ballistically to the moment frozen, then
/// meshed by a particle level set — Blender's pipeline (Mantaflow's FLIP
/// particles, meshed by an "improved particle level set" and smoothed), with
/// the solver replaced by the ejecta's known kinematics so it takes seconds,
/// not hours.
///
/// Liquid leaves the impact ring over time, the earliest fastest — its speed
/// falls as one over the root of the time since impact, as the ejecta
/// sheet's does — at a steep angle out. Flown under gravity to the moment
/// frozen, those trajectories *are* the crown: the early, fast liquid high
/// and far out at the rim, the late, slow liquid low at its foot, the wall
/// flaring between. At the rim's Rayleigh–Plateau crests the liquid goes
/// faster and further, into ligaments whose ends bead off into drops; between
/// the crests the rim has retracted into scallops. A pool round the foot,
/// with the wave the crown left travelling out across it, completes it.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSplash {
    /// Where the liquid leaves the surface: the impact ring's radius.
    pub radius: f32,
    /// The ejecta's speed one `onset` after impact, m/s.
    pub speed: f32,
    /// The ejection's characteristic time: speed goes as √(onset / t).
    pub onset: f32,
    /// The moment frozen, s after impact.
    pub time: f32,
    /// The ejecta's angle above the horizontal, radians.
    pub angle: f32,
    /// Rayleigh–Plateau crests round the rim: the jets.
    pub jets: u32,
    /// A liquid particle's radius: the mesh's finest detail.
    pub particle: f32,
    /// The pool round the foot, 0 for none.
    pub pool: f32,
    pub gravity: f32,
    /// Smoothing passes over the mesh (Taubin's, which does not shrink it).
    pub smoothing: u32,
    pub seed: u64,
}

impl Default for ParticleSplash {
    fn default() -> Self {
        Self {
            radius: 0.03,
            speed: 1.3,
            onset: 0.004,
            time: 0.05,
            angle: 1.15,
            jets: 18,
            particle: 0.0011,
            pool: 0.06,
            gravity: 9.81,
            smoothing: 10,
            seed: 1,
        }
    }
}

impl ParticleSplash {
    /// The liquid's particles at the moment frozen: centre and radius.
    pub fn particles(&self) -> Vec<(Vector3, f32)> {
        let mut rng = Rng(self.seed ^ 0x3c6e_f372_fe94_f82b);
        let tau = std::f32::consts::TAU;
        let r = self.particle.max(1e-5);
        let spacing = r * 0.9;
        let n = self.jets.max(3);
        let crests: Vec<f32> = (0..n)
            .map(|j| (j as f32 + (rng.unit() - 0.5) * 0.45) / n as f32 * tau)
            .collect();
        // Each crest's own strength: how far its scallop stands up, how long
        // its jet is (some have none yet).
        let vigour: Vec<f32> = (0..n).map(|_| 0.4 + rng.unit() * 0.6).collect();
        // The nearest crest to angle `a` and how close, 1 on it, 0 midway.
        let crest = |a: f32| {
            let (k, d) = crests
                .iter()
                .enumerate()
                .map(|(k, &c)| (k, ((a - c + tau * 1.5) % tau - tau * 0.5).abs()))
                .fold((0, f32::MAX), |b, x| if x.1 < b.1 { x } else { b });
            (k, (1.0 - d / (tau / n as f32 * 0.5)).clamp(0.0, 1.0))
        };
        // No splash is a lathe: the ejection is a little stronger on one
        // side (a drop never falls quite straight) and uneven round the ring.
        let phases: Vec<f32> = (0..4).map(|_| rng.unit() * tau).collect();
        let uneven = |a: f32| {
            1.0 + 0.07 * (a + phases[0]).sin()
                + 0.045 * (2.0 * a + phases[1]).sin()
                + 0.03 * (3.0 * a + phases[2]).sin()
        };
        let lean = Vector3::new(phases[3].sin(), 0.0, phases[3].cos()) * 0.06;
        let mut out = Vec::new();
        // Where a parcel ejected at `te` with speed scale `k`, at angle `a`
        // round the ring and `tilt` above the horizontal, is at the moment.
        let fly = |a: f32, te: f32, k: f32, tilt: f32| {
            let v = self.speed * (self.onset / (te + self.onset * 0.25)).sqrt() * k * uneven(a);
            let dt = (self.time - te).max(0.0);
            let dir = Vector3::new(a.sin(), 0.0, a.cos());
            let horizontal = v * tilt.cos() * dt;
            let vertical = v * tilt.sin() * dt - 0.5 * self.gravity * dt * dt;
            let h = vertical.max(0.0);
            dir * (self.radius + horizontal) + lean * h + Vector3::new(0.0, h, 0.0)
        };
        // The sheet: parcels ejected through time, in rings half a particle
        // apart on the frozen sheet both ways — the time step chosen from how
        // fast the sheet's position changes with ejection time, so the rings
        // do not part where the old, fast liquid is stretched thin (they
        // would show as ripples). No jitter: a liquid sheet is smooth.
        let t_end = self.time * 0.85;
        let golden = 0.618_034f32;
        // The rim's height: the first liquid out, highest.
        let top = fly(0.0, 0.0, 1.0, self.angle).y.max(1e-6);
        let mut te = 0.0f32;
        let mut ring_index = 0u32;
        while te < t_end {
            let p0 = fly(0.0, te, 1.0, self.angle);
            let ring = (p0.x * p0.x + p0.z * p0.z).sqrt().max(self.radius);
            let around = ((tau * ring / (spacing * 0.55)) as usize).max(24);
            // How far up the sheet. The new liquid at the foot is thick, the
            // sheet thins as it rises; under each crest a rib runs down it
            // (the rim's instability, left on the wall); just under the rim
            // it has torn between the crests, each scallop its own depth.
            let up = (p0.y / top).clamp(0.0, 1.0);
            let phase = (ring_index as f32 * golden).fract();
            for i in 0..around {
                let a = (i as f32 + phase) / around as f32 * tau;
                let (k, c) = crest(a);
                // The scallops between the crests are torn down from the rim,
                // the crests tapering to cusps where the jets begin.
                let torn_from = 1.0 - 0.2 * vigour[k];
                if up > torn_from && c < ((up - torn_from) / (1.0 - torn_from)).powf(0.75) * 0.97 {
                    continue;
                }
                let p = fly(a, te, 1.0 + 0.07 * c * vigour[k] * up * up, self.angle);
                let rib = 1.0 + 0.3 * c * c * up;
                out.push((p, r * (1.0 + 0.35 * (1.0 - up)) * rib * (1.0 - 0.25 * up)));
            }
            // The next ring half a particle further along the sheet.
            let h = (self.time * 1e-3).max(1e-7);
            let speed = (fly(0.0, te + h, 1.0, self.angle) - p0).length() / h;
            te += (spacing * 0.55 / speed.max(1e-6)).max(self.time * 1e-4);
            ring_index += 1;
        }
        // The rim: the liquid the sheet sheds rolls up into a bead along its
        // top edge, swelling into each crest, where the jets start.
        let around =
            ((tau * fly(0.0, 0.0, 1.0, self.angle).length() / (spacing * 0.5)) as usize).max(48);
        for i in 0..around {
            let a = i as f32 / around as f32 * tau;
            let (k, c) = crest(a);
            // Only the cusp's tip: the scallops between have torn away.
            if c < 0.9 {
                continue;
            }
            let p = fly(a, 0.0, 1.0 + 0.07 * c * vigour[k], self.angle);
            out.push((p, r * (1.0 + 0.3 * vigour[k])));
        }
        // The jets: a ligament from each lively crest, the earliest and
        // fastest liquid, smooth and thinning, its end swollen into a drop
        // about to pinch off; beyond it, drops already gone (Rayleigh's
        // breakup leaves them about two ligament diameters across).
        for (k, &a) in crests.iter().enumerate() {
            if vigour[k] < 0.55 {
                continue;
            }
            let reach = 1.08 + 0.16 * vigour[k] * (0.6 + rng.unit() * 0.8);
            let root = 1.0 + 0.07 * vigour[k];
            let lig = r * (0.9 + rng.unit() * 0.3);
            let tilt = self.angle - 0.05 - rng.unit() * 0.1;
            let step = |k0: f32, k1: f32| {
                ((fly(a, 0.0, k1, tilt) - fly(a, 0.0, k0, tilt)).length() / (lig * 0.35))
                    .ceil()
                    .max(2.0) as usize
            };
            let steps = step(root, reach);
            for s in 0..=steps {
                let t = s as f32 / steps as f32;
                let kk = root + (reach - root) * t;
                // A cone out of the crest, thinning to the ligament, the tip
                // a round bulb.
                let bulb = (-((1.0 - t) / 0.1).powi(2)).exp();
                let cone = 1.0 + 0.9 * (1.0 - t / 0.4).max(0.0).powi(2);
                out.push((fly(a, 0.0, kk, tilt), lig * (0.75 * cone + 1.1 * bulb)));
            }
            let mut kk = reach;
            let mut drop = lig * 1.9;
            for _ in 0..(rng.unit() * 2.5) as usize {
                kk += 0.05 + rng.unit() * 0.08;
                out.push((fly(a, 0.0, kk, tilt + (rng.unit() - 0.5) * 0.05), drop));
                drop *= 0.7;
            }
        }
        // Spray: fine drops shed earlier from the crests, flying ahead.
        for _ in 0..(n * 3) {
            let a =
                crests[(rng.unit() * n as f32) as usize % n as usize] + (rng.unit() - 0.5) * 0.15;
            let p = fly(
                a,
                0.0,
                1.5 + rng.unit() * 0.5,
                self.angle - 0.2 + rng.unit() * 0.3,
            );
            out.push((p, r * (0.5 + rng.unit().powi(2) * 1.1)));
        }
        // The pool: a puddle, not a disc — its edge uneven, its film thinning
        // to it — lifted in the ring wave travelling out from the crown; and
        // a thinner film inside the crown, where the drop struck.
        if self.pool > 0.0 {
            let rows = (self.pool / spacing) as i32 + 2;
            let wave_at = self.radius + 0.35 * (self.pool - self.radius);
            let edge_phase: Vec<f32> = (0..3).map(|_| rng.unit() * tau).collect();
            let edge = |a: f32| {
                self.pool
                    * (1.0
                        + 0.08 * (2.0 * a + edge_phase[0]).sin()
                        + 0.05 * (3.0 * a + edge_phase[1]).sin()
                        + 0.03 * (5.0 * a + edge_phase[2]).sin())
            };
            for i in -rows..=rows {
                for j in -rows..=rows {
                    let (x, z) = (i as f32 * spacing, j as f32 * spacing);
                    let d = (x * x + z * z).sqrt();
                    let a = x.atan2(z);
                    let reach = edge(a);
                    if d > reach {
                        continue;
                    }
                    let to_edge = ((reach - d) / (r * 8.0)).clamp(0.0, 1.0);
                    let inside = d < self.radius * 0.9;
                    let wave = r * 2.0 * (-((d - wave_at) / (r * 6.0)).powi(2)).exp();
                    let size = if inside { 0.75 } else { 1.1 } * (0.55 + 0.45 * to_edge);
                    out.push((
                        Vector3::new(x, wave * to_edge - r * (1.0 - size) - r * 0.4, z),
                        r * size,
                    ));
                }
            }
        }
        out
    }
}

/// [`ParticleSplash`] meshed: its particles through [`particle_surface`],
/// with a kernel of 2.5 particle radii — wide enough that the sheet's
/// particles blend into one smooth surface instead of a pebbled one — a cell
/// of 0.55 radii and its smoothing.
pub fn particle_splash(s: &ParticleSplash) -> BufferGeometry {
    particle_surface(
        &s.particles(),
        s.particle * 2.5,
        s.particle * 0.55,
        s.smoothing,
    )
}

/// A liquid surface round particles (centre, radius), as fluid simulators
/// mesh theirs: Zhu and Bridson's particle level set — at each point, the
/// distance to the kernel-weighted average of the particles near it, less
/// their weighted radius — which keeps a sheet's thickness even and does not
/// bulge where particles bunch, as a union of spheres does. `support` is
/// the kernel's radius (about two particle radii), `cell` the grid's.
/// Then `smoothing` passes of Taubin's smoothing, which evens the surface
/// without shrinking it, as Blender's mesh smoothing does.
pub fn particle_surface(
    particles: &[(Vector3, f32)],
    support: f32,
    cell: f32,
    smoothing: u32,
) -> BufferGeometry {
    if particles.is_empty() {
        return BufferGeometry::new();
    }
    let field = LevelSet::new(particles, support.max(1e-6));
    let (lo, hi) = field.bounds();
    let mut nets = field.to_surface_nets_par(cell.max(1e-6), lo, hi);
    taubin(&mut nets, smoothing);
    nets.to_geometry()
}

struct LevelSet {
    particles: Vec<(Vector3, f32)>,
    support: f32,
    bins: std::collections::HashMap<(i32, i32, i32), Vec<u32>>,
}

impl LevelSet {
    fn new(particles: &[(Vector3, f32)], support: f32) -> Self {
        let mut bins: std::collections::HashMap<(i32, i32, i32), Vec<u32>> =
            std::collections::HashMap::new();
        for (i, (p, _)) in particles.iter().enumerate() {
            bins.entry(Self::key(*p, support))
                .or_default()
                .push(i as u32);
        }
        Self {
            particles: particles.to_vec(),
            support,
            bins,
        }
    }

    fn key(p: Vector3, bin: f32) -> (i32, i32, i32) {
        (
            (p.x / bin).floor() as i32,
            (p.y / bin).floor() as i32,
            (p.z / bin).floor() as i32,
        )
    }

    fn bounds(&self) -> (Vector3, Vector3) {
        let mut lo = Vector3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = Vector3::new(f32::MIN, f32::MIN, f32::MIN);
        for (p, _) in &self.particles {
            lo = Vector3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Vector3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        let m = Vector3::new(self.support * 1.5, self.support * 1.5, self.support * 1.5);
        (lo - m, hi + m)
    }
}

impl Sdf3 for LevelSet {
    fn distance(&self, x: Vector3) -> f32 {
        let (cx, cy, cz) = Self::key(x, self.support);
        let (mut wsum, mut centre, mut radius) = (0.0f32, Vector3::ZERO, 0.0f32);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in self
                        .bins
                        .get(&(cx + dx, cy + dy, cz + dz))
                        .into_iter()
                        .flatten()
                    {
                        let (p, r) = self.particles[i as usize];
                        let s2 = (x - p).length_sq() / (self.support * self.support);
                        if s2 >= 1.0 {
                            continue;
                        }
                        let w = (1.0 - s2).powi(3);
                        wsum += w;
                        centre = centre + p * w;
                        radius += r * w;
                    }
                }
            }
        }
        if wsum <= 0.0 {
            return self.support;
        }
        (x - centre * (1.0 / wsum)).length() - radius / wsum
    }
}

/// Taubin's λ|μ smoothing: a shrinking Laplacian step then an inflating one,
/// so detail is evened without the mesh losing volume. Normals are rebuilt
/// from the faces afterwards.
fn taubin(nets: &mut crate::sdf::SurfaceNets, passes: u32) {
    if passes == 0 {
        return;
    }
    let n = nets.position.len();
    let mut neighbours: Vec<Vec<u32>> = vec![Vec::new(); n];
    for t in nets.index.chunks(3) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if !neighbours[a as usize].contains(&b) {
                neighbours[a as usize].push(b);
            }
            if !neighbours[b as usize].contains(&a) {
                neighbours[b as usize].push(a);
            }
        }
    }
    for _ in 0..passes {
        for factor in [0.5f32, -0.53] {
            let moved: Vec<Vector3> = (0..n)
                .map(|i| {
                    let nb = &neighbours[i];
                    if nb.is_empty() {
                        return nets.position[i];
                    }
                    let mean = nb
                        .iter()
                        .fold(Vector3::ZERO, |s, &j| s + nets.position[j as usize])
                        * (1.0 / nb.len() as f32);
                    nets.position[i] + (mean - nets.position[i]) * factor
                })
                .collect();
            nets.position = moved;
        }
    }
    let mut normals = vec![Vector3::ZERO; n];
    for t in nets.index.chunks(3) {
        let (a, b, c) = (
            nets.position[t[0] as usize],
            nets.position[t[1] as usize],
            nets.position[t[2] as usize],
        );
        let f = (b - a).cross(c - a);
        for &k in t {
            normals[k as usize] = normals[k as usize] + f;
        }
    }
    nets.normal = normals
        .into_iter()
        .map(|v| {
            if v.length_sq() > 0.0 {
                v.normalize()
            } else {
                v
            }
        })
        .collect();
}

#[cfg(test)]
mod particle_tests {
    use super::*;

    #[test]
    fn a_particle_level_set_keeps_a_sheet_even() {
        // A flat sheet of particles, bunched in one patch: Zhu–Bridson's
        // surface stays at one particle radius either side, where a union
        // of spheres would bulge over the bunch.
        let r = 0.01;
        let mut pts = Vec::new();
        for i in 0..40 {
            for j in 0..40 {
                pts.push((Vector3::new(i as f32 * r * 0.9, 0.0, j as f32 * r * 0.9), r));
            }
        }
        for _ in 0..200 {
            pts.push((Vector3::new(0.18, 0.0, 0.18), r));
        }
        let field = LevelSet::new(&pts, r * 2.0);
        for (x, z) in [(0.1, 0.1), (0.18, 0.18), (0.3, 0.25)] {
            let above = field.distance(Vector3::new(x, r * 1.0, z));
            assert!(
                above.abs() < r * 0.15,
                "surface at one radius over ({x}, {z}): {above}"
            );
        }
    }

    #[test]
    fn a_particle_splash_is_a_crown_with_jets_above_its_pool() {
        let s = ParticleSplash {
            particle: 0.0016,
            ..Default::default()
        };
        let pts = s.particles();
        assert!(pts.len() > 1000);
        let top = pts.iter().map(|(p, _)| p.y).fold(f32::MIN, f32::max);
        // Rises well above the pool, and its rim stands out beyond the ring.
        assert!(top > s.radius * 0.8, "top {top}");
        let g = particle_splash(&s);
        assert!(g.index.as_ref().unwrap().len() / 3 > 5000);
    }
}
