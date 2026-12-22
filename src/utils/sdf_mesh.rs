//! A closed mesh around a union of capsules (tapered cylinders with round
//! ends): the signed distance of their union sampled on a sparse grid near
//! the surface, and its zero set extracted by surface nets. The pieces join
//! with no seams — branching tubes become one membrane, as a neuron's is —
//! and the result is closed, so [`super::simplify::simplify`] can thin it
//! without tearing.
//!
//!     let caps = [Capsule { a: [0.0; 3], b: [5.0, 0.0, 0.0], ra: 0.4, rb: 0.3 }];
//!     let geometry = capsule_union_mesh(&caps, 0.15);

use crate::core::{BufferAttribute, BufferGeometry};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

type P3 = [f64; 3];

/// A capsule: the segment a–b, radius ra at a to rb at b (nm).
#[derive(Clone, Copy, Debug)]
pub struct Capsule {
    pub a: P3,
    pub b: P3,
    pub ra: f64,
    pub rb: f64,
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Capsule {
    /// Signed distance (negative inside).
    pub fn sdf(&self, p: P3) -> f64 {
        let ab = sub(self.b, self.a);
        let l2 = dot(ab, ab);
        let t = if l2 > 0.0 {
            (dot(sub(p, self.a), ab) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q: P3 = std::array::from_fn(|j| self.a[j] + t * ab[j]);
        let d = sub(p, q);
        dot(d, d).sqrt() - (self.ra + t * (self.rb - self.ra))
    }
}

/// A fast hasher for packed grid keys.
#[derive(Default)]
struct KeyHasher(u64);
impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("keys are u64")
    }
    fn write_u64(&mut self, k: u64) {
        self.0 = (k ^ (k >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ (k >> 32);
    }
}
type Grid<V> = HashMap<u64, V, BuildHasherDefault<KeyHasher>>;

const BIAS: i64 = 1 << 20;
fn key(i: [i64; 3]) -> u64 {
    ((i[0] + BIAS) as u64) << 42 | ((i[1] + BIAS) as u64) << 21 | (i[2] + BIAS) as u64
}

/// A surface mesh: positions, unit normals, triangles.
#[derive(Default)]
pub struct Surface {
    pub pos: Vec<P3>,
    pub nor: Vec<P3>,
    pub idx: Vec<u32>,
}

/// The zero set of the capsules' union, on a grid of spacing `h` (any unit,
/// the capsules'): positions, unit normals (outward), triangles.
pub fn surface(caps: &[Capsule], h: f64) -> Surface {
    // the field near the cable: every grid corner within 2h of a capsule's
    // surface or inside it (the rest is outside); long capsules in pieces so
    // their boxes stay tight
    let far = 2.0 * h;
    let mut f: Grid<f32> = Grid::default();
    for c in caps {
        let len = dot(sub(c.b, c.a), sub(c.b, c.a)).sqrt();
        let n = (len / (8.0 * h)).ceil().max(1.0) as usize;
        for k in 0..n {
            let (t0, t1) = (k as f64 / n as f64, (k + 1) as f64 / n as f64);
            let p0: P3 = std::array::from_fn(|j| c.a[j] + t0 * (c.b[j] - c.a[j]));
            let p1: P3 = std::array::from_fn(|j| c.a[j] + t1 * (c.b[j] - c.a[j]));
            let r = c.ra.max(c.rb) + far;
            let lo: [i64; 3] = std::array::from_fn(|j| ((p0[j].min(p1[j]) - r) / h).floor() as i64);
            let hi: [i64; 3] = std::array::from_fn(|j| ((p0[j].max(p1[j]) + r) / h).ceil() as i64);
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        let p = [x as f64 * h, y as f64 * h, z as f64 * h];
                        let d = c.sdf(p);
                        if d < far {
                            let e = f.entry(key([x, y, z])).or_insert(f32::INFINITY);
                            *e = e.min(d as f32);
                        }
                    }
                }
            }
        }
    }
    let val = |i: [i64; 3]| -> f32 {
        f.get(&key(i))
            .copied()
            .unwrap_or(far as f32)
            .min(far as f32)
    };
    let unkey = |k: u64| -> [i64; 3] {
        [
            (k >> 42) as i64 - BIAS,
            ((k >> 21) & 0x1F_FFFF) as i64 - BIAS,
            (k & 0x1F_FFFF) as i64 - BIAS,
        ]
    };
    const CORNERS: [[i64; 3]; 8] = [
        [0, 0, 0],
        [1, 0, 0],
        [0, 1, 0],
        [1, 1, 0],
        [0, 0, 1],
        [1, 0, 1],
        [0, 1, 1],
        [1, 1, 1],
    ];
    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    // one vertex per cell the surface crosses, at the mean of its edges'
    // crossings; its normal the field's gradient there
    let mut keys: Vec<u64> = f.keys().copied().collect();
    keys.sort_unstable();
    let mut vid: Grid<u32> = Grid::default();
    let mut s = Surface::default();
    for &k in &keys {
        let c = unkey(k);
        let v: [f32; 8] =
            std::array::from_fn(|q| val(std::array::from_fn(|j| c[j] + CORNERS[q][j])));
        let inside = v.iter().filter(|x| **x < 0.0).count();
        if inside == 0 || inside == 8 {
            continue;
        }
        let (mut acc, mut n) = ([0.0f64; 3], 0.0);
        for &(a, b) in &EDGES {
            if (v[a] < 0.0) != (v[b] < 0.0) {
                let t = (v[a] / (v[a] - v[b])) as f64;
                for j in 0..3 {
                    acc[j] += CORNERS[a][j] as f64 + t * (CORNERS[b][j] - CORNERS[a][j]) as f64;
                }
                n += 1.0;
            }
        }
        let g: P3 = [
            ((v[1] - v[0]) + (v[3] - v[2]) + (v[5] - v[4]) + (v[7] - v[6])) as f64,
            ((v[2] - v[0]) + (v[3] - v[1]) + (v[6] - v[4]) + (v[7] - v[5])) as f64,
            ((v[4] - v[0]) + (v[5] - v[1]) + (v[6] - v[2]) + (v[7] - v[3])) as f64,
        ];
        let gl = dot(g, g).sqrt().max(1e-12);
        vid.insert(k, s.pos.len() as u32);
        s.pos
            .push(std::array::from_fn(|j| (c[j] as f64 + acc[j] / n) * h));
        s.nor.push(g.map(|x| x / gl));
    }
    // one quad per grid edge the surface crosses, joining the four cells
    // around it, facing out (along the gradient)
    for &k in &keys {
        let c = unkey(k);
        let v0 = val(c);
        for axis in 0..3 {
            let mut c1 = c;
            c1[axis] += 1;
            if (v0 < 0.0) == (val(c1) < 0.0) {
                continue;
            }
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            let cell = |du: i64, dw: i64| {
                let mut q = c;
                q[u] -= du;
                q[w] -= dw;
                vid.get(&key(q)).copied()
            };
            let (Some(a), Some(b), Some(cc), Some(d)) =
                (cell(0, 0), cell(1, 0), cell(1, 1), cell(0, 1))
            else {
                continue;
            };
            let mut quad = [a, b, cc, d];
            // facing: the triangle's normal along the field's gradient
            let p = |i: u32| s.pos[i as usize];
            let nrm = cross(sub(p(quad[1]), p(quad[0])), sub(p(quad[2]), p(quad[0])));
            let gsum: P3 =
                std::array::from_fn(|j| quad.iter().map(|&i| s.nor[i as usize][j]).sum());
            if dot(nrm, gsum) < 0.0 {
                quad.reverse();
            }
            s.idx
                .extend([quad[0], quad[1], quad[2], quad[0], quad[2], quad[3]]);
        }
    }
    s
}

/// [`surface`] as a `BufferGeometry` (position, normal, index), the
/// threers form, ready for [`super::simplify::simplify`] or a mesh.
pub fn capsule_union_mesh(caps: &[Capsule], h: f64) -> BufferGeometry {
    let s = surface(caps, h);
    let mut g = BufferGeometry::new();
    g.set_attribute(
        "position",
        BufferAttribute::new(s.pos.iter().flat_map(|p| p.map(|v| v as f32)).collect(), 3),
    );
    g.set_attribute(
        "normal",
        BufferAttribute::new(s.nor.iter().flat_map(|p| p.map(|v| v as f32)).collect(), 3),
    );
    g.set_index(s.idx);
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges_closed(idx: &[u32]) -> bool {
        let mut e: HashMap<(u32, u32), u32> = HashMap::new();
        for t in idx.chunks(3) {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *e.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        e.values().all(|&c| c == 2)
    }

    #[test]
    fn a_tapered_capsule_is_closed_and_on_its_radius() {
        let caps = [Capsule {
            a: [0.0; 3],
            b: [5.0, 0.0, 0.0],
            ra: 0.5,
            rb: 0.3,
        }];
        let s = surface(&caps, 0.12);
        assert!(!s.idx.is_empty() && edges_closed(&s.idx));
        for p in &s.pos {
            assert!(caps[0].sdf(*p).abs() < 0.12);
        }
        // outward: the normal points away from the axis
        for (p, n) in s.pos.iter().zip(&s.nor) {
            if p[0] > 0.5 && p[0] < 4.5 {
                assert!(p[1] * n[1] + p[2] * n[2] > 0.0);
            }
        }
    }

    #[test]
    fn a_branch_joins_its_parent_into_one_closed_surface() {
        let caps = [
            Capsule {
                a: [0.0; 3],
                b: [6.0, 0.0, 0.0],
                ra: 0.4,
                rb: 0.4,
            },
            Capsule {
                a: [3.0, 0.0, 0.0],
                b: [3.0, 4.0, 0.0],
                ra: 0.3,
                rb: 0.3,
            },
        ];
        let g = capsule_union_mesh(&caps, 0.12);
        assert!(edges_closed(g.index.as_ref().unwrap()));
        assert_eq!(
            g.get_attribute("normal").unwrap().array.len(),
            g.get_attribute("position").unwrap().array.len()
        );
    }
}
