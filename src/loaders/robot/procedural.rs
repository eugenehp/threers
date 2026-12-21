//! MuJoCo's procedural 2D textures as scalar fields in [0, 1]
//! (`FillBuiltin2DFace` in `user_objects.cc`, operation for operation), for
//! height fields whose heights are a builtin `texture`.

/// The builtins (`mjtBuiltin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Builtin {
    None,
    Gradient,
    Checker,
    Flat,
    Perlin,
    Waves,
    Pyramid,
    Ramp,
    Dome,
    Voronoi,
    VoronoiEdge,
    VoronoiCell,
    Dunes,
    Brick,
    Craters,
    Uniform,
}

impl Builtin {
    pub fn parse(s: &str) -> Option<Builtin> {
        use Builtin::*;
        Some(match s {
            "none" => None,
            "gradient" => Gradient,
            "checker" => Checker,
            "flat" => Flat,
            "perlin" => Perlin,
            "waves" => Waves,
            "pyramid" => Pyramid,
            "ramp" => Ramp,
            "dome" => Dome,
            "voronoi" => Voronoi,
            "voronoiedge" => VoronoiEdge,
            "voronoicell" => VoronoiCell,
            "dunes" => Dunes,
            "brick" => Brick,
            "craters" => Craters,
            "uniform" => Uniform,
            _ => return Option::None,
        })
    }

    /// `IsHalfOpen2D`.
    fn half_open(self) -> bool {
        use Builtin::*;
        !matches!(
            self,
            None | Gradient | Checker | Flat | Pyramid | Ramp | Dome
        )
    }
}

/// `ProceduralSpec`: a texture's shaping and noise parameters.
#[derive(Debug, Clone)]
pub(super) struct Spec {
    pub frequency: [f64; 2],
    pub seed: i32,
    pub warp: f64,
    pub clip: [f64; 2],
    pub power: f64,
    pub levels: i32,
    pub softness: f64,
    pub invert: bool,
    pub params: Vec<f64>,
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            frequency: [1.0, 1.0],
            seed: 0,
            warp: 0.0,
            clip: [0.0, 1.0],
            power: 1.0,
            levels: 0,
            softness: 0.0,
            invert: false,
            params: Vec::new(),
        }
    }
}

fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    // `std::clamp`: lo if x < lo, hi if hi < x.
    if x < lo {
        lo
    } else if hi < x {
        hi
    } else {
        x
    }
}

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    if e1 <= e0 {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `ShapeScalar`.
fn shape(t: f64, s: &Spec) -> f64 {
    let mut t = clamp(t, 0.0, 1.0);
    if s.clip[0] > 0.0 || s.clip[1] < 1.0 {
        t = clamp((t - s.clip[0]) / (s.clip[1] - s.clip[0]), 0.0, 1.0);
    }
    if s.power != 1.0 {
        t = t.powf(s.power);
    }
    let n = s.levels;
    if n >= 2 {
        if s.softness > 0.0 {
            let x = t * n as f64;
            let k = clamp(x.round(), 1.0, (n - 1) as f64);
            let h = 0.5 * s.softness;
            let step = smoothstep(k - h, k + h, x);
            t = (k - 1.0 + step) / (n - 1) as f64;
        } else {
            let l = ((t * n as f64).floor() as i32).clamp(0, n - 1);
            t = l as f64 / (n - 1) as f64;
        }
    }
    if s.invert {
        t = 1.0 - t;
    }
    t
}

fn noise_hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^= x >> 16;
    x
}

fn hash2(ix: u32, iy: u32, seed: u32) -> u32 {
    noise_hash(
        ix.wrapping_mul(374761393)
            .wrapping_add(iy.wrapping_mul(668265263))
            .wrapping_add(seed.wrapping_mul(1442695041)),
    )
}

fn hash01(ix: u32, iy: u32, seed: u32) -> f64 {
    (hash2(ix, iy, seed) & 0xFFFFFF) as f64 / 0x1000000 as f64
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lattice_grad(i: u32, j: u32, k: u32, seed: u32, x: f64, y: f64, z: f64) -> f64 {
    let h = noise_hash(
        i.wrapping_mul(73856093)
            ^ j.wrapping_mul(19349663)
            ^ k.wrapping_mul(83492791)
            ^ seed.wrapping_mul(2654435761),
    );
    match h % 12 {
        0 => x + y,
        1 => -x + y,
        2 => x - y,
        3 => -x - y,
        4 => x + z,
        5 => -x + z,
        6 => x - z,
        7 => -x - z,
        8 => y + z,
        9 => -y + z,
        10 => y - z,
        _ => -y - z,
    }
}

fn wrap_lattice(i: i64, period: i64) -> u32 {
    if period <= 0 {
        return i as u32;
    }
    (((i % period) + period) % period) as u32
}

fn periodic_int(f: f64) -> i64 {
    if (1.0..=1e15).contains(&f) && f.floor() == f {
        return f as i64;
    }
    0
}

fn perlin3(x: f64, y: f64, z: f64, px: i64, py: i64, pz: i64, seed: u32) -> f64 {
    let (i, j, k) = (x.floor() as i64, y.floor() as i64, z.floor() as i64);
    let (fx, fy, fz) = (x - i as f64, y - j as f64, z - k as f64);
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let (i0, i1) = (wrap_lattice(i, px), wrap_lattice(i + 1, px));
    let (j0, j1) = (wrap_lattice(j, py), wrap_lattice(j + 1, py));
    let k0 = wrap_lattice(k, pz);
    let n000 = lattice_grad(i0, j0, k0, seed, fx, fy, fz);
    let n100 = lattice_grad(i1, j0, k0, seed, fx - 1.0, fy, fz);
    let n010 = lattice_grad(i0, j1, k0, seed, fx, fy - 1.0, fz);
    let n110 = lattice_grad(i1, j1, k0, seed, fx - 1.0, fy - 1.0, fz);
    let x00 = n000 + u * (n100 - n000);
    let x10 = n010 + u * (n110 - n010);
    let y0 = x00 + v * (x10 - x00);
    if w == 0.0 {
        return y0;
    }
    let k1 = wrap_lattice(k + 1, pz);
    let n001 = lattice_grad(i0, j0, k1, seed, fx, fy, fz - 1.0);
    let n101 = lattice_grad(i1, j0, k1, seed, fx - 1.0, fy, fz - 1.0);
    let n011 = lattice_grad(i0, j1, k1, seed, fx, fy - 1.0, fz - 1.0);
    let n111 = lattice_grad(i1, j1, k1, seed, fx - 1.0, fy - 1.0, fz - 1.0);
    let x01 = n001 + u * (n101 - n001);
    let x11 = n011 + u * (n111 - n011);
    let y1 = x01 + v * (x11 - x01);
    y0 + w * (y1 - y0)
}

#[allow(clippy::too_many_arguments)]
fn fbm3(
    x: f64,
    y: f64,
    z: f64,
    px: f64,
    py: f64,
    pz: f64,
    octaves: i32,
    gain: f64,
    lacunarity: f64,
    seed: u32,
) -> f64 {
    let (mut sum, mut amplitude, mut total_sq, mut scale) = (0.0, 1.0, 0.0, 1.0);
    for o in 0..octaves.max(0) {
        let per = |p: f64| if p > 0.0 { periodic_int(p * scale) } else { 0 };
        let n = perlin3(
            x * scale,
            y * scale,
            z * scale,
            per(px),
            per(py),
            per(pz),
            seed.wrapping_add((o as u32).wrapping_mul(0x9e3779b9)),
        );
        sum += amplitude * n;
        total_sq += amplitude * amplitude;
        amplitude *= gain;
        scale *= lacunarity;
    }
    clamp(0.5 + 0.6 * sum / total_sq.sqrt(), 0.0, 1.0)
}

fn warp2d(u: &mut f64, v: &mut f64, fx: f64, fy: f64, warp: f64, seed: u32) {
    if warp <= 0.0 {
        return;
    }
    let wfx = if fx > 0.0 { fx } else { fy };
    let wfy = if fy > 0.0 { fy } else { fx };
    let (px, py) = (periodic_int(wfx) as f64, periodic_int(wfy) as f64);
    let wx =
        2.0 * fbm3(
            *u * wfx,
            *v * wfy,
            0.0,
            px,
            py,
            0.0,
            3,
            0.5,
            2.0,
            seed.wrapping_add(0x85ebca6b),
        ) - 1.0;
    let wy =
        2.0 * fbm3(
            *u * wfx,
            *v * wfy,
            0.0,
            px,
            py,
            0.0,
            3,
            0.5,
            2.0,
            seed.wrapping_add(0xc2b2ae35),
        ) - 1.0;
    *u += warp * wx / wfx;
    *v += warp * wy / wfy;
}

const PI: f64 = std::f64::consts::PI;

fn waves(u: f64, v: f64, fx: f64, fy: f64, phx: f64, phy: f64) -> f64 {
    let sx = fx * u - (fx * u).floor();
    let sy = fy * v - (fy * v).floor();
    if fx > 0.0 && fy > 0.0 {
        0.5 + 0.25 * ((2.0 * PI * sx + phx).sin() + (2.0 * PI * sy + phy).sin())
    } else if fx > 0.0 {
        0.5 + 0.5 * (2.0 * PI * sx + phx).sin()
    } else {
        0.5 + 0.5 * (2.0 * PI * sy + phy).sin()
    }
}

fn pyramid(u: f64, v: f64, fx: f64, fy: f64) -> f64 {
    let sx = if fx > 0.0 {
        u * fx - (u * fx).floor()
    } else {
        0.5
    };
    let sy = if fy > 0.0 {
        v * fy - (v * fy).floor()
    } else {
        0.5
    };
    let (a, b) = ((2.0 * sx - 1.0).abs(), (2.0 * sy - 1.0).abs());
    let d = if a < b { b } else { a };
    clamp(1.0 - d, 0.0, 1.0)
}

fn ramp(u: f64, v: f64, fx: f64, fy: f64, sym: f64) -> f64 {
    let coord = if fx > 0.0 { u } else { v };
    let freq = if fx > 0.0 { fx } else { fy };
    let s = if freq == 1.0 {
        clamp(coord, 0.0, 1.0)
    } else {
        coord * freq - (coord * freq).floor()
    };
    let h = if s <= sym {
        if sym > 0.0 {
            s / sym
        } else {
            1.0
        }
    } else if sym < 1.0 {
        (1.0 - s) / (1.0 - sym)
    } else {
        1.0
    };
    clamp(h, 0.0, 1.0)
}

fn dome(u: f64, v: f64, fx: f64, fy: f64, plateau: f64) -> f64 {
    let sx = if fx > 0.0 {
        u * fx - (u * fx).floor()
    } else {
        0.5
    };
    let sy = if fy > 0.0 {
        v * fy - (v * fy).floor()
    } else {
        0.5
    };
    let r = (2.0 * sx - 1.0).hypot(2.0 * sy - 1.0);
    1.0 - smoothstep(plateau, 1.0, r)
}

/// `EvalVoronoi`: distances to the nearest two points, and the nearest's
/// cell value.
fn voronoi(x: f64, y: f64, px: i64, py: i64, jitter: f64, seed: u32) -> (f64, f64, f64) {
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = (x - ix as f64, y - iy as f64);
    let mut st = (1e9f64, 1e9f64, 0.0f64);
    let visit = |st: &mut (f64, f64, f64), i: i64, j: i64| {
        let wx = wrap_lattice(ix + i, px);
        let wy = wrap_lattice(iy + j, py);
        let h1 = hash2(wx, wy, seed);
        let h2 = noise_hash(h1 ^ 0x9e3779b9);
        let ox = (h1 & 0xFFFFFF) as f64 / 0x1000000 as f64;
        let oy = (h2 & 0xFFFFFF) as f64 / 0x1000000 as f64;
        let dx = i as f64 + 0.5 + jitter * (ox - 0.5) - fx;
        let dy = j as f64 + 0.5 + jitter * (oy - 0.5) - fy;
        let d = dx * dx + dy * dy;
        if d < st.0 {
            st.1 = st.0;
            st.0 = d;
            st.2 = hash01(wx, wy, seed.wrapping_add(0x85ebca6b));
        } else if d < st.1 {
            st.1 = d;
        }
    };
    for j in -1..=1 {
        for i in -1..=1 {
            visit(&mut st, i, j);
        }
    }
    let margin = 1.5 - 0.5 * jitter;
    if st.1 > margin * margin {
        for j in -2i64..=2 {
            for i in -2i64..=2 {
                if i.abs() == 2 || j.abs() == 2 {
                    visit(&mut st, i, j);
                }
            }
        }
    }
    let (d1, d2, id) = st;
    (d1.sqrt(), d2.sqrt(), id)
}

fn dunes(u: f64, v: f64, fx: f64, fy: f64, angle: f64, sym: f64) -> f64 {
    let freq = if fx > 0.0 { fx } else { fy };
    let a = if fx > 0.0 { u } else { v };
    let b = if fx > 0.0 { v } else { -u };
    let rx = if angle != 0.0 {
        a * angle.cos() - b * angle.sin()
    } else {
        a
    };
    let s = rx * freq - (rx * freq).floor();
    let w = if s <= sym {
        if sym > 0.0 {
            s / sym
        } else {
            1.0
        }
    } else if sym < 1.0 {
        (1.0 - s) / (1.0 - sym)
    } else {
        1.0
    };
    clamp(w, 0.0, 1.0).powf(1.35)
}

fn brick(u: f64, v: f64, fx: f64, fy: f64, mortar: f64, variation: f64, seed: u32) -> f64 {
    let cols = if fx > 0.0 { fx } else { fy };
    let rows = if fy > 0.0 { fy } else { fx };
    let (px, py) = (periodic_int(cols), periodic_int(rows));
    let y = v * rows;
    let iy = y.floor() as i64;
    let fyf = y - iy as f64;
    let x = u * cols + if iy & 1 != 0 { 0.5 } else { 0.0 };
    let ix = x.floor() as i64;
    let fxf = x - ix as f64;
    let mut top = 1.0;
    if mortar > 0.0 {
        let mx = mortar;
        let my = 0.49f64.min(mortar * (rows / cols));
        top = smoothstep(0.0, mx, fxf)
            * smoothstep(0.0, mx, 1.0 - fxf)
            * smoothstep(0.0, my, fyf)
            * smoothstep(0.0, my, 1.0 - fyf);
    }
    let id = hash01(
        wrap_lattice(ix, px),
        wrap_lattice(iy, py),
        seed ^ 0x517cc1b7,
    );
    top * (1.0 - variation * id)
}

#[allow(clippy::too_many_arguments)]
fn craters(
    u: f64,
    v: f64,
    fx: f64,
    fy: f64,
    px: i64,
    py: i64,
    layers: i32,
    density: f64,
    seed: u32,
) -> f64 {
    let (mut h, mut depth, mut scale) = (0.65, 0.36, 1i64);
    for l in 0..layers.max(0) {
        let s = scale as f64;
        let (x, y) = (u * fx * s, v * fy * s);
        let (ix, iy) = (x.floor() as i64, y.floor() as i64);
        let (fxf, fyf) = (x - ix as f64, y - iy as f64);
        let (lpx, lpy) = (px * scale, py * scale);
        let ls = seed.wrapping_add((l as u32).wrapping_mul(0x9e3779b9));
        for j in -1i64..=1 {
            let wy = wrap_lattice(iy + j, lpy);
            for i in -1i64..=1 {
                let wx = wrap_lattice(ix + i, lpx);
                if hash01(wx, wy, ls.wrapping_add(0x85ebca6b)) >= density {
                    continue;
                }
                let h1 = hash2(wx, wy, ls);
                let h2 = noise_hash(h1 ^ 0x9e3779b9);
                let ox = (h1 & 0xFFFFFF) as f64 / 0x1000000 as f64;
                let oy = (h2 & 0xFFFFFF) as f64 / 0x1000000 as f64;
                let rad = 0.20 + 0.22 * hash01(wx, wy, ls.wrapping_add(0xc2b2ae35));
                let dx = fxf - i as f64 - (0.15 + 0.7 * ox);
                let dy = fyf - j as f64 - (0.15 + 0.7 * oy);
                let r = dx.hypot(dy) / rad;
                if r >= 1.6 {
                    continue;
                }
                let bowl = if r < 1.0 {
                    (r * r - 1.0) * (1.0 - 0.18 * (1.0 - r) * (1.0 - r))
                } else {
                    0.0
                };
                let rim_x = r - 1.0;
                let rim = 0.24 * (-rim_x * rim_x * 9.0).exp();
                let mut profile = bowl + rim;
                if l == 0 && rad > 0.34 && r < 0.3 {
                    profile += 0.26 * (-r * r * 55.0).exp();
                }
                let fade = 1.0 - smoothstep(1.15, 1.6, r);
                h += depth * profile * fade * (rad / 0.42);
            }
        }
        depth *= 0.48;
        scale *= 2;
    }
    clamp(h, 0.0, 1.0)
}

fn uniform(u: f64, v: f64, fx: f64, fy: f64, px: i64, py: i64, seed: u32) -> f64 {
    let (x, y) = (u * fx, v * fy);
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    let (tx, ty) = (x - ix as f64, y - iy as f64);
    let (i0, i1) = (wrap_lattice(ix, px), wrap_lattice(ix + 1, px));
    let (j0, j1) = (wrap_lattice(iy, py), wrap_lattice(iy + 1, py));
    let (v00, v10, v01, v11) = (
        hash01(i0, j0, seed),
        hash01(i1, j0, seed),
        hash01(i0, j1, seed),
        hash01(i1, j1, seed),
    );
    let a = v00 + tx * (v10 - v00);
    let b = v01 + tx * (v11 - v01);
    a + ty * (b - a)
}

fn sigmoid(pos: f64) -> f64 {
    let correction = 1.0 / 2f64.sqrt();
    let alpha = 0.5 * (1.0 + pos / (1.0 + pos * pos).sqrt() / correction);
    if alpha < 0.0 {
        0.0
    } else if alpha > 1.0 {
        1.0
    } else {
        alpha
    }
}

fn param(p: &[f64], i: usize, fallback: f64) -> f64 {
    p.get(i).copied().unwrap_or(fallback)
}

/// `FillBuiltin2DFace`'s scalars, `w` by `h`, row by row; `inclusive`
/// sampling reaches both edges (`force_inclusive`).
pub(super) fn scalars(b: Builtin, s: &Spec, w: usize, h: usize, force_inclusive: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    let shaped = s.clip[0] > 0.0 || s.clip[1] < 1.0 || s.levels >= 2 || s.power != 1.0 || s.invert;
    let seed = s.seed as u32;
    match b {
        Builtin::Gradient => {
            for r in 0..h {
                let y0 = if h > 1 {
                    1.0 - 2.0 * r as f64 / (h - 1) as f64
                } else {
                    0.0
                };
                for c in 0..w {
                    let mut x = if w > 1 {
                        2.0 * c as f64 / (w - 1) as f64 - 1.0
                    } else {
                        0.0
                    };
                    let mut y = y0;
                    if s.warp > 0.0 {
                        let (mut u, mut v) = (0.5 * (x + 1.0), 0.5 * (1.0 - y));
                        warp2d(&mut u, &mut v, s.frequency[0], s.frequency[1], s.warp, seed);
                        x = 2.0 * u - 1.0;
                        y = 1.0 - 2.0 * v;
                    }
                    let pos = 2.0 * (x * x + y * y).sqrt() - 1.0;
                    let alpha = sigmoid(pos);
                    out[r * w + c] = (if shaped { shape(alpha, s) } else { alpha }) as f32;
                }
            }
        }
        Builtin::Checker => {
            for r in 0..h {
                let top = r < h / 2;
                for c in 0..w {
                    let alt = if s.warp > 0.0 {
                        let (mut u, mut v) =
                            ((c as f64 + 0.5) / w as f64, (r as f64 + 0.5) / h as f64);
                        warp2d(&mut u, &mut v, s.frequency[0], s.frequency[1], s.warp, seed);
                        u -= u.floor();
                        v -= v.floor();
                        ((v < 0.5) != (u < 0.5)) != s.invert
                    } else {
                        (top != (c < w / 2)) != s.invert
                    };
                    out[r * w + c] = if alt { 1.0 } else { 0.0 };
                }
            }
        }
        Builtin::Flat => {
            if s.invert {
                out.fill(1.0);
            }
        }
        Builtin::None => {}
        _ => procedural(&mut out, b, s, w, h, force_inclusive),
    }
    out
}

/// `FillProceduralFace`'s scalars.
fn procedural(out: &mut [f32], b: Builtin, s: &Spec, w: usize, h: usize, force_inclusive: bool) {
    use Builtin::*;
    let (fx, fy) = (s.frequency[0], s.frequency[1]);
    let (px, py) = (periodic_int(fx), periodic_int(fy));
    let useed = s.seed as u32;
    let inclusive = force_inclusive || !b.half_open();
    let p = &s.params;
    let octaves = if b == Perlin {
        param(p, 0, 4.0) as i32
    } else {
        0
    };
    let gain = param(p, 1, 0.5);
    let lacunarity = param(p, 2, 2.0);
    let p0 = param(p, 0, 0.0);
    let p1 = param(p, 1, 0.0);
    let sym_ramp = param(p, 0, 1.0);
    let jitter = param(p, 0, 0.9);
    let vwidth = param(p, 1, 0.15);
    let vgap = param(p, 1, 0.05);
    let sym_dune = param(p, 1, 0.72);
    let mortar = param(p, 0, 0.06);
    let variation = param(p, 1, 0.25);
    let layers = if b == Craters {
        param(p, 0, 3.0) as i32
    } else {
        0
    };
    let density = param(p, 1, 0.6);
    let sym =
        inclusive && s.warp == 0.0 && (b == Pyramid || b == Dome || (b == Ramp && sym_ramp == 0.5));
    for r in 0..h {
        let rs = if sym && py > 0 { r.min(h - 1 - r) } else { r };
        let v0 = if inclusive {
            if h > 1 {
                rs as f64 / (h - 1) as f64
            } else {
                0.5
            }
        } else {
            r as f64 / h as f64
        };
        for c in 0..w {
            let cs = if sym && px > 0 { c.min(w - 1 - c) } else { c };
            let mut u = if inclusive {
                if w > 1 {
                    cs as f64 / (w - 1) as f64
                } else {
                    0.5
                }
            } else {
                c as f64 / w as f64
            };
            let mut v = v0;
            warp2d(&mut u, &mut v, fx, fy, s.warp, useed);
            let t = match b {
                Perlin => fbm3(
                    u * fx,
                    v * fy,
                    0.0,
                    fx,
                    fy,
                    0.0,
                    octaves,
                    gain,
                    lacunarity,
                    useed,
                ),
                Waves => waves(u, v, fx, fy, p0, p1),
                Pyramid => pyramid(u, v, fx, fy),
                Ramp => ramp(u, v, fx, fy, sym_ramp),
                Dome => dome(u, v, fx, fy, p0),
                Voronoi => clamp(
                    voronoi(u * fx, v * fy, px, py, jitter, useed).0 * 1.15,
                    0.0,
                    1.0,
                ),
                VoronoiEdge => {
                    let (f1, f2, _) = voronoi(u * fx, v * fy, px, py, jitter, useed);
                    let d = f2 - f1;
                    if vwidth > 0.0 {
                        smoothstep(0.0, vwidth, d)
                    } else {
                        clamp(d, 0.0, 1.0)
                    }
                }
                VoronoiCell => {
                    let (f1, f2, id) = voronoi(u * fx, v * fy, px, py, jitter, useed);
                    if vgap > 0.0 {
                        smoothstep(0.3 * vgap, vgap, f2 - f1) * (0.25 + 0.75 * id)
                    } else {
                        id
                    }
                }
                Dunes => dunes(u, v, fx, fy, p0, sym_dune),
                Brick => brick(u, v, fx, fy, mortar, variation, useed),
                Craters => craters(u, v, fx, fy, px, py, layers, density, useed),
                Uniform => uniform(u, v, fx, fy, px, py, useed),
                _ => 0.0,
            };
            out[r * w + c] = shape(t, s) as f32;
        }
    }
}
