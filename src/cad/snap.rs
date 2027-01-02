//! Finding the point of a model a pointer means: a corner, the middle of an
//! edge, the centre of a hole, a place along an edge or on a face.

#[cfg(feature = "brep-kernel")]
use super::vec3::norm;
use super::vec3::{add, cross, dist, dot, normalize, scale, sub, V3};
use crate::cameras::Camera;
use crate::core::BufferGeometry;
use crate::geometries::EdgesGeometry;
use crate::math::Matrix4;

/// What a [`Snap`] is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapKind {
    /// Where edges end.
    Vertex,
    /// The middle of an edge.
    Midpoint,
    /// The centre of a round edge.
    Center,
    /// Along an edge.
    Edge,
    /// Level with the point being measured from, along x, y or z.
    Axis(usize),
    Face,
    /// The working plane's grid.
    Grid,
}

/// The point a pointer means.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snap {
    pub kind: SnapKind,
    pub point: V3,
    /// Out of the face, for one on a face.
    pub normal: Option<V3>,
    /// The edge or face it is on, by its number in the solid it came from.
    /// For a mesh, the edge or triangle.
    pub edge: Option<usize>,
    pub face: Option<usize>,
}

/// What to snap to, and how near.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapOptions {
    /// Pixels from the pointer.
    pub reach: f32,
    pub vertices: bool,
    pub midpoints: bool,
    pub centers: bool,
    pub edges: bool,
    pub faces: bool,
    /// Points hidden behind the model too.
    pub through: bool,
    /// The point being measured or drawn from: places straight along an axis
    /// from it are offered.
    pub from: Option<V3>,
    /// Where nothing else is under the pointer: a plane, by its origin and
    /// two directions, and the spacing of the grid on it.
    pub grid: Option<([V3; 3], f64)>,
}

impl Default for SnapOptions {
    fn default() -> Self {
        Self {
            reach: 10.0,
            vertices: true,
            midpoints: true,
            centers: true,
            edges: true,
            faces: true,
            through: false,
            from: None,
            grid: None,
        }
    }
}

struct Line {
    points: Vec<V3>,
    edge: usize,
    /// Centre, for one that is part of a circle.
    center: Option<V3>,
    closed: bool,
}

/// A model's points, edges and faces, ready to be pointed at.
#[derive(Default)]
pub struct SnapSet {
    vertices: Vec<V3>,
    lines: Vec<Line>,
    triangles: Vec<([V3; 3], usize)>,
}

impl SnapSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a solid's own corners, edges and faces.
    #[cfg(feature = "brep-kernel")]
    pub fn add_body(&mut self, body: &crate::brep::Body, tolerance: f64) {
        let mut ends = std::collections::BTreeSet::new();
        for (i, e) in body.edges().iter().enumerate() {
            let points: Vec<V3> = e.vertices.iter().map(|&v| body.vertices()[v]).collect();
            if !e.closed {
                ends.extend([e.vertices[0], e.vertices[e.vertices.len() - 1]]);
            }
            self.lines.push(Line {
                center: circle_of(&points, tolerance).map(|c| c.0),
                points,
                edge: i,
                closed: e.closed,
            });
        }
        self.vertices
            .extend(ends.iter().map(|&v| body.vertices()[v]));
        let (mesh, _, face) = body.tessellate_faces(tolerance);
        let first = self.triangles.len();
        self.triangles
            .extend(triangles(&mesh, &Matrix4::identity()));
        for (t, f) in self.triangles[first..].iter_mut().zip(face) {
            t.1 = f as usize;
        }
    }

    /// Adds a mesh where `world` puts it: the edges where it turns by more
    /// than `crease` radians, their ends and its triangles.
    pub fn add_mesh(&mut self, mesh: &BufferGeometry, world: &Matrix4, crease: f32) {
        self.triangles.extend(triangles(mesh, world));
        let edges = EdgesGeometry::new(mesh, crease);
        let at: Vec<V3> = edges
            .positions()
            .into_iter()
            .flatten()
            .map(|p| to(p.apply_matrix4(world)))
            .collect();
        let mut seen = std::collections::HashSet::new();
        for (i, p) in at.as_chunks::<2>().0.iter().enumerate() {
            for q in p {
                if seen.insert(q.map(|c| (c * 1e5).round() as i64)) {
                    self.vertices.push(*q);
                }
            }
            self.lines.push(Line {
                points: p.to_vec(),
                edge: i,
                center: None,
                closed: false,
            });
        }
    }

    /// What the pointer means, `x` and `y` pixels from the top left of a view
    /// `width` by `height`.
    ///
    /// Corners, middles and centres come before edges, edges before the axes
    /// through [`SnapOptions::from`], and those before faces and the grid.
    pub fn pick(
        &self,
        camera: &dyn Camera,
        (width, height): (u32, u32),
        (x, y): (f32, f32),
        options: &SnapOptions,
    ) -> Option<Snap> {
        let screen = camera.projector(width, height);
        let pointer = [x as f64, y as f64];
        let place = |p: V3| screen.screen(from(p)).map(|s| [s.x as f64, s.y as f64]);
        let (origin, way) = ray(camera, (width, height), (x, y))?;
        let hit = self.hit(origin, way);
        let reach = options.reach as f64;
        // Hidden: another surface is well in front, seen from the camera.
        let seen = |p: V3| {
            if options.through {
                return true;
            }
            let (o, d) = match place(p)
                .and_then(|s| ray(camera, (width, height), (s[0] as f32, s[1] as f32)))
            {
                Some(r) => r,
                None => return false,
            };
            let far = dot(sub(p, o), d);
            self.hit(o, d).is_none_or(|h| h.0 >= far * (1.0 - 2e-3))
        };
        let off = |p: V3| place(p).map(|s| (s[0] - pointer[0]).hypot(s[1] - pointer[1]));

        let mut points: Vec<(f64, Snap)> = Vec::new();
        let mut offer = |kind, point, edge| {
            if let Some(d) = off(point).filter(|&d| d <= reach) {
                let snap = Snap {
                    kind,
                    point,
                    normal: None,
                    edge,
                    face: None,
                };
                points.push((d, snap));
            }
        };
        if options.vertices {
            for &v in &self.vertices {
                offer(SnapKind::Vertex, v, None);
            }
        }
        for l in &self.lines {
            if options.midpoints && !l.closed {
                offer(SnapKind::Midpoint, middle(&l.points), Some(l.edge));
            }
            if let (true, Some(c)) = (options.centers, l.center) {
                offer(SnapKind::Center, c, Some(l.edge));
            }
        }
        // The nearest; a corner where two are as near as makes no odds.
        let rank = |k: SnapKind| (k != SnapKind::Vertex) as u8;
        points.sort_by(|a, b| {
            let near = |d: f64| (d / 2.0).floor();
            near(a.0)
                .total_cmp(&near(b.0))
                .then(rank(a.1.kind).cmp(&rank(b.1.kind)))
                .then(a.0.total_cmp(&b.0))
        });
        // A centre is in the air of its hole, and never hidden by the rim.
        if let Some((_, s)) = points
            .iter()
            .find(|(_, s)| s.kind == SnapKind::Center || seen(s.point))
        {
            return Some(*s);
        }

        if options.edges {
            let mut best: Vec<(f64, Snap)> = Vec::new();
            for l in &self.lines {
                for w in l.points.windows(2) {
                    let (Some(a), Some(b)) = (place(w[0]), place(w[1])) else {
                        continue;
                    };
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let q = d[0] * d[0] + d[1] * d[1];
                    let t = ((pointer[0] - a[0]) * d[0] + (pointer[1] - a[1]) * d[1])
                        / q.max(f64::MIN_POSITIVE);
                    let t = t.clamp(0.0, 1.0);
                    let near = (a[0] + d[0] * t - pointer[0]).hypot(a[1] + d[1] * t - pointer[1]);
                    if near > reach {
                        continue;
                    }
                    // The share along it in space, which perspective makes
                    // another than that on the screen.
                    let point = nearest_to_ray(w[0], w[1], origin, way);
                    let snap = Snap {
                        kind: SnapKind::Edge,
                        point,
                        normal: None,
                        edge: Some(l.edge),
                        face: None,
                    };
                    best.push((near, snap));
                }
            }
            best.sort_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, s)) = best.iter().find(|(_, s)| seen(s.point)) {
                return Some(*s);
            }
        }

        if let Some(f) = options.from {
            let along = |k: usize| {
                let mut axis = [0.0; 3];
                axis[k] = 1.0;
                let span = 1e4 * (1.0 + dist(f, origin));
                let ends = [span, -span].map(|s| add(f, scale(axis, s)));
                let p = nearest_to_ray(ends[0], ends[1], origin, way);
                let d = off(p).filter(|&d| d <= reach)?;
                Some((d, k, p))
            };
            let best = (0..3).filter_map(along).min_by(|a, b| a.0.total_cmp(&b.0));
            // On the point itself all three are.
            if let Some((_, k, point)) =
                best.filter(|b| off(f).is_none_or(|d| d > 2.0 * reach) && dist(b.2, f) > 0.0)
            {
                return Some(Snap {
                    kind: SnapKind::Axis(k),
                    point,
                    normal: None,
                    edge: None,
                    face: None,
                });
            }
        }

        if let (true, Some((t, i))) = (options.faces, hit) {
            let (tri, face) = &self.triangles[i];
            return Some(Snap {
                kind: SnapKind::Face,
                point: add(origin, scale(way, t)),
                normal: normalize(cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]))),
                edge: None,
                face: Some(*face),
            });
        }

        let ([o, u, v], step) = options.grid?;
        let n = normalize(cross(u, v))?;
        let t = dot(sub(o, origin), n) / dot(way, n);
        if !(t.is_finite() && t > 0.0) {
            return None;
        }
        let d = sub(add(origin, scale(way, t)), o);
        let on = |axis: V3| {
            let s = dot(d, axis) / dot(axis, axis);
            if step > 0.0 {
                (s / step).round() * step
            } else {
                s
            }
        };
        Some(Snap {
            kind: SnapKind::Grid,
            point: add(o, add(scale(u, on(u)), scale(v, on(v)))),
            normal: Some(n),
            edge: None,
            face: None,
        })
    }

    /// How far along a ray the first surface is, and which triangle.
    fn hit(&self, o: V3, d: V3) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for (i, (t, _)) in self.triangles.iter().enumerate() {
            let (e, f) = (sub(t[1], t[0]), sub(t[2], t[0]));
            let p = cross(d, f);
            let det = dot(e, p);
            if det == 0.0 {
                continue;
            }
            let s = sub(o, t[0]);
            let u = dot(s, p) / det;
            let q = cross(s, e);
            let v = dot(d, q) / det;
            let far = dot(f, q) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && far > 0.0 && best.is_none_or(|b| far < b.0) {
                best = Some((far, i));
            }
        }
        best
    }
}

pub(super) fn to(p: crate::math::Vector3) -> V3 {
    [p.x as f64, p.y as f64, p.z as f64]
}

pub(super) fn from(p: V3) -> crate::math::Vector3 {
    crate::math::Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

/// A mesh's triangles where `world` puts them, each with its number.
pub(super) fn triangles(mesh: &BufferGeometry, world: &Matrix4) -> Vec<([V3; 3], usize)> {
    let at: Vec<V3> = mesh
        .positions()
        .into_iter()
        .flatten()
        .map(|p| to(p.apply_matrix4(world)))
        .collect();
    let index: Vec<usize> = match &mesh.index {
        Some(i) => i.iter().map(|&i| i as usize).collect(),
        None => (0..at.len()).collect(),
    };
    index
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let p = |k: usize| at.get(t[k]).copied();
            Some(([p(0)?, p(1)?, p(2)?], i))
        })
        .collect()
}

/// The ray through a pixel: from where, and which way.
fn ray(camera: &dyn Camera, size: (u32, u32), (x, y): (f32, f32)) -> Option<(V3, V3)> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    let view = camera.projection_matrix().multiply(&camera.view_matrix());
    // In 64 bits: a far plane a long way off leaves nothing of 32.
    let m = view.elements.map(|e| e as f64);
    let inverse = invert(&m)?;
    let ndc = [
        x as f64 / size.0 as f64 * 2.0 - 1.0,
        1.0 - y as f64 / size.1 as f64 * 2.0,
    ];
    let back = |z: f64| {
        let v = [ndc[0], ndc[1], z, 1.0];
        let row = |r: usize| (0..4).map(|c| inverse[c * 4 + r] * v[c]).sum::<f64>();
        let w = row(3);
        [row(0) / w, row(1) / w, row(2) / w]
    };
    let (near, far) = (back(0.0), back(0.5));
    Some((near, normalize(sub(far, near))?))
}

/// The inverse of a column-major 4 by 4.
fn invert(m: &[f64; 16]) -> Option<[f64; 16]> {
    let mut a = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            a[r][c] = m[c * 4 + r];
        }
        a[r][4 + r] = 1.0;
    }
    for c in 0..4 {
        let p = (c..4).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        a.swap(c, p);
        let d = a[c][c];
        if d == 0.0 || !d.is_finite() {
            return None;
        }
        a[c].iter_mut().for_each(|x| *x /= d);
        let row = a[c];
        for (r, other) in a.iter_mut().enumerate() {
            if r != c {
                let k = other[c];
                other.iter_mut().zip(row).for_each(|(x, y)| *x -= k * y);
            }
        }
    }
    Some(std::array::from_fn(|i| a[i % 4][4 + i / 4]))
}

/// The point of a segment nearest a ray.
fn nearest_to_ray(a: V3, b: V3, o: V3, d: V3) -> V3 {
    let e = sub(b, a);
    let r = sub(a, o);
    let (ee, ed, er, dr) = (dot(e, e), dot(e, d), dot(e, r), dot(d, r));
    let det = ee - ed * ed;
    let t = if det > 1e-12 * ee {
        (ed * dr - er) / det
    } else {
        0.0
    };
    add(a, scale(e, t.clamp(0.0, 1.0)))
}

/// Halfway along a line of points.
fn middle(p: &[V3]) -> V3 {
    let total: f64 = p.windows(2).map(|w| dist(w[0], w[1])).sum();
    let mut left = total / 2.0;
    for w in p.windows(2) {
        let l = dist(w[0], w[1]);
        if left <= l && l > 0.0 {
            return add(w[0], scale(sub(w[1], w[0]), left / l));
        }
        left -= l;
    }
    p[0]
}

/// The centre, axis and radius of the circle points are on, if they are on
/// one.
#[cfg(feature = "brep-kernel")]
pub(super) fn circle_of(p: &[V3], within: f64) -> Option<(V3, V3, f64)> {
    let n = if p.len() > 3 && dist(p[0], p[p.len() - 1]) == 0.0 {
        p.len() - 1
    } else {
        p.len()
    };
    if n < 4 {
        return None;
    }
    let (a, b, c) = (p[0], p[n / 3], p[2 * n / 3]);
    let (u, v) = (sub(b, a), sub(c, a));
    let w = cross(u, v);
    let ww = dot(w, w);
    if ww <= 1e-18 * dot(u, u) * dot(v, v) {
        return None;
    }
    let k = add(
        scale(cross(v, w), -dot(u, u)),
        scale(cross(w, u), -dot(v, v)),
    );
    let center = add(a, scale(k, -1.0 / (2.0 * ww)));
    let axis = scale(w, 1.0 / ww.sqrt());
    let radius = dist(a, center);
    p[..n]
        .iter()
        .all(|&q| {
            let d = sub(q, center);
            (norm(d) - radius).abs() <= within && dot(d, axis).abs() <= within
        })
        .then_some((center, axis, radius))
}
