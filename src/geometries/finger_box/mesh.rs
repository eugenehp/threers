//! Meshes of box parts. A part is meshed once in its own flat coordinates,
//! `(u, v)` and `d` into the board, cut into columns where it bends so
//! every vertex can follow the bend, and then placed: a flat board through
//! a fixed frame, a strip through its bend, finished or part way
//! ([`BentMesh`]).

use crate::core::{BufferAttribute, BufferGeometry};

use super::wrap::{BentPath, Wrap};
use super::{bounds2, clip_rect, plane_axes, signed_area, BoxPart, Placement, PlanarRegion, EPS};

/// What a vertex's normal is, in the part's own terms.
#[derive(Clone, Copy, Debug)]
enum Facing {
    /// On a face: +1 the outside one, -1 the inside one.
    Face(f64),
    /// On an edge: the outward direction in the `(u, v)` plane.
    Edge([f64; 2]),
}

/// Triangles in the part's own coordinates, three vertices each.
#[derive(Clone, Debug, Default)]
struct Local {
    pos: Vec<[f64; 3]>,
    facing: Vec<Facing>,
}

/// A frame to place a local mesh through.
trait Frame {
    fn world(&self, u: f64, v: f64, d: f64) -> [f64; 3];
    /// Out of the outside face at `u`.
    fn outward(&self, u: f64) -> [f64; 3];
    /// The part's `u` direction at `u`; `v` is `up`.
    fn along(&self, u: f64) -> [f64; 3];
    fn up(&self) -> [f64; 3];
}

struct Flat {
    normal: usize,
    top: f64,
}

impl Frame for Flat {
    fn world(&self, x: f64, y: f64, d: f64) -> [f64; 3] {
        let (u, v) = plane_axes(self.normal);
        let mut w = [0.0; 3];
        w[u] = x;
        w[v] = y;
        w[self.normal] = self.top - d;
        w
    }
    fn outward(&self, _: f64) -> [f64; 3] {
        unit(self.normal)
    }
    fn along(&self, _: f64) -> [f64; 3] {
        unit(plane_axes(self.normal).0)
    }
    fn up(&self) -> [f64; 3] {
        unit(plane_axes(self.normal).1)
    }
}

impl Frame for Wrap {
    fn world(&self, x: f64, y: f64, d: f64) -> [f64; 3] {
        Wrap::world(self, x, y, d)
    }
    fn outward(&self, x: f64) -> [f64; 3] {
        Wrap::outward(self, x)
    }
    fn along(&self, x: f64) -> [f64; 3] {
        self.tangent(x)
    }
    fn up(&self) -> [f64; 3] {
        [0.0, 1.0, 0.0]
    }
}

impl Frame for BentPath<'_> {
    fn world(&self, x: f64, y: f64, d: f64) -> [f64; 3] {
        BentPath::world(self, x, y, d)
    }
    fn outward(&self, x: f64) -> [f64; 3] {
        BentPath::outward(self, x)
    }
    fn along(&self, x: f64) -> [f64; 3] {
        self.tangent(x)
    }
    fn up(&self) -> [f64; 3] {
        [0.0, 1.0, 0.0]
    }
}

fn unit(k: usize) -> [f64; 3] {
    let mut e = [0.0; 3];
    e[k] = 1.0;
    e
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn oriented(ring: &[[f64; 2]], ccw: bool) -> Vec<[f64; 2]> {
    let mut r = ring.to_vec();
    if (signed_area(&r) > 0.0) != ccw {
        r.reverse();
    }
    r
}

/// The regions extruded `thickness` into the board. `breaks` are the `u`
/// where the part may bend: faces are cut into columns between them and
/// edges get a vertex at each.
fn build(regions: &[PlanarRegion], thickness: f64, breaks: &[f64]) -> Local {
    let mut out = Local::default();
    let pieces: Vec<PlanarRegion> = if breaks.len() < 2 {
        regions.to_vec()
    } else {
        let b = bounds2(regions);
        breaks
            .windows(2)
            .flat_map(|w| clip_rect(regions, [w[0], b[0][1] - 1.0], [w[1], b[1][1] + 1.0]))
            .collect()
    };
    for r in &pieces {
        let outer = oriented(&r.outer, true);
        let holes: Vec<_> = r.holes.iter().map(|h| oriented(h, false)).collect();
        let tris = crate::math::triangulate_polygon(&outer, &holes);
        let pts: Vec<[f64; 2]> = outer
            .iter()
            .chain(holes.iter().flatten())
            .copied()
            .collect();
        for (d, sign) in [(0.0, 1.0), (thickness, -1.0)] {
            for t in &tris {
                for i in t {
                    let p = pts[*i as usize];
                    out.pos.push([p[0], p[1], d]);
                    out.facing.push(Facing::Face(sign));
                }
            }
        }
    }
    // Material on the left of every edge, so (dv, -du) points out of it.
    for r in regions {
        let outer = oriented(&r.outer, true);
        let holes: Vec<_> = r.holes.iter().map(|h| oriented(h, false)).collect();
        for ring in std::iter::once(&outer).chain(holes.iter()) {
            for k in 0..ring.len() {
                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                let (du, dv) = (b[0] - a[0], b[1] - a[1]);
                let len = du.hypot(dv);
                if len < EPS {
                    continue;
                }
                let n2 = Facing::Edge([dv / len, -du / len]);
                // A vertex wherever the edge crosses a bend.
                let (lo, hi) = (a[0].min(b[0]), a[0].max(b[0]));
                let mut ts = vec![0.0, 1.0];
                if du.abs() > EPS {
                    ts.extend(
                        breaks
                            .iter()
                            .filter(|&&x| x > lo + EPS && x < hi - EPS)
                            .map(|&x| (x - a[0]) / du),
                    );
                }
                ts.sort_by(f64::total_cmp);
                for w in ts.windows(2) {
                    let p = |t: f64, d: f64| [a[0] + du * t, a[1] + dv * t, d];
                    let (a0, b0) = (p(w[0], 0.0), p(w[1], 0.0));
                    let (a1, b1) = (p(w[0], thickness), p(w[1], thickness));
                    for q in [a0, b0, b1, a0, b1, a1] {
                        out.pos.push(q);
                        out.facing.push(n2);
                    }
                }
            }
        }
    }
    out
}

/// Places a local mesh: positions and normals through the frame, each
/// triangle wound to face the way its normals do.
fn place(local: &Local, frame: &dyn Frame) -> BufferGeometry {
    let up = frame.up();
    let normal = |p: [f64; 3], f: Facing| match f {
        Facing::Face(s) => frame.outward(p[0]).map(|c| c * s),
        Facing::Edge(n) => {
            let t = frame.along(p[0]);
            [0, 1, 2].map(|k| t[k] * n[0] + up[k] * n[1])
        }
    };
    let mut position = Vec::with_capacity(local.pos.len() * 3);
    let mut normals = Vec::with_capacity(local.pos.len() * 3);
    for (tri, fac) in local
        .pos
        .as_chunks::<3>()
        .0
        .iter()
        .zip(local.facing.as_chunks::<3>().0)
    {
        let w = [0, 1, 2].map(|k| frame.world(tri[k][0], tri[k][1], tri[k][2]));
        let n = [0, 1, 2].map(|k| normal(tri[k], fac[k]));
        let e1 = [0, 1, 2].map(|k| w[1][k] - w[0][k]);
        let e2 = [0, 1, 2].map(|k| w[2][k] - w[0][k]);
        let c = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let facing = [0, 1, 2].map(|k| n[0][k] + n[1][k] + n[2][k]);
        let order = if dot(c, facing) < 0.0 {
            [0, 2, 1]
        } else {
            [0, 1, 2]
        };
        for k in order {
            position.extend(w[k].map(|x| x as f32));
            normals.extend(n[k].map(|x| x as f32));
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(position, 3));
    g.set_attribute("normal", BufferAttribute::new(normals, 3));
    g
}

/// The hinge's cuts as a line list on both faces, a hair off each.
fn place_lines(lines: &[Vec<[f64; 2]>], thickness: f64, frame: &dyn Frame) -> BufferGeometry {
    let lift = 0.05;
    let mut position = Vec::new();
    for line in lines {
        for pair in line.windows(2) {
            for d in [-lift, thickness + lift] {
                for q in pair {
                    position.extend(frame.world(q[0], q[1], d).map(|c| c as f32));
                }
            }
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(position, 3));
    g
}

pub(super) fn part_geometry(p: &BoxPart) -> BufferGeometry {
    match &p.place {
        Placement::Flat { normal, min, max } => {
            let frame = Flat {
                normal: *normal,
                top: max[*normal],
            };
            place(&build(&p.regions, max[*normal] - min[*normal], &[]), &frame)
        }
        Placement::Wrapped(w) => place(&build(&p.regions, w.thickness, &w.breakpoints()), w),
    }
}

pub(super) fn lines_geometry(p: &BoxPart) -> Option<BufferGeometry> {
    if p.lines.is_empty() {
        return None;
    }
    Some(match &p.place {
        Placement::Flat { normal, max, .. } => {
            let frame = Flat {
                normal: *normal,
                top: max[*normal],
            };
            place_lines(&p.lines, p.thickness, &frame)
        }
        Placement::Wrapped(w) => place_lines(&p.lines, p.thickness, w),
    })
}

/// A bent strip's mesh, built once and placed at any stage of its bending
/// ([`Wrap::bent`]): from a flat strip out along the back, through each
/// corner in turn, to the box.
#[derive(Clone, Debug)]
pub struct BentMesh {
    local: Local,
    lines: Vec<Vec<[f64; 2]>>,
    wrap: Wrap,
}

impl BentMesh {
    /// For a bent part; `None` for a flat one.
    pub fn new(p: &BoxPart) -> Option<BentMesh> {
        let Placement::Wrapped(w) = &p.place else {
            return None;
        };
        Some(BentMesh {
            local: build(&p.regions, w.thickness, &w.breakpoints()),
            lines: p.lines.clone(),
            wrap: w.clone(),
        })
    }

    /// The strip bent as far as `bend`, 0 flat to 1 the box.
    pub fn geometry(&self, bend: f64) -> BufferGeometry {
        place(&self.local, &self.wrap.bent(bend))
    }

    /// Its hinge cuts, bent as far as `bend`.
    pub fn lines_geometry(&self, bend: f64) -> BufferGeometry {
        place_lines(&self.lines, self.wrap.thickness, &self.wrap.bent(bend))
    }
}
