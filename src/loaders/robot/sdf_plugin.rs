//! MuJoCo's signed-distance plugins (`mujoco.sdf.*`): shapes given by a
//! distance function rather than a mesh — a torus, a bowl, a bolt, a nut,
//! a gear. A simulator queries the function itself; what is drawn, and the
//! mesh the compiler weighs and bounds, is the shape's zero level set,
//! meshed by marching cubes on a grid of about 300 cells across, as MuJoCo's
//! compiler meshes it (`mjCMesh::LoadSDF`, with the public-domain
//! `MarchingCubeCpp`, in single precision).

use std::collections::HashMap;
use std::f64::consts::PI;

/// Which shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdfShape {
    Torus,
    Bowl,
    Bolt,
    Nut,
    Gear,
}

/// A configured SDF plugin instance: its shape and attributes in the
/// plugin's order (defaults where the configuration leaves them out).
#[derive(Debug, Clone, PartialEq)]
pub struct SdfPlugin {
    pub shape: SdfShape,
    pub attributes: Vec<f64>,
}

impl SdfPlugin {
    /// The instance of plugin `name` configured by `config`; `None` for a
    /// plugin that is not a distance field (or a value that is not a number).
    pub fn new(name: &str, config: &HashMap<String, String>) -> Option<Self> {
        let (shape, names, defaults): (SdfShape, &[&str], &[f64]) = match name {
            "mujoco.sdf.torus" => (SdfShape::Torus, &["radius1", "radius2"], &[0.35, 0.15]),
            "mujoco.sdf.bowl" => (
                SdfShape::Bowl,
                &["height", "radius", "thickness"],
                &[0.4, 1.0, 0.02],
            ),
            "mujoco.sdf.bolt" => (SdfShape::Bolt, &["radius"], &[0.26]),
            "mujoco.sdf.nut" => (SdfShape::Nut, &["radius"], &[0.26]),
            "mujoco.sdf.gear" => (
                SdfShape::Gear,
                &["alpha", "diameter", "teeth", "thickness", "innerdiameter"],
                &[0.0, 2.8, 25.0, 0.2, -1.0],
            ),
            _ => return None,
        };
        let mut attributes = Vec::with_capacity(names.len());
        for (n, d) in names.iter().zip(defaults) {
            attributes.push(match config.get(*n).map(|v| v.trim()) {
                None | Some("") => *d,
                Some(v) => v.parse().ok()?,
            });
        }
        Some(Self { shape, attributes })
    }

    /// Signed distance at `p`, in the shape's frame.
    pub fn distance(&self, p: [f64; 3]) -> f64 {
        let a = &self.attributes;
        match self.shape {
            SdfShape::Torus => {
                let q = (p[0] * p[0] + p[1] * p[1]).sqrt() - a[0];
                (q * q + p[2] * p[2]).sqrt() - a[1]
            }
            SdfShape::Bowl => {
                let (height, radius, thick) = (a[0], a[1], a[2]);
                let width = (radius * radius - height * height).sqrt();
                let q = [norm2(p[0], p[1]), p[2]];
                let qdiff = [q[0] - width, q[1] - height];
                (if height * q[0] < width * q[1] {
                    norm2(qdiff[0], qdiff[1])
                } else {
                    (norm2(q[0], q[1]) - radius).abs()
                }) - thick
            }
            SdfShape::Bolt => bolt(p, a[0]),
            SdfShape::Nut => nut(p, a[0]),
            SdfShape::Gear => gear(p, a),
        }
    }

    /// Its gradient: in closed form for the torus, by forward differences
    /// of `1e-8` for the rest, as the plugins compute it.
    pub fn gradient(&self, p: [f64; 3]) -> [f64; 3] {
        if self.shape == SdfShape::Torus {
            let a = &self.attributes;
            let len_xy = (p[0] * p[0] + p[1] * p[1]).sqrt();
            let q = len_xy - a[0];
            let gq = [p[0] / len_xy, p[1] / len_xy];
            let len_qz = (q * q + p[2] * p[2]).sqrt().max(1e-15);
            return [q * gq[0] / len_qz, q * gq[1] / len_qz, p[2] / len_qz];
        }
        let eps = 1e-8;
        let d0 = self.distance(p);
        let dx = self.distance([p[0] + eps, p[1], p[2]]);
        let dy = self.distance([p[0], p[1] + eps, p[2]]);
        let dz = self.distance([p[0], p[1], p[2] + eps]);
        [(dx - d0) / eps, (dy - d0) / eps, (dz - d0) / eps]
    }

    /// Its box, `[center, half-size]` (`sdf_aabb`).
    pub fn aabb(&self) -> [f64; 6] {
        let a = &self.attributes;
        match self.shape {
            SdfShape::Torus => [0.0, 0.0, 0.0, a[0] + a[1], a[0] + a[1], a[1]],
            SdfShape::Bowl => [0.0, 0.0, 0.0, a[1] + a[2], a[1] + a[2], a[1] + a[2]],
            SdfShape::Bolt | SdfShape::Nut => [0.0, 0.0, 0.0, 0.6, 0.6, 1.0],
            SdfShape::Gear => [
                0.0,
                0.0,
                0.0,
                a[1] / 2.0 * 1.25,
                a[1] / 2.0 * 1.25,
                a[3] / 2.0 * 1.1,
            ],
        }
    }

    /// The zero level set as MuJoCo's compiler meshes it: vertices, their
    /// normals, and triangles.
    pub fn mesh(&self) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let aabb = self.aabb();
        let total = aabb[3] + aabb[4] + aabb[5];
        let n = 300.0;
        let nx = (n / total * aabb[3]).floor() as usize + 1;
        let ny = (n / total * aabb[4]).floor() as usize + 1;
        let nz = (n / total * aabb[5]).floor() as usize + 1;
        let mut field = vec![0f32; nx * ny * nz];
        for i in 0..nx {
            for j in 0..ny {
                for k in 0..nz {
                    let point = [
                        aabb[0] - aabb[3] + 2.0 * aabb[3] * i as f64 / (nx - 1) as f64,
                        aabb[1] - aabb[4] + 2.0 * aabb[4] * j as f64 / (ny - 1) as f64,
                        aabb[2] - aabb[5] + 2.0 * aabb[5] * k as f64 / (nz - 1) as f64,
                    ];
                    field[(k * ny + j) * nx + i] = self.distance(point) as f32;
                }
            }
        }
        let (verts, normals, indices) = marching_cubes(&field, nx, ny, nz);
        let vertices = verts
            .iter()
            .map(|v| {
                [
                    (2.0 * aabb[3] * v[0] as f64 / (nx - 1) as f64 + aabb[0] - aabb[3]) as f32,
                    (2.0 * aabb[4] * v[1] as f64 / (ny - 1) as f64 + aabb[1] - aabb[4]) as f32,
                    (2.0 * aabb[5] * v[2] as f64 / (nz - 1) as f64 + aabb[2] - aabb[5]) as f32,
                ]
            })
            .collect();
        let faces = indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        (vertices, normals, faces)
    }
}

fn norm2(a: f64, b: f64) -> f64 {
    (a * a + b * b).sqrt()
}

fn fract(x: f64) -> f64 {
    x - x.floor()
}

fn union(a: f64, b: f64) -> f64 {
    a.min(b)
}

fn intersection(a: f64, b: f64) -> f64 {
    a.max(b)
}

fn subtraction(a: f64, b: f64) -> f64 {
    a.max(-b)
}

/// The hexagonal head the bolt and the nut share, its top bevelled.
fn hex_head(p: [f64; 3], radius: f64, sqrt12: f64) -> f64 {
    let k = 6.0 / PI / 2.0;
    let angle = -((p[1].atan2(p[0])) * k + 0.5).floor() / k;
    let s = [angle.sin(), (angle + PI * 0.5).sin()];
    let mat = [s[1], -s[0], s[0], s[1]];
    let res0 = mat[0] * p[0] + mat[1] * p[1];
    let head = res0 - 0.5;
    let head = intersection(head, (p[2] + 0.25).abs() - 0.25);
    intersection(head, (p[2] + radius - 0.22) * sqrt12)
}

fn bolt(p: [f64; 3], r: f64) -> f64 {
    let screw = 12.0;
    let radius = (p[0] * p[0] + p[1] * p[1]).sqrt() - r;
    let sqrt12 = 2f64.sqrt() / 2.0;
    let azimuth = p[1].atan2(p[0]);
    let triangle = (fract(p[2] * screw - azimuth / PI / 2.0) - 0.5).abs();
    let thread = (radius - triangle / screw) * sqrt12;
    let bolt = subtraction(thread, 0.5 - (p[2] + 0.5).abs());
    let cone = (p[2] - radius) * sqrt12;
    let bolt = subtraction(bolt, cone + 1.0 * sqrt12);
    union(bolt, hex_head(p, radius, sqrt12))
}

fn nut(p: [f64; 3], r: f64) -> f64 {
    let screw = 12.0;
    let radius2 = (p[0] * p[0] + p[1] * p[1]).sqrt() - r;
    let sqrt12 = 2f64.sqrt() / 2.0;
    let azimuth = p[1].atan2(p[0]);
    let triangle = (fract(p[2] * screw - azimuth / PI / 2.0) - 0.5).abs();
    let thread2 = (radius2 - triangle / screw) * sqrt12;
    let cone2 = (p[2] - radius2) * sqrt12;
    let hole = subtraction(thread2, cone2 + 0.5 * sqrt12);
    let hole = union(hole, -cone2 - 0.05 * sqrt12);
    subtraction(hex_head(p, radius2, sqrt12), hole)
}

fn smooth_union(a: f64, b: f64, k: f64) -> f64 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b * (1.0 - h) + a * h - k * h * (1.0 - h)
}

fn smooth_intersection(a: f64, b: f64, k: f64) -> f64 {
    subtraction(
        intersection(a, b),
        smooth_union(subtraction(a, b), subtraction(b, a), k),
    )
}

fn modulo(x: f64, y: f64) -> f64 {
    x - y * (x / y).floor()
}

/// The gear's profile (an involute tooth, after
/// <https://www.shadertoy.com/view/3lG3WR>), extruded.
fn gear(p: [f64; 3], a: &[f64]) -> f64 {
    let d2 = gear_2d(p, a);
    let w = [d2, p[2].abs() - a[3] / 2.0];
    let wa = [w[0].max(0.0), w[1].max(0.0)];
    w[0].max(w[1]).min(0.0) + norm2(wa[0], wa[1])
}

fn gear_2d(p: [f64; 3], a: &[f64]) -> f64 {
    let d = a[1];
    let n = a[2];
    let psi = 3.096e-5 * n * n - 6.557e-3 * n + 0.551;
    let alpha = a[0];
    let r = d / 2.0;
    let rho = norm2(p[0], p[1]);
    let pd = n / d;
    let pp = PI / pd;
    let add = 1.0 / pd;
    let d_o = d + 2.0 * add;
    let ro = d_o / 2.0;
    let h = 2.2 / pd;
    let mut inner_r = ro - h - 0.14 * d;
    if a[4] >= 0.0 {
        inner_r = a[4] / 2.0;
    }
    if inner_r - rho > 0.0 {
        return inner_r - rho;
    }
    if ro - rho < -0.2 {
        return rho - ro;
    }
    let db = d * psi.cos();
    let rb = db / 2.0;
    let fi = p[1].atan2(p[0]) + alpha;
    let stride = pp / r;
    let inv_alpha = (rb / r).acos();
    let inv_phi = inv_alpha.tan() - inv_alpha;
    let shift = stride / 2.0 - 2.0 * inv_phi;
    let fia = modulo(fi + shift / 2.0, stride) - shift / 2.0;
    let fib = modulo(-fi - shift + shift / 2.0, stride) - shift / 2.0;
    let (mut dista, mut distb) = (-1.0e6, -1.0e6);
    if rb < rho {
        let acos_rb_rho = (rb / rho).acos();
        let thetaa = fia + acos_rb_rho;
        let thetab = fib + acos_rb_rho;
        let ta = (rho * rho - rb * rb).sqrt();
        dista = ta - rb * thetaa;
        distb = ta - rb * thetab;
    }
    let gear_outer = rho - ro;
    let gear_low_base = rho - (ro - h);
    let crown_base = rho - inner_r;
    let cogs = intersection(dista, distb);
    let base_walls = intersection(fia - (stride - shift), fib - (stride - shift));
    let cogs = intersection(base_walls, cogs);
    let cogs = smooth_intersection(gear_outer, cogs, 0.0035 * d);
    let cogs = smooth_union(gear_low_base, cogs, rb - ro + h);
    subtraction(cogs, crown_base)
}

/// The tables of `MarchingCubeCpp` (public domain): for each of the 256
/// corner sign patterns, how many triangles and through which edges.
#[rustfmt::skip]
const TRIS: [u64; 256] = [
    0, 33793, 36945, 159668546, 18961, 144771090, 5851666, 595283255635,
    20913, 67640146, 193993474, 655980856339, 88782242, 736732689667, 797430812739, 194554754,
    26657, 104867330, 136709522, 298069416227, 109224258, 8877909667, 318136408323, 1567994331701604,
    189884450, 350847647843, 559958167731, 3256298596865604, 447393122899, 651646838401572, 2538311371089956, 737032694307,
    29329, 43484162, 91358498, 374810899075, 158485010, 178117478419, 88675058979, 433581536604804,
    158486962, 649105605635, 4866906995, 3220959471609924, 649165714851, 3184943915608436, 570691368417972, 595804498035,
    124295042, 431498018963, 508238522371, 91518530, 318240155763, 291789778348404, 1830001131721892, 375363605923,
    777781811075, 1136111028516116, 3097834205243396, 508001629971, 2663607373704004, 680242583802939237, 333380770766129845, 179746658,
    42545, 138437538, 93365810, 713842853011, 73602098, 69575510115, 23964357683, 868078761575828,
    28681778, 713778574611, 250912709379, 2323825233181284, 302080811955, 3184439127991172, 1694042660682596, 796909779811,
    176306722, 150327278147, 619854856867, 1005252473234484, 211025400963, 36712706, 360743481544788, 150627258963,
    117482600995, 1024968212107700, 2535169275963444, 4734473194086550421, 628107696687956, 9399128243, 5198438490361643573, 194220594,
    104474994, 566996932387, 427920028243, 2014821863433780, 492093858627, 147361150235284, 2005882975110676, 9671606099636618005,
    777701008947, 3185463219618820, 482784926917540, 2900953068249785909, 1754182023747364, 4274848857537943333, 13198752741767688709, 2015093490989156,
    591272318771, 2659758091419812, 1531044293118596, 298306479155, 408509245114388, 210504348563, 9248164405801223541, 91321106,
    2660352816454484, 680170263324308757, 8333659837799955077, 482966828984116, 4274926723105633605, 3184439197724820, 192104450, 15217,
    45937, 129205250, 129208402, 529245952323, 169097138, 770695537027, 382310500883, 2838550742137652,
    122763026, 277045793139, 81608128403, 1991870397907988, 362778151475, 2059003085103236, 2132572377842852, 655681091891,
    58419234, 239280858627, 529092143139, 1568257451898804, 447235128115, 679678845236084, 2167161349491220, 1554184567314086709,
    165479003923, 1428768988226596, 977710670185060, 10550024711307499077, 1305410032576132, 11779770265620358997, 333446212255967269, 978168444447012,
    162736434, 35596216627, 138295313843, 891861543990356, 692616541075, 3151866750863876, 100103641866564, 6572336607016932133,
    215036012883, 726936420696196, 52433666, 82160664963, 2588613720361524, 5802089162353039525, 214799000387, 144876322,
    668013605731, 110616894681956, 1601657732871812, 430945547955, 3156382366321172, 7644494644932993285, 3928124806469601813, 3155990846772900,
    339991010498708, 10743689387941597493, 5103845475, 105070898, 3928064910068824213, 156265010, 1305138421793636, 27185,
    195459938, 567044449971, 382447549283, 2175279159592324, 443529919251, 195059004769796, 2165424908404116, 1554158691063110021,
    504228368803, 1436350466655236, 27584723588724, 1900945754488837749, 122971970, 443829749251, 302601798803, 108558722,
    724700725875, 43570095105972, 2295263717447940, 2860446751369014181, 2165106202149444, 69275726195, 2860543885641537797, 2165106320445780,
    2280890014640004, 11820349930268368933, 8721082628082003989, 127050770, 503707084675, 122834978, 2538193642857604, 10129,
    801441490467, 2923200302876740, 1443359556281892, 2901063790822564949, 2728339631923524, 7103874718248233397, 12775311047932294245, 95520290,
    2623783208098404, 1900908618382410757, 137742672547, 2323440239468964, 362478212387, 727199575803140, 73425410, 34337,
    163101314, 668566030659, 801204361987, 73030562, 591509145619, 162574594, 100608342969108, 5553,
    724147968595, 1436604830452292, 176259090, 42001, 143955266, 2385, 18433, 0,
];

/// `MC::marching_cube` in single precision: grid-space vertices, their
/// accumulated (then normalized) normals, and triangle indices.
pub fn marching_cubes(
    field: &[f32],
    nx: usize,
    ny: usize,
    nz: usize,
) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
    let mut verts: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let idx = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;
    let slab = |x: usize, y: usize, z: usize| nx * ny * (z % 2) + y * nx + x;
    let mut slab_inds = vec![[0u32; 3]; nx * ny * 2];
    let edge = |slab_inds: &mut Vec<[u32; 3]>,
                verts: &mut Vec<[f32; 3]>,
                normals: &mut Vec<[f32; 3]>,
                va: f32,
                vb: f32,
                axis: usize,
                x: usize,
                y: usize,
                z: usize| {
        if (va < 0.0) == (vb < 0.0) {
            return;
        }
        let mut v = [x as f32, y as f32, z as f32];
        v[axis] += va / (va - vb);
        slab_inds[slab(x, y, z)][axis] = verts.len() as u32;
        verts.push(v);
        normals.push([0.0; 3]);
    };
    let mut vs = [0f32; 8];
    let mut e = [0u32; 12];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                vs[0] = field[idx(x, y, z)];
                vs[1] = field[idx(x + 1, y, z)];
                vs[2] = field[idx(x, y + 1, z)];
                vs[3] = field[idx(x + 1, y + 1, z)];
                vs[4] = field[idx(x, y, z + 1)];
                vs[5] = field[idx(x + 1, y, z + 1)];
                vs[6] = field[idx(x, y + 1, z + 1)];
                vs[7] = field[idx(x + 1, y + 1, z + 1)];
                let config = (0..8).fold(0usize, |c, k| c | ((vs[k] < 0.0) as usize) << k);
                if config == 0 || config == 255 {
                    continue;
                }
                let (s, v, n) = (&mut slab_inds, &mut verts, &mut normals);
                if y == 0 && z == 0 {
                    edge(s, v, n, vs[0], vs[1], 0, x, y, z);
                }
                if z == 0 {
                    edge(s, v, n, vs[2], vs[3], 0, x, y + 1, z);
                }
                if y == 0 {
                    edge(s, v, n, vs[4], vs[5], 0, x, y, z + 1);
                }
                edge(s, v, n, vs[6], vs[7], 0, x, y + 1, z + 1);
                if x == 0 && z == 0 {
                    edge(s, v, n, vs[0], vs[2], 1, x, y, z);
                }
                if z == 0 {
                    edge(s, v, n, vs[1], vs[3], 1, x + 1, y, z);
                }
                if x == 0 {
                    edge(s, v, n, vs[4], vs[6], 1, x, y, z + 1);
                }
                edge(s, v, n, vs[5], vs[7], 1, x + 1, y, z + 1);
                if x == 0 && y == 0 {
                    edge(s, v, n, vs[0], vs[4], 2, x, y, z);
                }
                if y == 0 {
                    edge(s, v, n, vs[1], vs[5], 2, x + 1, y, z);
                }
                if x == 0 {
                    edge(s, v, n, vs[2], vs[6], 2, x, y + 1, z);
                }
                edge(s, v, n, vs[3], vs[7], 2, x + 1, y + 1, z);

                e[0] = slab_inds[slab(x, y, z)][0];
                e[1] = slab_inds[slab(x, y + 1, z)][0];
                e[2] = slab_inds[slab(x, y, z + 1)][0];
                e[3] = slab_inds[slab(x, y + 1, z + 1)][0];
                e[4] = slab_inds[slab(x, y, z)][1];
                e[5] = slab_inds[slab(x + 1, y, z)][1];
                e[6] = slab_inds[slab(x, y, z + 1)][1];
                e[7] = slab_inds[slab(x + 1, y, z + 1)][1];
                e[8] = slab_inds[slab(x, y, z)][2];
                e[9] = slab_inds[slab(x + 1, y, z)][2];
                e[10] = slab_inds[slab(x, y + 1, z)][2];
                e[11] = slab_inds[slab(x + 1, y + 1, z)][2];

                let cfg = TRIS[config];
                let ntri = (cfg & 0xF) as usize;
                let base = indices.len();
                let mut offset = 4;
                for _ in 0..ntri * 3 {
                    let ed = ((cfg >> offset) & 0xF) as usize;
                    indices.push(e[ed]);
                    offset += 4;
                }
                for t in 0..ntri {
                    let (a, b, c) = (
                        indices[base + 3 * t] as usize,
                        indices[base + 3 * t + 1] as usize,
                        indices[base + 3 * t + 2] as usize,
                    );
                    // `mc_internalAccumulateNormal`.
                    let (va, vb, vc) = (verts[a], verts[b], verts[c]);
                    let ab = [va[0] - vb[0], va[1] - vb[1], va[2] - vb[2]];
                    let cb = [vc[0] - vb[0], vc[1] - vb[1], vc[2] - vb[2]];
                    let nrm = [
                        cb[1] * ab[2] - cb[2] * ab[1],
                        cb[2] * ab[0] - cb[0] * ab[2],
                        cb[0] * ab[1] - cb[1] * ab[0],
                    ];
                    for &i in &[a, b, c] {
                        for k in 0..3 {
                            normals[i][k] += nrm[k];
                        }
                    }
                }
            }
        }
    }
    for n in &mut normals {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        *n = [n[0] / l, n[1] / l, n[2] / l];
    }
    (verts, normals, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The torus's level set is a closed surface of the right size, and its
    /// distance and gradient agree with the shape.
    #[test]
    fn torus_mesh() {
        let t = SdfPlugin::new("mujoco.sdf.torus", &HashMap::new()).unwrap();
        assert!((t.distance([0.35, 0.0, 0.0]) + 0.15).abs() < 1e-12);
        let g = t.gradient([0.6, 0.0, 0.0]);
        assert!((g[0] - 1.0).abs() < 1e-9 && g[1].abs() < 1e-12);
        let (v, n, f) = t.mesh();
        assert!(v.len() > 1000 && f.len() > 1000 && n.len() == v.len());
        let r = v
            .iter()
            .map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt())
            .fold(0f32, f32::max);
        assert!((r - 0.5).abs() < 0.01, "{r}");
    }
}
