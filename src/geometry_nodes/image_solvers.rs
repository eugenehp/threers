//! Solvers and generators on images, as Houdini's Copernicus has them:
//! things that *evolve* a picture rather than filter it.
//!
//! * [`reaction_diffusion`] — Turing patterns: spots, stripes, mazes and
//!   coral grown by two chemicals that feed on and kill each other
//!   (Gray–Scott);
//! * [`ripple`] — waves spreading over a height image;
//! * [`fluid`] — an incompressible 2D fluid that carries a dye: ink in
//!   water, marbling, smoke seen from above;
//! * [`strata`] and [`clip`] — a height image cut into rock layers, or held
//!   between two heights;
//! * [`weave`] and [`knit`] — cloth, as a height with an id and a UV for
//!   every thread or stitch.
//!
//! Each solver takes its state as an image and gives the state some steps
//! on, so a Simulation zone that keeps the image runs it over time, and a
//! single node with many steps grows a still. Like every image here they
//! are square tiles that wrap: what leaves one edge comes in at the other,
//! and the results tile.

use super::field::hash01;
use crate::compositing::Plate;

/// One channel of a plate, as a grid.
fn channel(p: &Plate, c: usize) -> Vec<f32> {
    p.rgba.chunks(4).map(|px| px[c]).collect()
}

fn plate(w: usize, h: usize, f: impl Fn(usize) -> [f32; 4]) -> Plate {
    let mut p = Plate::new(w as u32, h as u32);
    for (i, px) in p.rgba.chunks_mut(4).enumerate() {
        px.copy_from_slice(&f(i));
    }
    p
}

/// The neighbours of each row or column, wrapping.
fn around(n: usize) -> Vec<(usize, usize)> {
    (0..n).map(|i| ((i + n - 1) % n, (i + 1) % n)).collect()
}

/// Feed and kill rates that grow a named pattern.
pub fn turing_preset(name: &str) -> Option<(f32, f32)> {
    Some(match name {
        "Coral" => (0.0545, 0.062),
        "Spots" => (0.030, 0.062),
        "Maze" => (0.029, 0.057),
        "Mitosis" => (0.0367, 0.0649),
        "Stripes" => (0.040, 0.060),
        "Waves" => (0.014, 0.045),
        _ => return None,
    })
}

/// A state to grow a pattern from: the first chemical everywhere (red 1),
/// the second (green) in `count` small random squares.
pub fn turing_seed(n: u32, count: u32, seed: u32) -> Plate {
    let n = n.clamp(1, super::image::MAX_SIZE) as usize;
    let mut b = vec![0.0f32; n * n];
    let side = (n / 24).max(1);
    for k in 0..count {
        let x0 = (hash01(k, seed, 0) * n as f32) as usize;
        let y0 = (hash01(k, seed, 1) * n as f32) as usize;
        for dy in 0..side {
            for dx in 0..side {
                b[((y0 + dy) % n) * n + (x0 + dx) % n] = 1.0;
            }
        }
    }
    plate(n, n, |i| [1.0, b[i], 0.0, 1.0])
}

/// Reaction–diffusion (Gray–Scott), `steps` on: red is the chemical that
/// is fed at `feed`, green the one that eats it and dies at `kill`; each
/// spreads (`diffusion` scales both: under 1 makes finer patterns). The
/// green channel is the pattern.
pub fn reaction_diffusion(
    state: &Plate,
    feed: f32,
    kill: f32,
    diffusion: f32,
    steps: u32,
) -> Plate {
    let (w, h) = (state.width as usize, state.height as usize);
    if w == 0 || h == 0 {
        return state.clone();
    }
    let (mut a, mut b) = (channel(state, 0), channel(state, 1));
    let (mut a2, mut b2) = (a.clone(), b.clone());
    let (xs, ys) = (around(w), around(h));
    let d = diffusion.clamp(0.0, 1.0);
    let (da, db) = (1.0 * d, 0.5 * d);
    for _ in 0..steps {
        for y in 0..h {
            let (up, down) = ys[y];
            for x in 0..w {
                let (left, right) = xs[x];
                // Adjacent cells a fifth each, diagonals a twentieth.
                let lap = |g: &[f32]| {
                    0.2 * (g[y * w + left] + g[y * w + right] + g[up * w + x] + g[down * w + x])
                        + 0.05
                            * (g[up * w + left]
                                + g[up * w + right]
                                + g[down * w + left]
                                + g[down * w + right])
                        - g[y * w + x]
                };
                let i = y * w + x;
                let (p, q) = (a[i], b[i]);
                let eaten = p * q * q;
                a2[i] = (p + da * lap(&a) - eaten + feed * (1.0 - p)).clamp(0.0, 1.0);
                b2[i] = (q + db * lap(&b) + eaten - (kill + feed) * q).clamp(0.0, 1.0);
            }
        }
        std::mem::swap(&mut a, &mut a2);
        std::mem::swap(&mut b, &mut b2);
    }
    plate(w, h, |i| [a[i], b[i], 0.0, 1.0])
}

/// A ripple solver, `steps` on: red is the height of the water, green how
/// fast it is rising. Waves travel `speed` pixels a step (at most 0.7: it
/// is held there) and lose the share `damping` of their motion each step.
/// `drops`, where given, is added to the height before each step: rain, a
/// finger, a wake.
pub fn ripple(state: &Plate, drops: Option<&Plate>, speed: f32, damping: f32, steps: u32) -> Plate {
    let (w, h) = (state.width as usize, state.height as usize);
    if w == 0 || h == 0 {
        return state.clone();
    }
    let (mut height, mut rise) = (channel(state, 0), channel(state, 1));
    let drops = drops
        .filter(|d| d.width == state.width && d.height == state.height)
        .map(|d| channel(d, 0));
    let (xs, ys) = (around(w), around(h));
    let c2 = speed.clamp(0.0, 0.7).powi(2);
    let keep = 1.0 - damping.clamp(0.0, 1.0);
    for _ in 0..steps {
        if let Some(d) = &drops {
            for (x, d) in height.iter_mut().zip(d) {
                *x += d;
            }
        }
        for y in 0..h {
            let (up, down) = ys[y];
            for x in 0..w {
                let (left, right) = xs[x];
                let i = y * w + x;
                let lap = height[y * w + left]
                    + height[y * w + right]
                    + height[up * w + x]
                    + height[down * w + x]
                    - 4.0 * height[i];
                rise[i] = (rise[i] + c2 * lap) * keep;
            }
        }
        for (x, r) in height.iter_mut().zip(&rise) {
            *x += r;
        }
    }
    plate(w, h, |i| [height[i], rise[i], 0.0, 1.0])
}

/// What moves a [`fluid`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidSettings {
    /// Seconds a step.
    pub dt: f32,
    /// How much swirl is put back each step: what the solver's own
    /// smoothing takes out of small eddies.
    pub vorticity: f32,
    /// The share of the velocity, and of the dye, lost each second.
    pub drag: f32,
    pub fade: f32,
    /// Rounds of the pressure solve: more holds the fluid's volume better.
    pub iterations: u32,
}

impl Default for FluidSettings {
    fn default() -> Self {
        FluidSettings {
            dt: 1.0 / 24.0,
            vorticity: 0.0,
            drag: 0.0,
            fade: 0.0,
            iterations: 40,
        }
    }
}

/// `grid` carried back along the velocity for `dt`: each cell takes what
/// was upstream of it, bilinear, wrapping. Velocities are in widths of the
/// image a second, `v` up.
fn advect(grid: &[f32], u: &[f32], v: &[f32], w: usize, h: usize, dt: f32) -> Vec<f32> {
    let mut out = vec![0.0; grid.len()];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            // Rows run down, v runs up.
            let sx = x as f32 - u[i] * dt * w as f32;
            let sy = y as f32 + v[i] * dt * h as f32;
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (
                (x0 as i64).rem_euclid(w as i64) as usize,
                (y0 as i64).rem_euclid(h as i64) as usize,
            );
            let (x1, y1) = ((x0 + 1) % w, (y0 + 1) % h);
            out[i] = (grid[y0 * w + x0] * (1.0 - fx) + grid[y0 * w + x1] * fx) * (1.0 - fy)
                + (grid[y1 * w + x0] * (1.0 - fx) + grid[y1 * w + x1] * fx) * fy;
        }
    }
    out
}

/// How fast the fluid is leaving each cell, velocities in cells a second.
fn divergence(u: &[f32], v: &[f32], w: usize, h: usize) -> Vec<f32> {
    let (xs, ys) = (around(w), around(h));
    let mut out = vec![0.0; u.len()];
    for y in 0..h {
        let (up, down) = ys[y];
        for x in 0..w {
            let (left, right) = xs[x];
            // v is up: the row above is further along it.
            out[y * w + x] =
                0.5 * ((u[y * w + right] - u[y * w + left]) + (v[up * w + x] - v[down * w + x]));
        }
    }
    out
}

/// The part of a velocity that neither gathers nor spreads: the rest is
/// taken out as the slope of a pressure.
fn project(u: &mut [f32], v: &mut [f32], w: usize, h: usize, iterations: u32) {
    let (xs, ys) = (around(w), around(h));
    let div = divergence(u, v, w, h);
    let mut p = vec![0.0f32; div.len()];
    let mut next = p.clone();
    for _ in 0..iterations {
        for y in 0..h {
            let (up, down) = ys[y];
            for x in 0..w {
                let (left, right) = xs[x];
                // Cells two apart, as the divergence's own differences are.
                let (l2, r2) = (xs[left].0, xs[right].1);
                let (u2, d2) = (ys[up].0, ys[down].1);
                next[y * w + x] = (p[y * w + l2] + p[y * w + r2] + p[u2 * w + x] + p[d2 * w + x]
                    - 4.0 * div[y * w + x])
                    * 0.25;
            }
        }
        std::mem::swap(&mut p, &mut next);
    }
    for y in 0..h {
        let (up, down) = ys[y];
        for x in 0..w {
            let (left, right) = xs[x];
            u[y * w + x] -= 0.5 * (p[y * w + right] - p[y * w + left]);
            v[y * w + x] -= 0.5 * (p[up * w + x] - p[down * w + x]);
        }
    }
}

/// An incompressible fluid, `steps` on: `velocity` (red to the right,
/// green up, in widths of the image a second) carries itself and `dye`
/// along, and is kept from gathering or spreading. `force`, where given,
/// is added to the velocity each second it acts. The dye and the velocity
/// come back.
pub fn fluid(
    dye: &Plate,
    velocity: &Plate,
    force: Option<&Plate>,
    settings: &FluidSettings,
    steps: u32,
) -> (Plate, Plate) {
    let (w, h) = (velocity.width as usize, velocity.height as usize);
    if w == 0 || h == 0 || dye.width != velocity.width || dye.height != velocity.height {
        return (dye.clone(), velocity.clone());
    }
    let dt = settings.dt.max(0.0);
    let (mut u, mut v) = (channel(velocity, 0), channel(velocity, 1));
    let mut ink: Vec<Vec<f32>> = (0..4).map(|c| channel(dye, c)).collect();
    let force = force
        .filter(|f| f.width == velocity.width && f.height == velocity.height)
        .map(|f| (channel(f, 0), channel(f, 1)));
    let (xs, ys) = (around(w), around(h));
    // The solve is in cells a step; the plates in widths a second.
    let (to_cells, to_widths) = (dt * w as f32, 1.0 / (dt * w as f32).max(1e-20));
    for _ in 0..steps {
        if let Some((fu, fv)) = &force {
            for i in 0..u.len() {
                u[i] += fu[i] * dt;
                v[i] += fv[i] * dt;
            }
        }
        if settings.vorticity > 0.0 {
            // Curl, and a push round each eddy toward where it is strongest.
            let mut curl = vec![0.0f32; u.len()];
            for y in 0..h {
                let (up, down) = ys[y];
                for x in 0..w {
                    let (left, right) = xs[x];
                    curl[y * w + x] = 0.5
                        * ((v[y * w + right] - v[y * w + left])
                            - (u[up * w + x] - u[down * w + x]))
                        * w as f32;
                }
            }
            for y in 0..h {
                let (up, down) = ys[y];
                for x in 0..w {
                    let (left, right) = xs[x];
                    let gx = 0.5 * (curl[y * w + right].abs() - curl[y * w + left].abs());
                    let gy = 0.5 * (curl[up * w + x].abs() - curl[down * w + x].abs());
                    let len = (gx * gx + gy * gy).sqrt();
                    if len > 1e-12 {
                        let c = curl[y * w + x] * settings.vorticity * dt / w as f32;
                        u[y * w + x] += gy / len * c;
                        v[y * w + x] -= gx / len * c;
                    }
                }
            }
        }
        let (nu, nv) = (advect(&u, &u, &v, w, h, dt), advect(&v, &u, &v, w, h, dt));
        (u, v) = (nu, nv);
        let keep = (1.0 - settings.drag.clamp(0.0, 1.0)).powf(dt);
        for i in 0..u.len() {
            u[i] *= keep * to_cells;
            v[i] *= keep * to_cells * (h as f32 / w as f32);
        }
        project(&mut u, &mut v, w, h, settings.iterations);
        for i in 0..u.len() {
            u[i] *= to_widths;
            v[i] *= to_widths * (w as f32 / h as f32);
        }
        let stay = (1.0 - settings.fade.clamp(0.0, 1.0)).powf(dt);
        for c in &mut ink {
            *c = advect(c, &u, &v, w, h, dt);
            if stay != 1.0 {
                c.iter_mut().for_each(|x| *x *= stay);
            }
        }
    }
    (
        plate(w, h, |i| [ink[0][i], ink[1][i], ink[2][i], ink[3][i]]),
        plate(w, h, |i| [u[i], v[i], 0.0, 1.0]),
    )
}

/// How much a velocity image gathers or spreads at its worst, in cells a
/// second a cell: 0 for a fluid that keeps its volume.
pub fn max_divergence(velocity: &Plate) -> f32 {
    let (w, h) = (velocity.width as usize, velocity.height as usize);
    if w == 0 || h == 0 {
        return 0.0;
    }
    let u: Vec<f32> = channel(velocity, 0).iter().map(|x| x * w as f32).collect();
    let v: Vec<f32> = channel(velocity, 1).iter().map(|x| x * h as f32).collect();
    divergence(&u, &v, w, h)
        .iter()
        .fold(0.0, |m, d| m.max(d.abs()))
}

/// Strata: a height image cut into `layers` beds of rock. Each bed rises
/// over the share `sharpness` of its thickness as a cliff would and lies
/// nearly level for the rest; at 0 the height is unchanged. Heights keep
/// their order, and the top and bottom of every bed stay where they were.
pub fn strata(height: &Plate, layers: u32, sharpness: f32) -> Plate {
    let n = layers.max(1) as f32;
    let s = sharpness.clamp(0.0, 1.0);
    let mut out = height.clone();
    for px in out.rgba.chunks_mut(4) {
        let x = px[0] * n;
        let (bed, t) = (x.floor(), x - x.floor());
        // A steep start and a level finish, or the other way at the ends:
        // between t and a curve that gets there early.
        let early = 1.0 - (1.0 - t).powf(1.0 + 7.0 * s);
        let y = (bed + t + (early - t) * s) / n;
        px[..3].copy_from_slice(&[y; 3]);
    }
    out
}

/// A height image held between `low` and `high`, rounded into each over
/// `softness` (in height) instead of creased.
pub fn clip(height: &Plate, low: f32, high: f32, softness: f32) -> Plate {
    let (lo, hi) = (low.min(high), low.max(high));
    let k = softness.max(0.0).min((hi - lo) * 0.5);
    // A minimum and a maximum that blend within k of meeting.
    let smooth_max = |a: f32, b: f32| {
        if k <= 0.0 {
            return a.max(b);
        }
        let t = (0.5 + 0.5 * (a - b) / k).clamp(0.0, 1.0);
        b + (a - b) * t + k * t * (1.0 - t)
    };
    let mut out = height.clone();
    for px in out.rgba.chunks_mut(4) {
        let y = -smooth_max(-smooth_max(px[0], lo), -hi);
        px[..3].copy_from_slice(&[y.clamp(lo, hi); 3]);
    }
    out
}

/// A cloth generator's images.
pub struct Cloth {
    /// How high the surface stands, 0 in the gaps.
    pub height: Plate,
    /// Which thread or stitch each pixel is of, as a grey from 0 to 1 that
    /// is different for each (0 and black in the gaps).
    pub id: Plate,
    /// Where in its thread or stitch each pixel is: red along it, green
    /// across it, both 0 to 1.
    pub uv: Plate,
}

fn cloth(n: u32, f: impl Fn(f32, f32) -> (f32, f32, [f32; 2])) -> Cloth {
    let n = n.clamp(1, super::image::MAX_SIZE) as usize;
    let mut cells = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            cells.push(f(
                (x as f32 + 0.5) / n as f32,
                1.0 - (y as f32 + 0.5) / n as f32,
            ));
        }
    }
    Cloth {
        height: plate(n, n, |i| [cells[i].0, cells[i].0, cells[i].0, 1.0]),
        id: plate(n, n, |i| [cells[i].1, cells[i].1, cells[i].1, 1.0]),
        uv: plate(n, n, |i| [cells[i].2[0], cells[i].2[1], 0.0, 1.0]),
    }
}

/// A plain weave: `warp` threads up the image and `weft` threads across
/// it, each passing over one and under the next. `gap` is the share of a
/// thread's pitch left open beside it. Warp threads take the first ids.
pub fn weave(n: u32, warp: u32, weft: u32, gap: f32) -> Cloth {
    let (nu, nv) = (warp.max(1), weft.max(1));
    let width = 1.0 - gap.clamp(0.0, 0.95);
    let total = (nu + nv) as f32;
    cloth(n, |u, v| {
        let (x, y) = (u * nu as f32, v * nv as f32);
        let (i, j) = (x.floor() as u32 % nu, y.floor() as u32 % nv);
        // Across a thread: 0 at its middle, 1 at its edge.
        let (ax, ay) = (
            (x.fract() - 0.5).abs() * 2.0 / width,
            (y.fract() - 0.5).abs() * 2.0 / width,
        );
        let round = |a: f32| (1.0 - a * a).max(0.0).sqrt();
        // A thread is up where it goes over: the warp at even crossings.
        let warp_over = (i + j) % 2 == 0;
        let wave = |along: f32, over: bool| {
            let lift = 0.5 + 0.5 * (std::f32::consts::TAU * (along - 0.5)).cos();
            if over {
                0.5 + 0.5 * lift
            } else {
                0.5 - 0.5 * lift
            }
        };
        let warp_h = if ax < 1.0 {
            round(ax) * wave(y.fract(), warp_over)
        } else {
            -1.0
        };
        let weft_h = if ay < 1.0 {
            round(ay) * wave(x.fract(), !warp_over)
        } else {
            -1.0
        };
        if warp_h < 0.0 && weft_h < 0.0 {
            (0.0, 0.0, [0.0, 0.0])
        } else if warp_h >= weft_h {
            (warp_h, (i as f32 + 1.0) / total, [v, x.fract()])
        } else {
            (
                weft_h,
                (nu + j) as f32 / total + 1.0 / total,
                [u, y.fract()],
            )
        }
    })
}

/// A knit (stocking stitch): `columns` by `rows` stitches, each a V of two
/// strands `thickness` wide (a share of the stitch). Ids count stitches
/// along the rows.
pub fn knit(n: u32, columns: u32, rows: u32, thickness: f32) -> Cloth {
    let (nu, nv) = (columns.max(1), rows.max(1));
    let r = thickness.clamp(0.02, 0.5);
    let total = (nu * nv) as f32;
    // The two strands of a stitch, in its own square: down to the middle of
    // its foot from high on each side, and on into the row above.
    let strands = [
        ([0.0f32, 1.25], [0.5f32, -0.25]),
        ([1.0, 1.25], [0.5, -0.25]),
    ];
    cloth(n, |u, v| {
        let (x, y) = (u * nu as f32, v * nv as f32);
        let mut best = (0.0f32, 0.0f32, [0.0f32, 0.0f32]);
        // Strands of this stitch and of the ones above and below reach in.
        for dy in -1..=1i32 {
            let (cx, cy) = (x.floor(), y.floor() + dy as f32);
            let (px, py) = (x - cx, y - cy);
            for (a, b) in strands {
                let (abx, aby) = (b[0] - a[0], b[1] - a[1]);
                let t = (((px - a[0]) * abx + (py - a[1]) * aby) / (abx * abx + aby * aby))
                    .clamp(0.0, 1.0);
                let d = ((px - a[0] - abx * t).powi(2) + (py - a[1] - aby * t).powi(2)).sqrt() / r;
                if d < 1.0 {
                    // Each strand passes over the stitch below it: higher
                    // toward its foot.
                    let hgt = (1.0 - d * d).sqrt() * (0.55 + 0.45 * t);
                    if hgt > best.0 {
                        let (i, j) = (cx as i64, cy as i64);
                        let stitch = i.rem_euclid(nu as i64) + j.rem_euclid(nv as i64) * nu as i64;
                        best = (hgt, (stitch as f32 + 1.0) / total, [t, d]);
                    }
                }
            }
        }
        best
    })
}
