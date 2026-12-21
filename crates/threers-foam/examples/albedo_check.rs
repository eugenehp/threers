//! Reflectance of a thick sphere lit head-on, JADE vs the base colour the
//! albedo inversion promises, across extinctions.
use threers_foam::jade::{from_sdf, sample_sites, Camera, Medium, PointLight};
use threers_foam::V3;

fn main() {
    let sdf = |p: V3| p.length() - 1.0;
    let n_surf: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(40_000);
    let n_vol: usize = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(15_000);
    let band: f64 = std::env::args()
        .nth(3)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.08);
    let sites = sample_sites(sdf, V3::splat(-1.3), V3::splat(1.3), n_vol, n_surf, band, 4);
    let mut j = from_sdf(
        sdf,
        &sites,
        Medium {
            sigma_t: [1.0; 3],
            g: 0.0,
            eta: 1.4,
        },
    );
    j.surface.base_color.fill([0.8; 3]);
    println!(
        "cells {}, mean wall size {:.4}",
        j.foam.len(),
        j.mean_wall_size()
    );
    {
        let n = j.walls.len() as f64;
        let c: f64 = j
            .walls
            .iter()
            .map(|w| w.centroid.length() - 1.0)
            .sum::<f64>()
            / n;
        let s: f64 = j
            .walls
            .iter()
            .map(|w| w.surface.length() - 1.0)
            .sum::<f64>()
            / n;
        let sites_in: f64 = j
            .walls
            .iter()
            .map(|w| j.foam.sites[w.inner as usize].length() - 1.0)
            .sum::<f64>()
            / n;
        let sites_out: f64 = j
            .walls
            .iter()
            .map(|w| j.foam.sites[w.outer as usize].length() - 1.0)
            .sum::<f64>()
            / n;
        println!("radial offset: wall centroid {c:.4}, surface estimate {s:.4}, inner site {sites_in:.4}, outer site {sites_out:.4}");
    }
    let cam = Camera::look_at(
        V3::new(0.0, 0.0, 4.0),
        V3::ZERO,
        V3::new(0.0, 1.0, 0.0),
        6.0,
        16,
        16,
    );
    let light = PointLight {
        position: V3::new(0.0, 0.0, 400.0),
        intensity: [400.0 * 400.0; 3],
    };
    for st in [2.0, 5.0, 10.0, 20.0, 40.0, 80.0] {
        j.medium.sigma_t = [st; 3];
        let ls = j.light(light);
        if st == 2.0 {
            // Light-side length per cell against the true chord to the sphere.
            let (mut bias, mut abs, mut n, mut rawb) = (0.0, 0.0, 0, 0.0);
            for (i, p) in j.foam.sites.iter().enumerate() {
                if !j.inside[i] || p.z() < 0.5 {
                    continue;
                }
                let r2 = 1.0 - p.x() * p.x() - p.y() * p.y();
                let truth = r2.max(0.0).sqrt() - p.z();
                if truth > 0.06 {
                    continue;
                }
                let raw = j.path_to(i as u32, *p, light.position).0;
                rawb += raw - truth;
                bias += ls.len[i] - truth;
                abs += (ls.len[i] - truth).abs();
                n += 1;
            }
            let mut bins = [(0.0f64, 0usize); 6];
            for (i, p) in j.foam.sites.iter().enumerate() {
                if !j.inside[i] || p.z() < 0.5 {
                    continue;
                }
                let r2 = 1.0 - p.x() * p.x() - p.y() * p.y();
                let truth = r2.max(0.0).sqrt() - p.z();
                let b = ((truth / 0.02) as usize).min(5);
                bins[b].0 += j.path_to(i as u32, *p, light.position).0 - truth;
                bins[b].1 += 1;
            }
            let mut bins = [(0.0f64, 0usize); 6];
            for (i, p) in j.foam.sites.iter().enumerate() {
                if !j.inside[i] || p.z() < 0.5 {
                    continue;
                }
                let r2 = 1.0 - p.x() * p.x() - p.y() * p.y();
                let truth = r2.max(0.0).sqrt() - p.z();
                let b = ((truth / 0.02) as usize).min(5);
                bins[b].0 += j.path_to(i as u32, *p, light.position).0 - truth;
                bins[b].1 += 1;
            }
            let mut shown = 0;
            for (i, p) in j.foam.sites.iter().enumerate() {
                if !j.inside[i] || p.z() < 0.5 || shown >= 4 {
                    continue;
                }
                let truth = (1.0 - p.x() * p.x() - p.y() * p.y()).max(0.0).sqrt() - p.z();
                if truth > 0.01 {
                    continue;
                }
                let got = j.path_to(i as u32, *p, light.position).0;
                if got - truth < 0.01 {
                    continue;
                }
                shown += 1;
                println!("cell {i}: truth {truth:.4} walk {got:.4}");
                let d = (light.position - *p).normalize();
                let (mut c, mut t) = (i as u32, 0.0);
                for _ in 0..8 {
                    let Some((te, nc)) = j.foam.exit(c, *p, d, t) else {
                        break;
                    };
                    let e = j.foam.edge_index(c, nc).unwrap();
                    let w = j.wall_of_edge[e];
                    let info = if w != u32::MAX {
                        let ww = &j.walls[w as usize];
                        let n = j.smooth_normal(w);
                        let est = te + (ww.surface - (*p + d * te)).dot(n) / d.dot(n);
                        format!("wall est t {est:.4} (|surface| {:.4})", ww.surface.length())
                    } else {
                        String::new()
                    };
                    println!(
                        "  {} -> {} t {te:.4} r {:.4} {info}",
                        j.inside[c as usize],
                        j.inside[nc as usize],
                        (*p + d * te).length()
                    );
                    t = te;
                    c = nc;
                }
            }
            println!(
                "walk bias by depth (0.02 bins): {:?}",
                bins.iter()
                    .map(|b| (b.0 / b.1.max(1) as f64 * 1e4).round() / 1e4)
                    .collect::<Vec<_>>()
            );
            println!(
                "near-surface cells {n}: len bias {:.4} (walk alone {:.4}), mean |err| {:.4}",
                bias / n as f64,
                rawb / n as f64,
                abs / n as f64
            );
        }
        {
            let sys = &ls.systems[0];
            let q = j.diffusion_source(sys, &ls, 0);
            let total: f64 = q.iter().sum();
            let a = threers_foam::jade::optics::single_scatter_albedo(0.8);
            // Thick sphere, light at infinity with E = 1: power entering is
            // ∫ Ft(cos) cos dA over the lit hemisphere ≈ π R² · mean Ft.
            let mut ft = 0.0;
            for k in 0..1000 {
                let c = (k as f64 + 0.5) / 1000.0;
                ft += (1.0 - threers_foam::jade::optics::fresnel_dielectric(c, 1.4)) * 2.0 * c
                    / 1000.0;
            }
            let expect = a * std::f64::consts::PI * ft;
            print!("  source total / expected {:.3}  ", total / expect);
        }
        let start = j.foam.locate(cam.position, 0);
        let (mut ss, mut dd, mut n) = (0.0, 0.0, 0);
        for y in 4..12 {
            for x in 4..12 {
                let r = j.trace(
                    &ls,
                    start,
                    cam.position,
                    cam.ray(x as f64 + 0.5, y as f64 + 0.5),
                    1e30,
                );
                if r.hit {
                    ss += r.single[0];
                    dd += r.diffusion[0];
                    n += 1;
                }
            }
        }
        let (ss, dd) = (ss / n as f64, dd / n as f64);
        // E = 1 at normal incidence; Lambertian radiance of albedo ρ is ρ/π.
        println!(
            "σt {st:5}: π·L single {:.3}  diffusion {:.3}  total {:.3}  (base 0.8, σt·cell {:.2})",
            ss * std::f64::consts::PI,
            dd * std::f64::consts::PI,
            (ss + dd) * std::f64::consts::PI,
            st * j.mean_wall_size()
        );
    }
}
