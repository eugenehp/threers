//! A model cut open by a plane that can be dragged: the near side hidden and
//! the cut filled in.

use super::snap::{from, triangles};
use super::vec3::{add, cross, dist, dot, normalize, scale, sub, V3};
use crate::core::{BufferAttribute, BufferGeometry, Mesh, Object3D, ObjectId, ObjectKind};
use crate::curves::shapes::earcut;
use crate::materials::Material;
use crate::math::{Matrix4, Plane};
use crate::Scene;
use std::collections::HashMap;

/// Where a plane cuts a closed mesh.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cut {
    /// Closed outlines, the solid to the left seen from the side cut away.
    pub outlines: Vec<Vec<V3>>,
    /// The filled cut, facing the side cut away.
    pub cap: Vec<[V3; 3]>,
    /// The cut's area.
    pub area: f64,
    normal: V3,
}

/// Cuts a mesh, where `world` puts it, by the plane through `origin` whose
/// `normal` points at what is kept.
///
/// Costs one pass over the triangles, so that it can follow a drag. An
/// outline that does not close, as an open mesh gives, is left out.
pub fn cut(mesh: &BufferGeometry, world: &Matrix4, origin: V3, normal: V3) -> Cut {
    let Some(n) = normalize(normal) else {
        return Cut::default();
    };
    let out = scale(n, -1.0);
    // Points are one where they are in one place: faces that meet at a crease
    // each have their own.
    let mut ids: HashMap<[u64; 3], usize> = HashMap::new();
    let mut above: Vec<f64> = Vec::new();
    let mut at: Vec<V3> = Vec::new();
    let mut id = |p: V3| {
        *ids.entry(p.map(|c| (c + 0.0).to_bits()))
            .or_insert_with(|| {
                at.push(p);
                above.push(dot(sub(p, origin), n));
                at.len() - 1
            })
    };
    // Every crossed edge's point, each going on to the next. A point on the
    // plane counts as above it, so that each triangle is crossed twice or not
    // at all.
    type Side = (usize, usize);
    let mut next: HashMap<Side, Vec<Side>> = HashMap::new();
    let corners: Vec<[usize; 3]> = triangles(mesh, world)
        .iter()
        .map(|(t, _)| t.map(&mut id))
        .collect();
    let up = |i: usize| above[i] >= 0.0;
    for t in &corners {
        let (mut enter, mut leave) = (None, None);
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if up(a) != up(b) {
                let side = (a.min(b), a.max(b));
                if up(b) {
                    enter = Some(side);
                } else {
                    leave = Some(side);
                }
            }
        }
        if let (Some(a), Some(b)) = (leave, enter) {
            next.entry(b).or_default().push(a);
        }
    }
    let point = |s: Side| {
        let (a, b) = (above[s.0], above[s.1]);
        add(at[s.0], scale(sub(at[s.1], at[s.0]), a / (a - b)))
    };
    let mut starts: Vec<Side> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut outlines: Vec<Vec<V3>> = Vec::new();
    let mut open: Vec<Vec<V3>> = Vec::new();
    for s in starts {
        while let Some(mut to) = next.get_mut(&s).and_then(Vec::pop) {
            let mut ring = vec![point(s)];
            let closed = loop {
                if to == s {
                    break true;
                }
                ring.push(point(to));
                match next.get_mut(&to).and_then(Vec::pop) {
                    Some(n) => to = n,
                    None => break false,
                }
            };
            if closed {
                outlines.push(ring);
            } else {
                open.push(ring);
            }
        }
    }
    // Pieces that stop where the mesh has a seam, its two sides a rounding
    // apart, go on with the piece that starts there.
    let size = at.iter().flatten().fold(0.0f64, |a, c| a.max(c.abs()));
    let seam = 1e-5 * size;
    while let Some(mut ring) = open.pop() {
        while dist(ring[ring.len() - 1], ring[0]) > seam || ring.len() < 3 {
            let end = ring[ring.len() - 1];
            let next = (0..open.len())
                .map(|i| (dist(open[i][0], end), i))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|n| n.0 <= seam);
            let Some((_, i)) = next else {
                ring.clear();
                break;
            };
            ring.extend(open.swap_remove(i));
        }
        outlines.push(ring);
    }
    for ring in &mut outlines {
        ring.dedup_by(|a, b| dist(*a, *b) <= 1e-9 * size);
        while ring.len() > 1 && dist(ring[0], ring[ring.len() - 1]) <= seam.min(1e-6 * size) {
            ring.pop();
        }
    }
    outlines.retain(|r| r.len() > 2);

    // Flat, seen from the side cut away.
    let Some(x) = normalize(cross(
        if out[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        },
        out,
    )) else {
        return Cut::default();
    };
    let y = cross(out, x);
    let flat: Vec<Vec<[f64; 2]>> = outlines
        .iter()
        .map(|r| {
            r.iter()
                .map(|&p| [dot(sub(p, origin), x), dot(sub(p, origin), y)])
                .collect()
        })
        .collect();
    let areas: Vec<f64> = flat.iter().map(|r| area(r)).collect();
    let mut result = Cut {
        area: areas.iter().sum(),
        normal: out,
        ..Cut::default()
    };
    // Each hole goes with the smallest outline round it.
    let mut holes: Vec<Vec<usize>> = vec![Vec::new(); flat.len()];
    for h in (0..flat.len()).filter(|&i| areas[i] < 0.0) {
        let round = (0..flat.len())
            .filter(|&o| areas[o] > -areas[h] && within(flat[h][0], &flat[o]))
            .min_by(|&a, &b| areas[a].total_cmp(&areas[b]));
        if let Some(o) = round {
            holes[o].push(h);
        }
    }
    for o in (0..flat.len()).filter(|&i| areas[i] > 0.0) {
        let mut data: Vec<f64> = Vec::new();
        let mut p: Vec<V3> = Vec::new();
        let mut start = Vec::new();
        for (k, &r) in std::iter::once(&o).chain(&holes[o]).enumerate() {
            if k > 0 {
                start.push(p.len());
            }
            data.extend(flat[r].iter().flatten());
            p.extend(&outlines[r]);
        }
        for t in earcut::triangulate(&data, &start, 2).as_chunks::<3>().0 {
            let t = t.map(|i| p[i as usize]);
            let faces = dot(cross(sub(t[1], t[0]), sub(t[2], t[0])), out);
            result
                .cap
                .push(if faces < 0.0 { [t[0], t[2], t[1]] } else { t });
        }
    }
    result.outlines = outlines;
    result
}

fn area(r: &[[f64; 2]]) -> f64 {
    let turn = |i: usize| {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        a[0] * b[1] - a[1] * b[0]
    };
    (0..r.len()).map(turn).sum::<f64>() / 2.0
}

fn within(p: [f64; 2], r: &[[f64; 2]]) -> bool {
    let mut odd = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            odd = !odd;
        }
    }
    odd
}

impl Cut {
    /// The filled cut as a mesh.
    pub fn geometry(&self) -> BufferGeometry {
        let mut p: Vec<f32> = Vec::with_capacity(self.cap.len() * 9);
        let mut n: Vec<f32> = Vec::with_capacity(self.cap.len() * 9);
        for q in self.cap.iter().flatten() {
            p.extend(q.map(|c| c as f32));
            n.extend(self.normal.map(|c| c as f32));
        }
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(p, 3));
        g.set_attribute("normal", BufferAttribute::new(n, 3));
        g
    }

    /// The angle [`hatch`](Self::hatch) takes for lines along `way`.
    #[cfg(feature = "brep-kernel")]
    pub(super) fn angle_of(&self, way: V3) -> f64 {
        let x = if self.normal[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let x = cross(x, self.normal);
        // Both a little short of unit length, by the same.
        dot(way, cross(self.normal, x)).atan2(dot(way, x))
    }

    /// The parallel lines a drawing fills a cut with, `spacing` apart and
    /// turned by `angle` radians.
    pub fn hatch(&self, spacing: f64, angle: f64) -> Vec<[V3; 2]> {
        let mut out = Vec::new();
        let (Some(first), true) = (self.outlines.first(), spacing > 0.0) else {
            return out;
        };
        let origin = first[0];
        let Some(x) = normalize(cross(
            if self.normal[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            },
            self.normal,
        )) else {
            return out;
        };
        let y = cross(self.normal, x);
        let (s, c) = angle.sin_cos();
        let u = add(scale(x, c), scale(y, s));
        let v = cross(self.normal, u);
        // From the plane's own zero, so that the lines stay as it moves.
        let zero = dot(origin, v);
        let flat: Vec<Vec<[f64; 2]>> = self
            .outlines
            .iter()
            .map(|r| {
                r.iter()
                    .map(|&p| [dot(sub(p, origin), u), dot(p, v)])
                    .collect()
            })
            .collect();
        let (lo, hi) = flat
            .iter()
            .flatten()
            .fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
        let lines = (hi - lo) / spacing;
        if !lines.is_finite() || lines > 1e5 {
            return out;
        }
        let mut k = (lo / spacing).ceil();
        while k * spacing <= hi {
            let h = k * spacing;
            let mut hits: Vec<f64> = Vec::new();
            for r in &flat {
                for i in 0..r.len() {
                    let (a, b) = (r[i], r[(i + 1) % r.len()]);
                    if (a[1] > h) != (b[1] > h) {
                        hits.push(a[0] + (b[0] - a[0]) * (h - a[1]) / (b[1] - a[1]));
                    }
                }
            }
            hits.sort_by(f64::total_cmp);
            let place = |t: f64| add(origin, add(scale(u, t), scale(v, h - zero)));
            for w in hits.as_chunks::<2>().0 {
                out.push([place(w[0]), place(w[1])]);
            }
            k += 1.0;
        }
        out
    }
}

/// Meshes of a scene cut open by one plane, which can move.
///
/// ```
/// use threers::cad::SectionView;
/// use threers::prelude::*;
///
/// let mut scene = Scene::new();
/// let part = scene.add(Object3D::mesh(Mesh::new(
///     BoxGeometry::new(2.0, 2.0, 2.0),
///     Material::Standard(StandardMaterial::new(Color::WHITE)),
/// )));
/// let fill = Material::Basic(BasicMaterial::new(Color::new(0.9, 0.3, 0.1)));
/// let mut section = SectionView::new(&[part], fill);
/// // Keeps what is below z = 0.5; call again as the plane is dragged.
/// section.set(&mut scene, [0.0, 0.0, 0.5], [0.0, 0.0, -1.0]);
/// section.clear(&mut scene);
/// ```
#[derive(Debug, Clone)]
pub struct SectionView {
    parts: Vec<(ObjectId, Option<ObjectId>)>,
    material: Material,
}

impl SectionView {
    /// `material` fills the cut.
    pub fn new(parts: &[ObjectId], material: Material) -> Self {
        Self {
            parts: parts.iter().map(|&p| (p, None)).collect(),
            material,
        }
    }

    /// Cuts the parts by the plane through `origin`, keeping the side
    /// `normal` points to, and gives the area of the cut. Objects moved since
    /// the last render are taken where they are now.
    pub fn set(&mut self, scene: &mut Scene, origin: V3, normal: V3) -> f64 {
        let Some(n) = normalize(normal) else {
            return 0.0;
        };
        let root = scene.root;
        scene.arena.update_world_matrices(root, Matrix4::identity());
        let plane = Plane::from_normal_and_coplanar_point(from(n), from(origin));
        let mut area = 0.0;
        for (part, cap) in &mut self.parts {
            let Some(o) = scene.arena.get_mut(*part) else {
                continue;
            };
            o.clip_plane = Some(plane);
            let world = o.matrix_world;
            let ObjectKind::Mesh(mesh) = &o.kind else {
                continue;
            };
            let cut = cut(&mesh.geometry, &world, origin, n);
            area += cut.area;
            let fill = Object3D::mesh(Mesh::new(cut.geometry(), self.material.clone()));
            match cap.and_then(|c| scene.arena.get_mut(c)) {
                Some(old) => old.kind = fill.kind,
                None => {
                    let mut fill = fill;
                    fill.name = "section".into();
                    *cap = Some(scene.add(fill));
                }
            }
        }
        area
    }

    /// Makes the parts whole again.
    pub fn clear(&mut self, scene: &mut Scene) {
        for (part, cap) in &mut self.parts {
            if let Some(o) = scene.arena.get_mut(*part) {
                o.clip_plane = None;
            }
            if let Some(c) = cap.take() {
                scene.arena.remove_subtree(c);
            }
        }
    }
}
