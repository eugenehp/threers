//! Pulling the walkable area back from walls and drops by the agent's
//! radius, so that the agent's centre can go anywhere the mesh does.
//!
//! Recast does this with a chamfer distance field, which measures diagonals
//! about 6% long and so leaves the mesh slightly closer to a wall than the
//! radius asked for. Here the distance is the true one, between cells as
//! squares: a walkable cell is kept only if the gap between it and every
//! *blocked* cell is at least the radius, where a blocked cell is one an
//! agent on this floor cannot step into. Whatever blocks the agent lies
//! inside blocked cells and the mesh lies inside kept cells, so the mesh is
//! never nearer than the radius to an obstacle, to within the rasterizer's
//! conservatism (which errs the same way).
//!
//! "Every blocked cell" is found from the floor's own edge: each span that
//! cannot step to one of its four sides names the cell there as blocked,
//! and takes out the spans around it. (That finds every blocked cell that
//! matters: walking from a kept cell towards any blocked one, the first
//! blocked cell met is at least as near and has a walkable cell beside it.) Which spans are "around it"
//! on the same floor is decided two ways, and either is enough: reached by
//! stepping from the edge span without leaving the radius, which follows
//! ramps and stairs, or no further from the edge span's floor in height than
//! one step of the agent's climb per cell between them, which catches
//! ground on the far side of a blocked cell that no walk within the radius
//! reaches. (A looser test on height, "within the agent's height", takes a
//! ramp for part of the floor it rises over and cuts it in two where the
//! floor beneath runs out of head room.)

use crate::compact::{OpenField, DIRS};

/// The squared gap, in cells, between two cells whose indices differ by
/// `(dx, dz)`: neighbours and diagonal neighbours touch.
fn gap_sq(dx: i64, dz: i64) -> i64 {
    let gx = (dx.abs() - 1).max(0);
    let gz = (dz.abs() - 1).max(0);
    gx * gx + gz * gz
}

/// Kills every span closer than `radius_cells` (the agent's radius over the
/// cell size) to a cell its floor does not continue into.
pub(crate) fn erode(field: &mut OpenField, radius_cells: f32, height: u32, climb: u32) {
    if radius_cells <= 0.0 {
        return;
    }
    // A gap of g cells clears the radius when g >= r, so a span dies when
    // g^2 < r^2. The slack keeps a radius of exactly k cells from killing
    // cells exactly k away.
    let limit = radius_cells * radius_cells * (1.0 - 1e-5);
    let near = |dx: i64, dz: i64| (gap_sq(dx, dz) as f32) < limit;
    let reach = radius_cells.ceil() as i64 + 1;
    let (width, depth) = (field.width as i64, field.depth as i64);

    let mut dead = vec![false; field.spans.len()];
    let mut stamp = vec![0u32; field.spans.len()];
    let mut stamp_now = 0u32;
    let mut stack = Vec::new();
    for i in 0..field.spans.len() {
        let s = field.spans[i];
        for (dir, (dx, dz)) in DIRS.into_iter().enumerate() {
            if field.raw_link(i, dir).is_some() {
                continue;
            }
            let (bx, bz) = (s.x as i64 + dx as i64, s.z as i64 + dz as i64);

            // By walking from the edge span, staying near the blocked cell.
            stamp_now += 1;
            stamp[i] = stamp_now;
            dead[i] = true;
            stack.push(i);
            while let Some(j) = stack.pop() {
                for dir in 0..4 {
                    let Some(k) = field.raw_link(j, dir) else {
                        continue;
                    };
                    let n = field.spans[k];
                    if stamp[k] != stamp_now && near(n.x as i64 - bx, n.z as i64 - bz) {
                        stamp[k] = stamp_now;
                        dead[k] = true;
                        stack.push(k);
                    }
                }
            }

            // By height: any floor near the blocked cell that is no higher
            // or lower than steps from the edge span could have taken it.
            for z in (bz - reach).max(0)..=(bz + reach).min(depth - 1) {
                for x in (bx - reach).max(0)..=(bx + reach).min(width - 1) {
                    if !near(x - bx, z - bz) {
                        continue;
                    }
                    let steps = (x - s.x as i64).abs().max((z - s.z as i64).abs()) as u32 + 1;
                    for k in field.column(x as usize, z as usize) {
                        if field.spans[k].y.abs_diff(s.y) <= (climb * steps).min(height - 1) {
                            dead[k] = true;
                        }
                    }
                }
            }
        }
    }
    for (alive, dead) in field.alive.iter_mut().zip(dead) {
        *alive &= !dead;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::{Heightfield, Span};
    use threers_math::{Rng, Vector3};

    /// On a flat floor with random cells knocked out, the spans that
    /// survive are exactly the cells whose gap to every missing cell (and
    /// to the world outside the grid) is at least the radius, found by
    /// checking every pair.
    #[test]
    fn erosion_matches_brute_force_on_a_flat_floor() {
        let mut rng = Rng::new(11);
        for round in 0..40 {
            let (w, d) = (24usize, 20usize);
            let radius = [0.5, 1.0, 1.5, 2.0, 2.7, 3.0, 4.2][round % 7];
            let mut open = vec![true; w * d];
            for _ in 0..(round % 6) {
                let (x0, z0) = (rng.below(w), rng.below(d));
                let (sx, sz) = (1 + rng.below(4), 1 + rng.below(4));
                for z in z0..(z0 + sz).min(d) {
                    for x in x0..(x0 + sx).min(w) {
                        open[x + z * w] = false;
                    }
                }
            }
            let mut hf = Heightfield::new(Vector3::ZERO, w, d, 1.0, 1.0);
            for (cell, &is_open) in open.iter().enumerate() {
                if is_open {
                    hf.columns[cell] = vec![Span {
                        smin: 0,
                        smax: 1,
                        walkable: true,
                    }];
                }
            }
            let mut field = OpenField::build(&hf, 4, 1);
            erode(&mut field, radius, 4, 1);

            let blocked = |x: i64, z: i64| {
                x < 0
                    || z < 0
                    || x >= w as i64
                    || z >= d as i64
                    || !open[x as usize + z as usize * w]
            };
            let pad = radius.ceil() as i64 + 2;
            for z in 0..d as i64 {
                for x in 0..w as i64 {
                    if blocked(x, z) {
                        continue;
                    }
                    let mut clear = true;
                    for bz in z - pad..=z + pad {
                        for bx in x - pad..=x + pad {
                            if blocked(bx, bz)
                                && (gap_sq(x - bx, z - bz) as f32).sqrt() < radius - 1e-4
                            {
                                clear = false;
                            }
                        }
                    }
                    let i = field.column(x as usize, z as usize).start;
                    assert_eq!(
                        field.alive[i], clear,
                        "cell {x},{z}, radius {radius}, round {round}"
                    );
                }
            }
        }
    }

    /// Two floors one above the other: a hole in the upper one erodes the
    /// upper floor around it and leaves the lower floor alone.
    #[test]
    fn floors_erode_separately() {
        let (w, d) = (9usize, 9usize);
        let mut hf = Heightfield::new(Vector3::ZERO, w, d, 1.0, 1.0);
        for (cell, column) in hf.columns.iter_mut().enumerate() {
            *column = vec![Span {
                smin: 0,
                smax: 1,
                walkable: true,
            }];
            if cell != 4 + 4 * w {
                column.push(Span {
                    smin: 19,
                    smax: 20,
                    walkable: true,
                });
            }
        }
        let mut field = OpenField::build(&hf, 4, 1);
        erode(&mut field, 1.0, 4, 1);
        for z in 0..d {
            for x in 0..w {
                let edge = x.min(z).min(w - 1 - x).min(d - 1 - z) < 1;
                let near_hole = x.abs_diff(4) <= 1 && z.abs_diff(4) <= 1;
                for i in field.column(x, z) {
                    let upper = field.spans[i].y == 20;
                    assert_eq!(
                        field.alive[i],
                        !(edge || (upper && near_hole)),
                        "{x},{z} upper {upper}"
                    );
                }
            }
        }
    }
}
