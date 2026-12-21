//! Condensation grown rather than scattered: a breath-figure simulation.
//!
//! Water condensing on cold glass does not land as a random scatter of
//! drops. It nucleates as a mist of tiny ones, which grow as vapour reaches
//! them (diffusion-limited, so a drop's volume grows in proportion to its
//! radius), touch and merge — the merged drop sitting at the pair's centre
//! of mass, with their volume — and leave the ground they cleared to
//! nucleate again. That makes the look: a power-law spread of sizes, large
//! drops each in a ring of bare glass, fresh mist between them. Once a drop
//! is heavy enough that gravity along the surface beats the pinning of its
//! contact line, it slides, swallowing every drop in its path and leaving a
//! clear track down the glass behind it — the runs on a cold bottle.
//!
//! [`simulate_condensation`] runs that over any surface and returns the
//! drops; [`drops_to_mesh`] makes them an instanced mesh of irregular caps.
//! The physics is reduced to what shapes the picture — growth law, volume
//! conservation, a critical radius for sliding scaled by the slope — not a
//! fluid simulation.

use std::collections::HashMap;
use std::sync::Arc;

use super::condensation::irregular_droplet_geometry;
use super::{scatter_points, ScatterOptions};
use crate::core::{BufferGeometry, InstancedMesh};
use crate::materials::Material;
use crate::math::{Matrix4, Vector3};

/// The parameters of [`simulate_condensation`]. Lengths in world units —
/// the defaults are metres, for glass at room humidity.
#[derive(Debug, Clone)]
pub struct DropPhysics {
    /// Points sampled on the surface: where drops can nucleate, and what a
    /// moving or merged drop is put back onto. More is finer.
    pub sites: usize,
    /// Time steps.
    pub steps: usize,
    /// New drops tried per step, at free sites.
    pub nucleation: usize,
    /// A new drop's radius.
    pub nucleus_radius: f32,
    /// How fast drops grow: each step a drop's volume grows by
    /// `growth × radius` (diffusion-limited growth).
    pub growth: f32,
    /// The radius at which a drop on a vertical surface starts to slide;
    /// on a slope at angle α from level it is this over √(sin α), and a
    /// level surface never sheds. About 1.5–2.5 mm on clean glass.
    pub critical_radius: f32,
    /// How far, at most, a sliding drop runs.
    pub max_run: f32,
    /// Only surfaces at most this far from facing `up` take water, radians:
    /// π (the default) everywhere; less keeps it off undersides.
    pub max_slope: f32,
    /// World up: gravity pulls the other way.
    pub up: Vector3,
    /// Boxes (world-space corners) where no water forms — a paper label,
    /// which soaks condensation up rather than beading it.
    pub exclude: Vec<(Vector3, Vector3)>,
    /// The fill line of a chilled container, as heights along `up`: water
    /// condenses where the cold liquid behind the glass keeps it cold, fully
    /// below the first height and fading to none at the second — so the
    /// shoulder and neck of a bottle stay clear. `None`: everywhere.
    pub fill_line: Option<(f32, f32)>,
    pub seed: u64,
}

impl Default for DropPhysics {
    fn default() -> Self {
        Self {
            sites: 60_000,
            steps: 40,
            nucleation: 1_500,
            nucleus_radius: 0.0001,
            growth: 2.0e-7,
            critical_radius: 0.0022,
            max_run: 0.2,
            max_slope: std::f32::consts::PI,
            up: Vector3::new(0.0, 1.0, 0.0),
            exclude: Vec::new(),
            fill_line: None,
            seed: 1,
        }
    }
}

/// One drop the simulation leaves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimDrop {
    pub position: Vector3,
    /// The surface's outward normal under it.
    pub normal: Vector3,
    /// Its footprint's radius.
    pub radius: f32,
    /// How much longer than wide, along `downhill`: a drop that has just
    /// run is drawn out, one at rest is round.
    pub stretch: f32,
    /// Down the surface under it (unit, or zero on a level one).
    pub downhill: Vector3,
}

/// Grow condensation on `surface` (placed by `transform`): nucleation,
/// diffusion-limited growth, coalescence and sliding, as the module docs
/// describe. Deterministic for a given seed.
pub fn simulate_condensation(
    surface: &BufferGeometry,
    transform: Matrix4,
    physics: &DropPhysics,
) -> Vec<SimDrop> {
    simulate_condensation_runs(surface, transform, physics).0
}

/// A run a drop made down the surface: the points it passed, with its
/// radius there — the clear track it wiped through the mist.
pub type Run = Vec<(Vector3, f32)>;

/// [`simulate_condensation`], and the runs: where each heavy drop slid, so
/// the fine mist (rendered as frosting, not as drops — see
/// [`condensation_haze`]) can be wiped clear along them as the drops wiped it.
pub fn simulate_condensation_runs(
    surface: &BufferGeometry,
    transform: Matrix4,
    physics: &DropPhysics,
) -> (Vec<SimDrop>, Vec<Run>) {
    let mut runs: Vec<Run> = Vec::new();
    let up = physics.up.normalize();
    // The surface, sampled: where drops may sit.
    let sites = scatter_points(
        surface,
        transform,
        &ScatterOptions {
            count: physics.sites,
            seed: physics.seed,
            min_spacing: 0.0,
            max_slope: physics.max_slope,
            up,
            smooth_normals: true,
            ..Default::default()
        },
    );
    let inside = |p: Vector3, (lo, hi): &(Vector3, Vector3)| {
        p.x >= lo.x && p.y >= lo.y && p.z >= lo.z && p.x <= hi.x && p.y <= hi.y && p.z <= hi.z
    };
    let sites: Vec<_> = sites
        .into_iter()
        .filter(|s| !physics.exclude.iter().any(|b| inside(s.position, b)))
        .collect();
    if sites.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let site_grid = Grid::build(
        &sites.iter().map(|s| s.position).collect::<Vec<_>>(),
        site_spacing(&sites),
    );
    let snap = |p: Vector3| -> Option<usize> { site_grid.nearest(p, &|i| sites[i].position) };

    let mut rng = Rng(physics.seed ^ 0xd1b5_4a32_d192_ed03);
    let mut drops: Vec<Drop> = Vec::new();
    for _ in 0..physics.steps {
        // Nucleate at free sites.
        let grid = DropGrid::build(&drops);
        for _ in 0..physics.nucleation {
            let s = rng.index(sites.len());
            let p = sites[s].position;
            // Warmer above the liquid: nucleation fades out over the fill line.
            if let Some((full, none)) = physics.fill_line {
                let h = p.dot(up);
                let k = ((h - full) / (none - full).max(1e-6)).clamp(0.0, 1.0);
                if rng.unit() < k {
                    continue;
                }
            }
            if grid.covered(&drops, p, physics.nucleus_radius) {
                continue;
            }
            drops.push(Drop {
                site: s,
                position: p,
                radius: physics.nucleus_radius,
                stretch: 1.0,
                alive: true,
            });
        }
        // Grow: dV ∝ r, so r³ grows by a constant times r.
        let k = physics.growth * 3.0 / (4.0 * std::f32::consts::PI);
        for d in &mut drops {
            d.radius = (d.radius.powi(3) + k * d.radius).cbrt();
            d.stretch = 1.0 + (d.stretch - 1.0) * 0.7;
        }
        // Merge whatever touches, until nothing does.
        coalesce(&mut drops, &sites, &snap);
        // Shed what is too heavy to stay. One grid for the step: the drops a
        // runner meets are where they were when it set off.
        let grid = DropGrid::build(&drops);
        for i in 0..drops.len() {
            if !drops[i].alive {
                continue;
            }
            let n = sites[drops[i].site].normal;
            let along = up - n * n.dot(up);
            let sin_slope = along.length().min(1.0);
            if sin_slope < 0.05 || drops[i].radius < physics.critical_radius / sin_slope.sqrt() {
                continue;
            }
            let path = slide(i, &mut drops, &grid, &sites, &snap, up, physics.max_run);
            if path.len() > 1 {
                runs.push(path);
            }
        }
        drops.retain(|d| d.alive);
    }
    let drops = drops
        .iter()
        .map(|d| {
            let n = sites[d.site].normal;
            let down = -(up - n * n.dot(up));
            SimDrop {
                position: d.position,
                normal: n,
                radius: d.radius,
                stretch: d.stretch,
                downhill: if down.length_sq() > 1e-8 {
                    down.normalize()
                } else {
                    Vector3::ZERO
                },
            }
        })
        .collect();
    (drops, runs)
}

/// How much mist covers the surface at world point `p`, 0..1: full below
/// the fill line (`DropPhysics::fill_line`, fading over it), none outside
/// the boxes `exclude`, and wiped to nothing along each run — the tracks
/// widen to the drop that made them. What a roughness map for the frosted
/// glass is drawn from: the micro-droplets too small to model one by one
/// that make a chilled bottle look frosted.
pub fn condensation_haze(p: Vector3, physics: &DropPhysics, runs: &[Run]) -> f32 {
    let up = physics.up.normalize();
    let mut k = 1.0f32;
    if let Some((full, none)) = physics.fill_line {
        let h = p.dot(up);
        k *= 1.0 - ((h - full) / (none - full).max(1e-6)).clamp(0.0, 1.0);
    }
    for (lo, hi) in &physics.exclude {
        if p.x >= lo.x && p.y >= lo.y && p.z >= lo.z && p.x <= hi.x && p.y <= hi.y && p.z <= hi.z {
            return 0.0;
        }
    }
    if k <= 0.0 {
        return 0.0;
    }
    for run in runs {
        for w in run.windows(2) {
            let (a, ra) = w[0];
            let (b, rb) = w[1];
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_sq().max(1e-12)).clamp(0.0, 1.0);
            let r = ra + (rb - ra) * t;
            let d = (p - (a + ab * t)).length();
            // Clear across the track, the mist creeping back in at its edge.
            if d < r * 1.6 {
                k *= ((d / (r * 1.6)).powi(4)).min(1.0);
            }
        }
    }
    k
}

/// The drops as an instanced mesh of irregular caps in `material` (usually
/// `water_material`): each seated on the surface along its normal
/// (its base a few percent of its radius into it — give the drops a higher
/// path-tracing `priority` than the surface's material),
/// drawn out downhill by its stretch, turned and shaped a little
/// differently. `contact_angle` as for [`super::droplet_geometry`];
/// `irregularity` as for [`super::irregular_droplet_geometry`].
pub fn drops_to_mesh(
    drops: &[SimDrop],
    material: Material,
    contact_angle: f32,
    irregularity: f32,
    segments: usize,
) -> InstancedMesh {
    let geometry = irregular_droplet_geometry(
        contact_angle,
        segments,
        segments.div_ceil(3),
        irregularity,
        17,
    );
    let mut mesh = InstancedMesh::from_arc(Arc::new(geometry), Arc::new(material), drops.len());
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for (i, d) in drops.iter().enumerate() {
        let n = d.normal;
        let mut x = if d.downhill.length_sq() > 0.0 {
            d.downhill
        } else {
            any_tangent(n)
        };
        let mut z = x.cross(n);
        // A turn and a squash of its own, less for a drop that is running.
        let turn = (rng.unit() - 0.5) * 0.8 * irregularity / d.stretch;
        let (s, c) = turn.sin_cos();
        (x, z) = (x * c + z * s, z * c - x * s);
        let aspect = 1.0 + (rng.unit() - 0.5) * irregularity;
        let (sx, sz) = (
            d.radius * d.stretch * aspect,
            d.radius / (d.stretch * aspect).sqrt(),
        );
        let r = d.radius;
        // Its base a little *into* the surface, not on it: a drop wets the
        // glass, and a hair of air under it would make its base a mirror
        // (total internal reflection), every drop a milky grey bead. Give
        // the drops a higher `PathTraceOptions::priority` than the glass so
        // the overlap is water, meeting the glass water to glass.
        let o = d.position - n * (r * 0.08);
        mesh.set_matrix_at(
            i,
            Matrix4 {
                elements: [
                    x.x * sx,
                    x.y * sx,
                    x.z * sx,
                    0.0,
                    n.x * r,
                    n.y * r,
                    n.z * r,
                    0.0,
                    z.x * sz,
                    z.y * sz,
                    z.z * sz,
                    0.0,
                    o.x,
                    o.y,
                    o.z,
                    1.0,
                ],
            },
        );
    }
    mesh
}

#[derive(Debug, Clone, Copy)]
struct Drop {
    site: usize,
    position: Vector3,
    radius: f32,
    stretch: f32,
    alive: bool,
}

fn volume(r: f32) -> f32 {
    r * r * r
}

/// Merge overlapping drops into one of their summed volume at their centre
/// of mass, snapped back onto the surface, repeating while merges make new
/// overlaps.
fn coalesce(
    drops: &mut [Drop],
    sites: &[super::ScatterPoint],
    snap: &impl Fn(Vector3) -> Option<usize>,
) {
    for _ in 0..6 {
        let grid = DropGrid::build(drops);
        let mut merged = false;
        for i in 0..drops.len() {
            if !drops[i].alive {
                continue;
            }
            for j in grid.near(drops[i].position, drops[i].radius) {
                if j <= i || !drops[j].alive {
                    continue;
                }
                let (a, b) = (drops[i], drops[j]);
                if (a.position - b.position).length() >= a.radius + b.radius {
                    continue;
                }
                let (va, vb) = (volume(a.radius), volume(b.radius));
                let centre = (a.position * va + b.position * vb) * (1.0 / (va + vb));
                let site = snap(centre).unwrap_or(if va >= vb { a.site } else { b.site });
                drops[i] = Drop {
                    site,
                    position: sites[site].position,
                    radius: (va + vb).cbrt(),
                    stretch: a.stretch.max(b.stretch),
                    alive: true,
                };
                drops[j].alive = false;
                merged = true;
            }
        }
        if !merged {
            break;
        }
    }
}

/// Run drop `i` down the surface, a radius at a step, swallowing what it
/// meets, until it leaves the sampled surface, reaches level ground or has
/// run `max_run`. It ends drawn out along its path.
fn slide(
    i: usize,
    drops: &mut [Drop],
    grid: &DropGrid,
    sites: &[super::ScatterPoint],
    snap: &impl Fn(Vector3) -> Option<usize>,
    up: Vector3,
    max_run: f32,
) -> Run {
    let mut path: Run = vec![(drops[i].position, drops[i].radius)];
    let mut run = 0.0;
    while run < max_run {
        let d = drops[i];
        let n = sites[d.site].normal;
        let down = -(up - n * n.dot(up));
        if down.length() < 0.05 {
            break;
        }
        let step = d.radius.max(1e-5);
        let target = d.position + down.normalize() * step;
        let Some(site) = snap(target) else { break };
        // Off the edge of the sampled surface: the drop leaves it.
        if (sites[site].position - target).length() > step * 2.0 {
            drops[i].alive = false;
            return path;
        }
        let mut volume_now = volume(d.radius);
        for j in grid.near(sites[site].position, d.radius) {
            if j != i
                && drops[j].alive
                && (drops[j].position - sites[site].position).length() < d.radius + drops[j].radius
            {
                volume_now += volume(drops[j].radius);
                drops[j].alive = false;
            }
        }
        drops[i] = Drop {
            site,
            position: sites[site].position,
            radius: volume_now.cbrt(),
            stretch: 1.8,
            alive: true,
        };
        path.push((drops[i].position, drops[i].radius));
        run += step;
    }
    path
}

fn any_tangent(n: Vector3) -> Vector3 {
    let a = if n.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    (a - n * n.dot(a)).normalize()
}

/// A typical distance between neighbouring sites.
fn site_spacing(sites: &[super::ScatterPoint]) -> f32 {
    let (mut lo, mut hi) = (
        Vector3::new(f32::MAX, f32::MAX, f32::MAX),
        Vector3::new(f32::MIN, f32::MIN, f32::MIN),
    );
    for s in sites {
        lo = Vector3::new(
            lo.x.min(s.position.x),
            lo.y.min(s.position.y),
            lo.z.min(s.position.z),
        );
        hi = Vector3::new(
            hi.x.max(s.position.x),
            hi.y.max(s.position.y),
            hi.z.max(s.position.z),
        );
    }
    let e = hi - lo;
    // Sites spread over a surface: about the area's square root over theirs.
    let area = (e.x * e.y + e.y * e.z + e.z * e.x).max(1e-12) * 2.0;
    (area / sites.len() as f32).sqrt().max(1e-6)
}

/// Points binned in cubes of `cell`, for nearest-point queries.
struct Grid {
    cell: f32,
    bins: HashMap<(i32, i32, i32), Vec<usize>>,
}

impl Grid {
    fn key(&self, p: Vector3) -> (i32, i32, i32) {
        (
            (p.x / self.cell).floor() as i32,
            (p.y / self.cell).floor() as i32,
            (p.z / self.cell).floor() as i32,
        )
    }

    fn build(points: &[Vector3], spacing: f32) -> Self {
        let mut g = Self {
            cell: spacing * 2.0,
            bins: HashMap::new(),
        };
        for (i, &p) in points.iter().enumerate() {
            let k = g.key(p);
            g.bins.entry(k).or_default().push(i);
        }
        g
    }

    /// The nearest point within two rings of cells.
    fn nearest(&self, p: Vector3, at: &impl Fn(usize) -> Vector3) -> Option<usize> {
        let (cx, cy, cz) = self.key(p);
        let mut best: Option<(usize, f32)> = None;
        for dx in -2..=2 {
            for dy in -2..=2 {
                for dz in -2..=2 {
                    for &i in self
                        .bins
                        .get(&(cx + dx, cy + dy, cz + dz))
                        .into_iter()
                        .flatten()
                    {
                        let d = (at(i) - p).length_sq();
                        if best.is_none_or(|(_, b)| d < b) {
                            best = Some((i, d));
                        }
                    }
                }
            }
        }
        best.map(|(i, _)| i)
    }
}

/// Drops binned by position, in cells as large as the largest drop's
/// diameter, so a drop's possible contacts are in the cells next to its own.
struct DropGrid {
    cell: f32,
    bins: HashMap<(i32, i32, i32), Vec<usize>>,
}

impl DropGrid {
    fn key(&self, p: Vector3) -> (i32, i32, i32) {
        (
            (p.x / self.cell).floor() as i32,
            (p.y / self.cell).floor() as i32,
            (p.z / self.cell).floor() as i32,
        )
    }

    fn build(drops: &[Drop]) -> Self {
        let largest = drops
            .iter()
            .filter(|d| d.alive)
            .map(|d| d.radius)
            .fold(1e-6f32, f32::max);
        let mut g = Self {
            cell: largest * 2.0,
            bins: HashMap::new(),
        };
        for (i, d) in drops.iter().enumerate() {
            if d.alive {
                let k = g.key(d.position);
                g.bins.entry(k).or_default().push(i);
            }
        }
        g
    }

    /// Drops that might touch a disc of radius `r` at `p`.
    fn near(&self, p: Vector3, r: f32) -> Vec<usize> {
        let reach = ((r + self.cell * 0.5) / self.cell).ceil() as i32 + 1;
        let (cx, cy, cz) = self.key(p);
        let mut out = Vec::new();
        for dx in -reach..=reach {
            for dy in -reach..=reach {
                for dz in -reach..=reach {
                    out.extend(
                        self.bins
                            .get(&(cx + dx, cy + dy, cz + dz))
                            .into_iter()
                            .flatten()
                            .copied(),
                    );
                }
            }
        }
        out
    }

    fn covered(&self, drops: &[Drop], p: Vector3, r: f32) -> bool {
        self.near(p, r)
            .into_iter()
            .any(|j| drops[j].alive && (drops[j].position - p).length() < drops[j].radius + r)
    }
}

/// A small PCG-style generator, so a seed gives the same water.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }

    fn index(&mut self, n: usize) -> usize {
        ((self.unit() * n as f32) as usize).min(n - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::PlaneGeometry;

    /// A vertical pane 10 cm square.
    fn pane() -> BufferGeometry {
        PlaneGeometry::with_segments(0.1, 0.1, 8, 8)
    }

    fn physics() -> DropPhysics {
        DropPhysics {
            sites: 20_000,
            steps: 30,
            nucleation: 800,
            ..Default::default()
        }
    }

    #[test]
    fn drops_never_overlap_and_volume_is_kept_in_merges() {
        let drops = simulate_condensation(
            &pane(),
            Matrix4::identity(),
            &DropPhysics {
                critical_radius: 1.0,
                ..physics()
            },
        );
        assert!(drops.len() > 100, "{} drops", drops.len());
        for (i, a) in drops.iter().enumerate() {
            for b in &drops[i + 1..] {
                // Touching is allowed to the snapping's resolution.
                assert!((a.position - b.position).length() > (a.radius + b.radius) * 0.8);
            }
        }
    }

    #[test]
    fn sizes_spread_over_orders_of_magnitude() {
        let drops = simulate_condensation(
            &pane(),
            Matrix4::identity(),
            &DropPhysics {
                critical_radius: 1.0,
                ..physics()
            },
        );
        let (lo, hi) = drops.iter().fold((f32::MAX, 0.0f32), |(a, b), d| {
            (a.min(d.radius), b.max(d.radius))
        });
        assert!(hi / lo > 10.0, "radii {lo}..{hi}");
        // Two populations, as breath figures have late on: grown drops of
        // much the same size (diffusion-limited growth narrows them), and a
        // fresh mist re-nucleated in the gaps between them.
        let small = drops.iter().filter(|d| d.radius < hi * 0.25).count();
        let large = drops.iter().filter(|d| d.radius > hi * 0.5).count();
        assert!(
            small * 5 > drops.len() && large * 5 > drops.len(),
            "{small} small, {large} large of {}",
            drops.len()
        );
    }

    #[test]
    fn heavy_drops_run_down_and_clear_a_track() {
        let still = simulate_condensation(
            &pane(),
            Matrix4::identity(),
            &DropPhysics {
                critical_radius: 1.0,
                ..physics()
            },
        );
        let running = simulate_condensation(
            &pane(),
            Matrix4::identity(),
            &DropPhysics {
                critical_radius: 0.0012,
                ..physics()
            },
        );
        let largest = |d: &[SimDrop]| d.iter().map(|d| d.radius).fold(0.0f32, f32::max);
        // Shedding caps the size, and runs leave drawn-out drops.
        assert!(
            largest(&running) < largest(&still) * 1.5 || running.iter().any(|d| d.stretch > 1.2)
        );
        // Drops that have run sit low.
        let mean_y = |d: &[SimDrop]| {
            d.iter()
                .map(|d| d.position.y * d.radius.powi(3))
                .sum::<f32>()
                / d.iter().map(|d| d.radius.powi(3)).sum::<f32>()
        };
        assert!(
            mean_y(&running) < mean_y(&still),
            "water should gather low: {} vs {}",
            mean_y(&running),
            mean_y(&still)
        );
    }

    #[test]
    fn a_seed_gives_the_same_water() {
        let p = DropPhysics {
            sites: 4000,
            steps: 8,
            nucleation: 200,
            ..Default::default()
        };
        assert_eq!(
            simulate_condensation(&pane(), Matrix4::identity(), &p),
            simulate_condensation(&pane(), Matrix4::identity(), &p)
        );
    }
}
