//! JADE's multiple scattering against a Monte Carlo solution of the
//! radiative transfer equation: a slab of thickness L, lit head-on from
//! below, index matched (η = 1), isotropic scattering. Diffuse transmission
//! and reflection by light scattered at least twice, per unit irradiance.
use threers_foam::jade::diffusion::{assemble, DiffusionModel};
use threers_foam::jade::{from_sdf, sample_sites, Medium, MultipleScattering, PointLight};
use threers_foam::V3;

fn mc(st: f64, a: f64, l: f64, n: usize) -> (f64, f64) {
    mc_k(st, a, l, n, 2)
}

fn mc_k(st: f64, a: f64, l: f64, n: usize, min_k: usize) -> (f64, f64) {
    let mut s = 0x1234_5678_9abc_def1u64;
    let mut r = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let (mut t, mut re) = (0.0, 0.0);
    for _ in 0..n {
        let (mut z, mut mu, mut w, mut k) = (0.0f64, 1.0f64, 1.0f64, 0usize);
        loop {
            z += mu * (-(1.0 - r()).ln() / st);
            if z > l {
                if k >= min_k {
                    t += w;
                }
                break;
            }
            if z < 0.0 {
                if k >= min_k {
                    re += w;
                }
                break;
            }
            w *= a;
            k += 1;
            mu = 2.0 * r() - 1.0;
            if w < 1e-3 {
                if r() < 0.5 {
                    break;
                }
                w *= 2.0;
            }
        }
    }
    (t / n as f64, re / n as f64)
}

/// The threers path tracer's subsurface walk, ported line for line (f32,
/// channel MIS collapsed to one channel, roulette after 8 steps), on an
/// ideal slab: in through the top with a cosine-distributed direction, and
/// the weight of walks that leave through the bottom.
fn pt_walk_port(st: f32, a: f32, l: f32, n: usize) -> f64 {
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut r = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        ((s >> 40) as f32) / (1u64 << 24) as f32
    };
    let mut total = 0.0f64;
    for _ in 0..n {
        // Cosine-weighted, inward (−z from the top face at z = l).
        let (u1, u2) = (r(), r());
        let cos_t = (1.0 - u1).sqrt();
        let _ = u2;
        let mut z = l - 1e-6;
        let mut dz = -cos_t;
        let mut tp = 1.0f32;
        let mut out = 0.0f64;
        for step in 0..4096 {
            let t = -(1.0 - r()).max(1e-12).ln() / st;
            let znew = z + dz * t;
            if znew <= 0.0 {
                out = tp as f64;
                break;
            }
            if znew >= l {
                break;
            }
            z = znew;
            tp *= a;
            dz = 1.0 - 2.0 * r();
            if step >= 8 {
                let q = tp.min(0.99);
                if q <= 0.0 || r() >= q {
                    break;
                }
                tp /= q;
            }
        }
        total += out;
    }
    total / n as f64
}

fn main() {
    if std::env::var("PORT").is_ok() {
        for st in [10.0f32, 20.0, 40.0] {
            let p = pt_walk_port(st, 0.9999, 0.4, 2_000_000);
            let (t, _) = mc_k(st as f64, 0.9999, 0.4, 2_000_000, 1);
            println!(
                "σt {st}: ported walk transmits {p:.4}, MC {t:.4} ({:.2}×)",
                p / t
            );
        }
        return;
    }
    if std::env::var("MC_ONLY").is_ok() {
        for st in [10.0, 20.0, 40.0] {
            let a: f64 = std::env::var("ALBEDO")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.9906);
            let (t, r) = mc_k(st, a, 0.4, 2_000_000, 1);
            println!("MC σt {st}: transmitted {t:.4}, reflected {r:.4} (scattered at least once)");
        }
        return;
    }
    let l = 0.4;
    let half = 1.5;
    let sdf = move |p: V3| {
        (p.z().abs() - l / 2.0)
            .max(p.x().abs() - half)
            .max(p.y().abs() - half)
    };
    let n_surf: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(60_000);
    let sites = sample_sites(
        sdf,
        V3::new(-1.8, -1.8, -0.6),
        V3::new(1.8, 1.8, 0.6),
        20_000,
        n_surf,
        0.04,
        6,
    );
    let mut j = from_sdf(
        sdf,
        &sites,
        Medium {
            sigma_t: [1.0; 3],
            g: 0.0,
            eta: 1.0,
        },
    );
    println!(
        "slab L {l}: {} cells, wall size {:.4}",
        j.foam.len(),
        j.mean_wall_size()
    );
    // Far light below: E = 1 at the bottom face.
    let light = PointLight {
        position: V3::new(0.0, 0.0, -1000.0),
        intensity: [1e6; 3],
    };
    let cases = [
        (10.0, 0.99),
        (20.0, 0.99),
        (40.0, 0.99),
        (20.0, 0.95),
        (20.0, 0.9),
        (20.0, 0.8),
    ];
    let refs: Vec<(f64, f64)> = cases.iter().map(|&(st, a)| mc(st, a, l, 400_000)).collect();
    for model in [DiffusionModel::Classical, DiffusionModel::Grosjean] {
        j.diffusion_model = model;
        let (mut et, mut er) = (0.0f64, 0.0f64);
        for (&(st, a), &(t, r)) in cases.iter().zip(&refs) {
            j.medium.sigma_t = [st; 3];
            j.albedo_override = Some(vec![[a; 3]; j.foam.len()]);
            let ls = j.light(light);
            let sys = assemble(&j, 0);
            let (mut top, mut ta, mut bot, mut ba) = (0.0, 0.0, 0.0, 0.0);
            for (w, wall) in j.walls.iter().enumerate() {
                let c = wall.centroid;
                if c.x().abs() > 0.4 || c.y().abs() > 0.4 {
                    continue;
                }
                let ap = j.projected_area(w as u32);
                let m = sys.wall_g[w] * ls.phi[0][sys.row_of[wall.inner as usize] as usize];
                if c.z() > 0.0 {
                    top += ap * m;
                    ta += ap;
                } else {
                    bot += ap * m;
                    ba += ap;
                }
            }
            let (rt, rr) = (top / ta / t, bot / ba / r);
            et += (rt.ln()).abs();
            er += (rr.ln()).abs();
            println!("{model:?} σt {st:4} a {a}: transmission {:.4} vs MC {t:.4} ({rt:.2}×) | reflection {:.4} vs {r:.4} ({rr:.2}×)", top / ta, bot / ba);
        }
        let n = cases.len() as f64;
        println!(
            "{model:?}: mean |log ratio| transmission {:.3}, reflection {:.3}",
            et / n,
            er / n
        );
    }
    // The dipole: exitance at the corners near the middle of each face.
    j.multiple_scattering = MultipleScattering::Dipole;
    let mut er = 0.0f64;
    for (&(st, a), &(t, r)) in cases.iter().zip(&refs) {
        j.medium.sigma_t = [st; 3];
        j.albedo_override = Some(vec![[a; 3]; j.foam.len()]);
        let ls = j.light(light);
        let (mut top, mut nt, mut bot, mut nb) = (0.0, 0.0, 0.0, 0.0);
        for (c, p) in j.surface.position.iter().enumerate() {
            if p.x().abs() > 0.4 || p.y().abs() > 0.4 {
                continue;
            }
            if p.z() > 0.0 {
                top += ls.corner_exitance[c][0];
                nt += 1.0;
            } else {
                bot += ls.corner_exitance[c][0];
                nb += 1.0;
            }
        }
        let rr = bot / nb / r;
        er += rr.ln().abs();
        println!("Dipole σt {st:4} a {a}: transmission {:.4} vs MC {t:.4} | reflection {:.4} vs {r:.4} ({rr:.2}×)", top / nt, bot / nb);
    }
    println!(
        "Dipole: mean |log ratio| reflection {:.3}",
        er / cases.len() as f64
    );
}
