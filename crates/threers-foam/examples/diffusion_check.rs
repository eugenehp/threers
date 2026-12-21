//! The diffusion solve alone against the analytic sphere (uniform source,
//! Robin boundary), at extinctions up to many mean free paths per cell.
use threers_foam::jade::diffusion::{assemble, cell_coef};
use threers_foam::jade::{from_sdf, optics, sample_sites, Medium};
use threers_foam::V3;

fn main() {
    surface_source();
    let sdf = |p: V3| p.length() - 1.0;
    let sites = sample_sites(
        sdf,
        V3::splat(-1.3),
        V3::splat(1.3),
        15_000,
        40_000,
        0.08,
        4,
    );
    let mut j = from_sdf(
        sdf,
        &sites,
        Medium {
            sigma_t: [1.0; 3],
            g: 0.0,
            eta: 1.4,
        },
    );
    j.albedo_override = Some(vec![[0.99; 3]; j.foam.len()]);
    let a_bc = optics::diffuse_fresnel_a(1.4);
    for st in [10.0, 20.0, 40.0, 80.0] {
        j.medium.sigma_t = [st; 3];
        let sys = assemble(&j, 0);
        let q: Vec<f64> = sys
            .cells
            .iter()
            .map(|&c| j.geom.volume[c as usize])
            .collect();
        let (phi, _) = sys.solve(&q, 1e-10, 20000);
        let c = cell_coef(st, 0.99, 0.0);
        let k = (c.sigma_a / c.d).sqrt();
        let f = |r: f64| (k * r).sinh() / r;
        let df = |r: f64| (k * (k * r).cosh() * r - (k * r).sinh()) / (r * r);
        // Scaled to avoid overflow: divide numerator and denominator by sinh(k).
        let cc = 1.0 / (f(1.0) + 2.0 * a_bc * c.d * df(1.0));
        let phi_r = |r: f64| (1.0 - cc * f(r.max(1e-9))) / c.sigma_a;
        let analytic_flux = phi_r(1.0) / (2.0 * a_bc);
        // Numerical exitance: area-weighted g_w φ over walls.
        let (mut m, mut area) = (0.0, 0.0);
        for (w, wall) in j.walls.iter().enumerate() {
            let row = sys.row_of[wall.inner as usize] as usize;
            let ap = j.projected_area(w as u32);
            m += ap * sys.wall_g[w] * phi[row];
            area += ap;
        }
        println!(
            "σt {st:4}: exitance numeric {:.4e} analytic {:.4e} ratio {:.3}",
            m / area,
            analytic_flux,
            m / area / analytic_flux
        );
    }
}

/// A surface source: light entering head-on at the sphere's pole, its
/// unscattered part decaying as e^{−σ_t z}. Against the 1D half-space
/// solution with the same Robin boundary, at the pole.
#[allow(dead_code)]
pub fn surface_source() {
    let sdf = |p: V3| p.length() - 1.0;
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(40_000);
    let band: f64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.08);
    let sites = sample_sites(sdf, V3::splat(-1.3), V3::splat(1.3), 15_000, n, band, 4);
    println!("{n} surface sites in a ±{band} band");
    let mut j = from_sdf(
        sdf,
        &sites,
        Medium {
            sigma_t: [1.0; 3],
            g: 0.0,
            eta: 1.4,
        },
    );
    let a = 0.99;
    j.albedo_override = Some(vec![[a; 3]; j.foam.len()]);
    let a_bc = optics::diffuse_fresnel_a(1.4);
    for st in [10.0, 20.0, 40.0, 80.0] {
        j.medium.sigma_t = [st; 3];
        let sys = assemble(&j, 0);
        let c = cell_coef(st, a, 0.0);
        // Source: σ'_s ∫_cell e^{−σ_t len}, len the true chord to the light
        // above, cell as a prism along z (as the renderer does).
        let q: Vec<f64> = sys
            .cells
            .iter()
            .map(|&cell| {
                let p = j.foam.sites[cell as usize];
                let l0 = (1.0 - p.x() * p.x() - p.y() * p.y()).max(0.0).sqrt() - p.z();
                let (mut umin, mut umax) = (0.0f64, 0.0f64);
                for &t in j.foam.cell_corner_ids(cell) {
                    let u = -(j.foam.corners[t as usize] - p).z();
                    umin = umin.min(u);
                    umax = umax.max(u);
                }
                let (la, lb) = ((l0 + umin).max(0.0), (l0 + umax).max(0.0));
                let v = j.geom.volume[cell as usize];
                let x = st * (umax - umin);
                let s = if x < 1e-9 {
                    (-st * l0.max(0.0)).exp()
                } else {
                    ((-st * la).exp() - (-st * lb).exp()) / x
                };
                c.sigma_s_reduced * v * s
            })
            .collect();
        let (phi, _) = sys.solve(&q, 1e-10, 20000);
        let (mut m, mut area) = (0.0, 0.0);
        for (w, wall) in j.walls.iter().enumerate() {
            if wall.centroid.z() < 0.0 || wall.centroid.x().hypot(wall.centroid.y()) > 0.15 {
                continue;
            }
            let row = sys.row_of[wall.inner as usize] as usize;
            let ap = j.projected_area(w as u32);
            m += ap * sys.wall_g[w] * phi[row];
            area += ap;
        }
        // 1D: −D φ'' + σ_a φ = σ'_s e^{−σ_t z}, φ(0) − 2AD φ'(0) = 0.
        let k = (c.sigma_a / c.d).sqrt();
        let cc = c.sigma_s_reduced / (c.sigma_a - c.d * st * st);
        let b = -cc * (1.0 + 2.0 * a_bc * c.d * st) / (1.0 + 2.0 * a_bc * c.d * k);
        let j0 = (cc + b) / (2.0 * a_bc);
        let src: f64 = q.iter().sum();
        let absorbed: f64 = sys
            .cells
            .iter()
            .enumerate()
            .map(|(r, &cell)| c.sigma_a * j.geom.volume[cell as usize] * phi[r])
            .sum();
        let out: f64 = (0..j.walls.len())
            .map(|w| {
                j.projected_area(w as u32)
                    * sys.wall_g[w]
                    * phi[sys.row_of[j.walls[w].inner as usize] as usize]
            })
            .sum();
        // Spread: exitance-weighted mean distance of exitance from the pole.
        let (mut sw, mut sd) = (0.0, 0.0);
        for (w, wall) in j.walls.iter().enumerate() {
            let e = j.projected_area(w as u32)
                * sys.wall_g[w]
                * phi[sys.row_of[wall.inner as usize] as usize];
            sw += e;
            sd += e * wall
                .centroid
                .x()
                .hypot(wall.centroid.y())
                .min(if wall.centroid.z() > 0.0 { 1.0 } else { 2.0 });
        }
        println!("surface source σt {st:4}: exitance numeric {:.4} analytic {:.4} ratio {:.3} | out {:.3} absorbed {:.3} of source, mean spread {:.3} (L {:.3})", m / area, j0, m / area / j0, out / src, absorbed / src, sd / sw, 1.0 / k);
    }
}
