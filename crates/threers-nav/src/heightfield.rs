//! The solid heightfield: the level's triangles turned into columns of
//! voxel spans.
//!
//! The ground plane is cut into square cells. Each cell keeps a sorted list
//! of *spans*, the vertical intervals in which some triangle passes through
//! the cell's column, and whether the top of each span is ground an agent
//! could stand on. A triangle is clipped against a cell's four sides and the
//! height range of what is left becomes a span, so a cell is marked when the
//! triangle overlaps it at all and not only when it covers the cell's
//! centre: the grid never reports open space where there is geometry.

use threers_math::Vector3;

/// A vertical interval of solid, in cells above the grid's floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub smin: u32,
    pub smax: u32,
    /// Whether the surface at `smax` came from a triangle shallow enough to
    /// stand on.
    pub walkable: bool,
}

pub(crate) struct Heightfield {
    pub width: usize,
    pub depth: usize,
    /// The grid's corner: cell (0, 0) starts here and heights count from
    /// here.
    pub origin: Vector3,
    pub cell_size: f32,
    pub cell_height: f32,
    /// One sorted list per cell, row by row along z.
    pub columns: Vec<Vec<Span>>,
}

/// Clips a convex polygon to one side of an axis-aligned plane. Corners on
/// the plane are kept, so a polygon that only touches it comes back as a
/// sliver of zero area and not as nothing.
fn clip(input: &[[f32; 3]], out: &mut Vec<[f32; 3]>, axis: usize, bound: f32, keep_above: bool) {
    out.clear();
    let sign = if keep_above { 1.0 } else { -1.0 };
    for i in 0..input.len() {
        let a = input[i];
        let b = input[(i + 1) % input.len()];
        let da = (a[axis] - bound) * sign;
        let db = (b[axis] - bound) * sign;
        if da >= 0.0 {
            out.push(a);
        }
        if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
            let t = da / (da - db);
            let mut p = [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            ];
            p[axis] = bound;
            out.push(p);
        }
    }
}

/// Twice the area of a polygon seen from above.
fn area2_xz(poly: &[[f32; 3]]) -> f32 {
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a[0] * b[2] - b[0] * a[2];
    }
    sum.abs()
}

impl Heightfield {
    /// An empty grid of `width` by `depth` cells.
    pub fn new(
        origin: Vector3,
        width: usize,
        depth: usize,
        cell_size: f32,
        cell_height: f32,
    ) -> Self {
        Self {
            width,
            depth,
            origin,
            cell_size,
            cell_height,
            columns: vec![Vec::new(); width * depth],
        }
    }

    /// Adds a span to a cell, merging it with every span it overlaps or
    /// touches.
    ///
    /// When two spans merge, the surface on top is the higher one's, so its
    /// flag wins; but two tops within `merge_climb` cells of each other are
    /// the same surface sampled twice (a floor and the foot of a kerb on
    /// it), and that surface is walkable if either sample was.
    pub fn add_span(
        &mut self,
        x: usize,
        z: usize,
        smin: u32,
        smax: u32,
        walkable: bool,
        merge_climb: u32,
    ) {
        let column = &mut self.columns[x + z * self.width];
        let mut new = Span {
            smin,
            smax,
            walkable,
        };
        let mut i = 0;
        while i < column.len() {
            let cur = column[i];
            if cur.smin > new.smax {
                break;
            }
            if cur.smax < new.smin {
                i += 1;
                continue;
            }
            if new.smax.abs_diff(cur.smax) <= merge_climb {
                new.walkable |= cur.walkable;
            } else if cur.smax > new.smax {
                new.walkable = cur.walkable;
            }
            new.smin = new.smin.min(cur.smin);
            new.smax = new.smax.max(cur.smax);
            column.remove(i);
        }
        column.insert(i, new);
    }

    /// Adds every cell a triangle passes through.
    ///
    /// A triangle that is not edge-on from above marks the cells it overlaps
    /// with some area; one that only touches a cell's side does not mark it,
    /// or a floor ending exactly on a grid line would spill one cell past
    /// its edge. A triangle that is edge-on from above (a vertical wall) has
    /// no area to overlap with, and marks every cell it touches: for a wall
    /// on a grid line that is the cells on both sides, which is the safe
    /// reading of a wall.
    pub fn rasterize_triangle(
        &mut self,
        a: Vector3,
        b: Vector3,
        c: Vector3,
        walkable: bool,
        merge_climb: u32,
    ) {
        let cs = self.cell_size;
        let inv_cs = 1.0 / cs;
        let inv_ch = 1.0 / self.cell_height;
        let o = self.origin;
        let tri = [a.to_array(), b.to_array(), c.to_array()];
        let min_z = a.z.min(b.z).min(c.z);
        let max_z = a.z.max(b.z).max(c.z);
        // A ten-thousandth of a cell wider, so that geometry on a grid line
        // is offered to the cells on both sides of it.
        let z0 = ((min_z - o.z) * inv_cs - 1e-4).floor() as i64;
        let z1 = ((max_z - o.z) * inv_cs + 1e-4).floor() as i64;
        if z1 < 0 || z0 >= self.depth as i64 {
            return;
        }
        let edge_on = area2_xz(&tri) <= 1e-6 * cs * cs;
        let sliver = 1e-5 * cs * cs;
        let mut row = Vec::with_capacity(8);
        let mut cell = Vec::with_capacity(8);
        let mut tmp = Vec::with_capacity(8);
        for z in z0.max(0)..=z1.min(self.depth as i64 - 1) {
            let lo = o.z + z as f32 * cs;
            clip(&tri, &mut tmp, 2, lo, true);
            clip(&tmp, &mut row, 2, lo + cs, false);
            if row.len() < 3 {
                continue;
            }
            let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
            for p in &row {
                min_x = min_x.min(p[0]);
                max_x = max_x.max(p[0]);
            }
            let x0 = ((min_x - o.x) * inv_cs - 1e-4).floor() as i64;
            let x1 = ((max_x - o.x) * inv_cs + 1e-4).floor() as i64;
            if x1 < 0 || x0 >= self.width as i64 {
                continue;
            }
            for x in x0.max(0)..=x1.min(self.width as i64 - 1) {
                let lo = o.x + x as f32 * cs;
                clip(&row, &mut tmp, 0, lo, true);
                clip(&tmp, &mut cell, 0, lo + cs, false);
                if cell.len() < 3 || (!edge_on && area2_xz(&cell) <= sliver) {
                    continue;
                }
                let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
                for p in &cell {
                    min_y = min_y.min(p[1]);
                    max_y = max_y.max(p[1]);
                }
                // A surface lying on a cell boundary in height (a floor at a
                // round number) must land on that boundary whichever way the
                // division rounds, hence the thousandth of a cell.
                let top = ((max_y - o.y) * inv_ch - 1e-3).ceil().max(1.0);
                let bottom = ((min_y - o.y) * inv_ch + 1e-3).floor().max(0.0);
                let smax = top as u32;
                let smin = (bottom as u32).min(smax - 1);
                self.add_span(x as usize, z as usize, smin, smax, walkable, merge_climb);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    fn field() -> Heightfield {
        Heightfield::new(Vector3::new(-2.0, -1.0, -2.0), 16, 16, 0.25, 0.25)
    }

    /// Whether an axis-aligned rectangle and a triangle overlap seen from
    /// above, by the separating axis test: the two box axes and the three
    /// edge normals. `grow` widens the rectangle.
    fn rect_meets_triangle(lo: [f32; 2], hi: [f32; 2], tri: &[[f32; 2]; 3], grow: f32) -> bool {
        let rect = [
            [lo[0] - grow, lo[1] - grow],
            [hi[0] + grow, lo[1] - grow],
            [hi[0] + grow, hi[1] + grow],
            [lo[0] - grow, hi[1] + grow],
        ];
        let mut axes = vec![[1.0, 0.0], [0.0, 1.0]];
        for i in 0..3 {
            let e = [
                tri[(i + 1) % 3][0] - tri[i][0],
                tri[(i + 1) % 3][1] - tri[i][1],
            ];
            axes.push([-e[1], e[0]]);
        }
        axes.iter().all(|n| {
            let project = |p: &[f32; 2]| p[0] * n[0] + p[1] * n[1];
            let (r0, r1) = rect
                .iter()
                .map(project)
                .fold((f32::MAX, f32::MIN), |m, v| (m.0.min(v), m.1.max(v)));
            let (t0, t1) = tri
                .iter()
                .map(project)
                .fold((f32::MAX, f32::MIN), |m, v| (m.0.min(v), m.1.max(v)));
            r0 <= t1 && t0 <= r1
        })
    }

    /// Every point of a triangle lies inside a span of the cell under it,
    /// and no cell is marked that the triangle stays clear of.
    #[test]
    fn rasterization_covers_the_triangle_and_nothing_far_from_it() {
        let mut rng = Rng::new(7);
        for _ in 0..200 {
            let mut hf = field();
            let mut p = || {
                Vector3::new(
                    rng.range(-2.5, 2.5),
                    rng.range(-1.0, 2.0),
                    rng.range(-2.5, 2.5),
                )
            };
            let (a, b, c) = (p(), p(), p());
            hf.rasterize_triangle(a, b, c, true, 0);
            for _ in 0..300 {
                let (mut u, mut v) = (rng.f32(), rng.f32());
                if u + v > 1.0 {
                    u = 1.0 - u;
                    v = 1.0 - v;
                }
                let q = a + (b - a) * u + (c - a) * v;
                let fx = (q.x - hf.origin.x) / hf.cell_size;
                let fz = (q.z - hf.origin.z) / hf.cell_size;
                // Points within rounding of a grid line belong to either cell.
                if fx < 0.0
                    || fz < 0.0
                    || (fx - fx.round()).abs() < 1e-3
                    || (fz - fz.round()).abs() < 1e-3
                {
                    continue;
                }
                let (x, z) = (fx as usize, fz as usize);
                if x >= hf.width || z >= hf.depth {
                    continue;
                }
                let h = (q.y - hf.origin.y) / hf.cell_height;
                let covered = hf.columns[x + z * hf.width]
                    .iter()
                    .any(|s| s.smin as f32 <= h + 2e-3 && h - 2e-3 <= s.smax as f32);
                assert!(
                    covered,
                    "point {q:?} of triangle {a:?} {b:?} {c:?} is in no span"
                );
            }
            let tri = [[a.x, a.z], [b.x, b.z], [c.x, c.z]];
            for z in 0..hf.depth {
                for x in 0..hf.width {
                    if hf.columns[x + z * hf.width].is_empty() {
                        continue;
                    }
                    let lo = [hf.origin.x + x as f32 * 0.25, hf.origin.z + z as f32 * 0.25];
                    let hi = [lo[0] + 0.25, lo[1] + 0.25];
                    assert!(
                        rect_meets_triangle(lo, hi, &tri, 1e-3),
                        "cell {x},{z} marked away from the triangle"
                    );
                }
            }
        }
    }

    /// A floor whose edge is a grid line stops at that line; a wall on a
    /// grid line blocks the cells on both sides of it.
    #[test]
    fn grid_aligned_edges() {
        let mut hf = field();
        let y = 0.0;
        hf.rasterize_triangle(
            Vector3::new(-1.0, y, -1.0),
            Vector3::new(-1.0, y, 1.0),
            Vector3::new(1.0, y, 1.0),
            true,
            0,
        );
        hf.rasterize_triangle(
            Vector3::new(-1.0, y, -1.0),
            Vector3::new(1.0, y, 1.0),
            Vector3::new(1.0, y, -1.0),
            true,
            0,
        );
        let marked = hf.columns.iter().filter(|c| !c.is_empty()).count();
        assert_eq!(marked, 8 * 8, "a 2 x 2 floor on a 0.25 grid is 64 cells");
        for column in hf.columns.iter().filter(|c| !c.is_empty()) {
            assert_eq!(
                column,
                &vec![Span {
                    smin: 3,
                    smax: 4,
                    walkable: true
                }]
            );
        }

        let mut hf = field();
        hf.rasterize_triangle(
            Vector3::new(0.0, 0.0, -0.9),
            Vector3::new(0.0, 0.0, 0.9),
            Vector3::new(0.0, 1.0, 0.9),
            false,
            0,
        );
        for z in 5..11 {
            assert!(!hf.columns[7 + z * 16].is_empty() && !hf.columns[8 + z * 16].is_empty());
        }
    }

    #[test]
    fn spans_merge_and_the_higher_surface_decides() {
        let mut hf = field();
        hf.add_span(0, 0, 0, 2, true, 1);
        hf.add_span(0, 0, 6, 8, false, 1);
        hf.add_span(0, 0, 10, 12, true, 1);
        assert_eq!(hf.columns[0].len(), 3);
        // Bridges the lower two; its top is well above the first and within
        // a cell of the second, which was not walkable, but this one is.
        hf.add_span(0, 0, 1, 7, true, 1);
        assert_eq!(
            hf.columns[0],
            vec![
                Span {
                    smin: 0,
                    smax: 8,
                    walkable: true
                },
                Span {
                    smin: 10,
                    smax: 12,
                    walkable: true
                }
            ]
        );
        // Far above the merged top: its own flag stands.
        hf.add_span(0, 0, 8, 20, false, 1);
        assert_eq!(
            hf.columns[0],
            vec![Span {
                smin: 0,
                smax: 20,
                walkable: false
            }]
        );
    }
}
