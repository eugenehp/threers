//! Walking the outline of each region and straightening it.
//!
//! The raw outline follows cell sides, one corner per turn, and records for
//! each side what lies across it: another region, or nothing (a *wall*,
//! which here means any side the agent cannot cross, drops included). It is
//! straightened in two different ways:
//!
//! * Where the neighbour across changes, the corner is kept exactly. Those
//!   are the corners two regions must agree on for their polygons to share
//!   an edge, and the border between two of them is already straight.
//! * Along a wall, a run of corners is replaced by a chord only if every
//!   corner it skips lies on the wall's side of the chord, no further from
//!   it than the error allowed, and nothing else of the outline comes
//!   between. The chord therefore only ever cuts ground *off*: the
//!   straightened outline lies inside the raw one. Recast's simplification
//!   is two-sided and can put a polygon edge up to the error inside a wall;
//!   this one keeps the clearance the erosion established.
//!
//! Round a convex obstacle the result is the convex hull of the cells the
//! obstacle blocks, which is the tightest outline that honours that rule.

use crate::compact::OpenField;

/// A closed outline. The points are `[x, height, z]` in cells, in clockwise
/// order on the (x, z) plane as usually drawn (x right, z up): the region is
/// on the right of each edge.
pub(crate) struct Contour {
    pub points: Vec<[i32; 3]>,
}

/// One corner of the raw outline.
#[derive(Clone, Copy)]
struct Corner {
    x: i64,
    z: i64,
    y: i32,
    /// The region across the cell side that *ends* at this corner; 0 for a
    /// wall.
    across: u32,
}

/// The outline of every region, straightened to within `max_error` cells.
pub(crate) fn build_contours(
    field: &OpenField,
    regions: &[u32],
    region_count: u32,
    max_error: f32,
    max_height_error: u32,
) -> Vec<Contour> {
    // Spans are stored row by row, so the first span of a region is in its
    // lowest row and the side below it is on the outline.
    let mut first = vec![usize::MAX; region_count as usize];
    for (i, &r) in regions.iter().enumerate() {
        if r != 0 && first[r as usize] == usize::MAX {
            first[r as usize] = i;
        }
    }
    let mut contours = Vec::new();
    for &start in first.iter().filter(|&&i| i != usize::MAX) {
        let raw = walk(field, regions, start);
        let mut kept = simplify(&raw, max_error, max_height_error);
        // A region thinner than the error can be straightened away to
        // nothing. It may be the only way through somewhere, so it keeps
        // its exact outline instead.
        if kept.len() < 3 || area2(&raw, &kept) >= 0 {
            kept = simplify(&raw, 0.0, max_height_error);
        }
        if kept.len() >= 3 {
            let points = kept
                .iter()
                .map(|&i| [raw[i].x as i32, raw[i].y, raw[i].z as i32])
                .collect();
            contours.push(Contour { points });
        }
    }
    contours
}

/// Follows the outline from the side below `start`, keeping the region on
/// the right: at a side that leaves the region, record its far corner and
/// turn right; otherwise step through it and turn left.
fn walk(field: &OpenField, regions: &[u32], start: usize) -> Vec<Corner> {
    let region = regions[start];
    let across = |i: usize, dir: usize| field.link(i, dir).map_or(0, |j| regions[j]);
    let (mut i, mut dir) = (start, 3usize);
    let mut out = Vec::new();
    // Each (span, direction) pair is visited once; the bound only guards
    // against a field whose links are not mutual.
    for _ in 0..field.spans.len() * 4 + 4 {
        let other = across(i, dir);
        if other != region {
            let s = field.spans[i];
            let (x, z) = match dir {
                0 => (s.x, s.z + 1),
                1 => (s.x + 1, s.z + 1),
                2 => (s.x + 1, s.z),
                _ => (s.x, s.z),
            };
            out.push(Corner {
                x: x as i64,
                z: z as i64,
                y: corner_height(field, i, dir),
                across: other,
            });
            dir = (dir + 1) & 3;
        } else if let Some(j) = field.link(i, dir) {
            i = j;
            dir = (dir + 3) & 3;
        }
        if i == start && dir == 3 {
            break;
        }
    }
    out
}

/// The height of the grid point at the far end of side `dir` of span `i`:
/// the highest floor among the spans that meet there and can be stepped
/// between, going round the point either way for as far as the links go.
/// Every span of that group gets the same answer, so the regions round a
/// point agree on its height exactly, whichever of them asks.
fn corner_height(field: &OpenField, i: usize, dir: usize) -> i32 {
    let next = (dir + 1) & 3;
    // Round the point one way: dir, then next, then back, then back again;
    // and the other way. Each direction is tried from wherever the walk
    // has got to, so three steps either way cover all four cells.
    let mut y = field.spans[i].y;
    for order in [[dir, next, (dir + 2) & 3], [next, dir, (next + 2) & 3]] {
        let mut at = i;
        for step in order {
            let Some(j) = field.link(at, step) else { break };
            y = y.max(field.spans[j].y);
            at = j;
        }
    }
    y as i32
}

/// Twice the signed area of the triangle a, b, p: positive when `p` is to
/// the left of the direction a to b.
fn cross(a: Corner, b: Corner, p: Corner) -> i64 {
    (b.x - a.x) * (p.z - a.z) - (b.z - a.z) * (p.x - a.x)
}

/// Twice the signed area enclosed by the kept corners: negative for a
/// clockwise loop.
fn area2(raw: &[Corner], kept: &[usize]) -> i64 {
    (0..kept.len())
        .map(|i| {
            let (p, q) = (raw[kept[i]], raw[kept[(i + 1) % kept.len()]]);
            p.x * q.z - q.x * p.z
        })
        .sum()
}

/// The indices of the corners to keep, in order.
///
/// Besides the rules for the ground plane, a chord may not misstate a
/// skipped corner's height by more than `max_height_error` cells, taking
/// the chord's height to run evenly between its ends: where a floor meets
/// a ramp the outline keeps a corner. Every choice here that concerns a
/// border between two regions comes out the same whichever region's
/// outline is being straightened, though they walk the border in opposite
/// directions: the tests are symmetric and ties go to the corner that
/// comes first in reading order.
fn simplify(raw: &[Corner], max_error: f32, max_height_error: u32) -> Vec<usize> {
    let n = raw.len();
    if n < 3 {
        return Vec::new();
    }
    let mut keep: Vec<usize> = (0..n)
        .filter(|&i| raw[i].across != raw[(i + 1) % n].across)
        .collect();
    if keep.is_empty() {
        // One neighbour all the way round (an island): start from the two
        // corners furthest apart in reading order.
        let key = |&i: &usize| (raw[i].x, raw[i].z);
        let low = (0..n).min_by_key(key).unwrap_or(0);
        let high = (0..n).max_by_key(key).unwrap_or(0);
        keep = vec![low.min(high), low.max(high)];
    }
    let max_error_sq = (max_error as f64) * (max_error as f64);
    let mut k = 0;
    while k < keep.len() {
        let a = keep[k];
        let b = keep[(k + 1) % keep.len()];
        let len = (b + n - a) % n;
        if len <= 1 {
            k += 1;
            continue;
        }
        let wall = raw[(a + 1) % n].across == 0;
        let (dx, dz) = (raw[b].x - raw[a].x, raw[b].z - raw[a].z);
        let chord_sq = (dx * dx + dz * dz) as f64;
        // The skipped corner furthest to each side of the chord. The region
        // is on the right, so the left is the wall's side.
        let mut inside: Option<(i64, usize)> = None;
        let mut outside: Option<(i64, usize)> = None;
        // The skipped corner whose height the chord gets most wrong, with
        // by how much, times the chord's squared length.
        let mut bent: Option<(i128, usize)> = None;
        let further = |c: i128, best: Option<(i128, usize)>, i: usize| {
            best.is_none_or(|(most, at)| {
                c > most || (c == most && (raw[i].x, raw[i].z) < (raw[at].x, raw[at].z))
            })
        };
        for step in 1..len {
            let i = (a + step) % n;
            let c = cross(raw[a], raw[b], raw[i]);
            if c < 0 && further(-c as i128, inside.map(|(c, i)| (c as i128, i)), i) {
                inside = Some((-c, i));
            } else if c > 0 && further(c as i128, outside.map(|(c, i)| (c as i128, i)), i) {
                outside = Some((c, i));
            }
            let (whole, along) = (
                (dx * dx + dz * dz) as i128,
                ((raw[i].x - raw[a].x) * dx + (raw[i].z - raw[a].z) * dz) as i128,
            );
            let off = (raw[i].y as i128 * whole
                - (raw[a].y as i128 * (whole - along) + raw[b].y as i128 * along))
                .abs();
            if off > max_height_error as i128 * whole && further(off, bent, i) {
                bent = Some((off, i));
            }
        }
        let middle = (a + len / 2) % n;
        let split = if chord_sq == 0.0 {
            Some(middle)
        } else if !wall {
            // A border between regions is kept as it is.
            match (inside, outside) {
                (Some(i), Some(o)) if i.0 == o.0 => {
                    Some(if (raw[i.1].x, raw[i.1].z) < (raw[o.1].x, raw[o.1].z) {
                        i.1
                    } else {
                        o.1
                    })
                }
                (Some(i), Some(o)) => Some(if i.0 > o.0 { i.1 } else { o.1 }),
                (Some(p), None) | (None, Some(p)) => Some(p.1),
                (None, None) => bent.map(|(_, i)| i),
            }
        } else if let Some((_, i)) = inside {
            Some(i)
        } else {
            match outside {
                // Distance to the chord is cross / |chord|.
                Some((c, i)) if (c as f64) * (c as f64) > max_error_sq * chord_sq => Some(i),
                _ if chord_is_crossed(raw, a, b) => Some(outside.map_or(middle, |(_, i)| i)),
                _ => bent.map(|(_, i)| i),
            }
        };
        match split {
            Some(i) => keep.insert(k + 1, i),
            None => k += 1,
        }
    }
    keep
}

/// Whether any part of the outline other than the run from `a` to `b`
/// touches the chord between them anywhere but at its two ends.
///
/// The corners a chord skips all lying on its outer side is not enough for
/// the chord to be inside the region: another stretch of the outline (the
/// far wall of a narrow neck) can cut in between. Since the outline cannot
/// cross the run itself, it would have to cross the chord, and that is
/// what this looks for.
fn chord_is_crossed(raw: &[Corner], a: usize, b: usize) -> bool {
    let n = raw.len();
    let len = (b + n - a) % n;
    let (pa, pb) = (raw[a], raw[b]);
    let (lo_x, hi_x) = (pa.x.min(pb.x), pa.x.max(pb.x));
    let (lo_z, hi_z) = (pa.z.min(pb.z), pa.z.max(pb.z));
    let same = |p: Corner, q: Corner| p.x == q.x && p.z == q.z;
    // p is known to be on the line through s and t.
    let within = |s: Corner, t: Corner, p: Corner| {
        p.x >= s.x.min(t.x) && p.x <= s.x.max(t.x) && p.z >= s.z.min(t.z) && p.z <= s.z.max(t.z)
    };
    // Sides b -> b+1 -> ... -> a: all those not in the run.
    for step in 0..n - len {
        let p = raw[(b + step) % n];
        let q = raw[(b + step + 1) % n];
        if p.x.max(q.x) < lo_x || p.x.min(q.x) > hi_x || p.z.max(q.z) < lo_z || p.z.min(q.z) > hi_z
        {
            continue;
        }
        let (d1, d2) = (cross(pa, pb, p), cross(pa, pb, q));
        let (d3, d4) = (cross(p, q, pa), cross(p, q, pb));
        if ((d1 > 0 && d2 < 0) || (d1 < 0 && d2 > 0)) && ((d3 > 0 && d4 < 0) || (d3 < 0 && d4 > 0))
        {
            return true;
        }
        for (d, e) in [(d1, p), (d2, q)] {
            if d == 0 && within(pa, pb, e) && !same(e, pa) && !same(e, pb) {
                return true;
            }
        }
        for (d, e) in [(d3, pa), (d4, pb)] {
            if d == 0 && within(p, q, e) && !same(e, p) && !same(e, q) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::region::build_regions;
    use threers_math::Rng;

    fn loop_area2(points: &[[i32; 3]]) -> i64 {
        let mut sum = 0i64;
        for i in 0..points.len() {
            let (p, q) = (points[i], points[(i + 1) % points.len()]);
            sum += p[0] as i64 * q[2] as i64 - q[0] as i64 * p[2] as i64;
        }
        sum
    }

    /// Even-odd point in polygon.
    fn contains(points: &[[i32; 3]], x: f64, z: f64) -> bool {
        let mut inside = false;
        for i in 0..points.len() {
            let (p, q) = (points[i], points[(i + 1) % points.len()]);
            let (pz, qz) = (p[2] as f64, q[2] as f64);
            if (pz > z) != (qz > z) {
                let cut = p[0] as f64 + (z - pz) / (qz - pz) * (q[0] - p[0]) as f64;
                if x < cut {
                    inside = !inside;
                }
            }
        }
        inside
    }

    /// With no error allowed on floors of axis-aligned blocks, each outline
    /// encloses exactly its region's cells: the clockwise area equals the
    /// cell count.
    #[test]
    fn exact_outlines_enclose_exactly_the_region() {
        let mut rng = Rng::new(5);
        for round in 0..60 {
            let (field, open) = OpenField::random(&mut rng, round % 9);
            let (regions, count) = build_regions(&field, 0);
            let contours = build_contours(&field, &regions, count, 0.0, 1);
            let total: i64 = contours.iter().map(|c| -loop_area2(&c.points)).sum();
            assert_eq!(total, 2 * open.iter().filter(|&&o| o).count() as i64);
            assert!(contours.iter().all(|c| loop_area2(&c.points) < 0));
        }
    }

    /// Diagonal and round shapes, straightened generously: every point
    /// inside a straightened outline is inside a cell of its region (the
    /// outline only gives ground up), and it gives up no more than a band
    /// of the error's width along its raw length.
    #[test]
    fn straightened_outlines_stay_inside_the_region() {
        let mut rng = Rng::new(9);
        for round in 0..40 {
            let (w, d) = (40usize, 36usize);
            let mut open = vec![true; w * d];
            for _ in 0..1 + round % 4 {
                let (cx, cz, r) = (
                    rng.range(0.0, w as f32),
                    rng.range(0.0, d as f32),
                    rng.range(2.0, 9.0),
                );
                let slant = rng.range(-1.0, 1.0);
                for z in 0..d {
                    for x in 0..w {
                        let (px, pz) = (x as f32 + 0.5 - cx, z as f32 + 0.5 - cz);
                        let hit = if round % 2 == 0 {
                            px * px + pz * pz < r * r
                        } else {
                            (px + slant * pz).abs() < r * 0.4 && pz.abs() < r
                        };
                        if hit {
                            open[x + z * w] = false;
                        }
                    }
                }
            }
            let field = OpenField::flat(&open, w, d);
            let (regions, count) = build_regions(&field, 0);
            let max_error = [0.5, 1.0, 1.5, 3.0][round % 4];
            let contours = build_contours(&field, &regions, count, max_error, 1);
            let exact = build_contours(&field, &regions, count, 0.0, 1);
            assert_eq!(contours.len(), exact.len());
            let mut corners = 0;
            for (c, e) in contours.iter().zip(&exact) {
                let raw_length: i64 = (0..e.points.len())
                    .map(|i| {
                        let (p, q) = (e.points[i], e.points[(i + 1) % e.points.len()]);
                        ((p[0] - q[0]).abs() + (p[2] - q[2]).abs()) as i64
                    })
                    .sum();
                let lost = (loop_area2(&c.points) - loop_area2(&e.points)) as f64 / 2.0;
                assert!(lost >= 0.0, "straightening added ground");
                assert!(
                    lost <= max_error as f64 * raw_length as f64,
                    "lost {lost} of length {raw_length}"
                );
                corners += c.points.len();
                for _ in 0..300 {
                    let (x, z) = (
                        rng.range(0.0, w as f32) as f64,
                        rng.range(0.0, d as f32) as f64,
                    );
                    if (x - x.round()).abs() < 1e-3 || (z - z.round()).abs() < 1e-3 {
                        continue;
                    }
                    if contains(&c.points, x, z) {
                        assert!(
                            contains(&e.points, x, z),
                            "{x},{z} is outside the raw outline"
                        );
                        assert!(open[x as usize + z as usize * w]);
                    }
                }
            }
            let raw_corners: usize = exact.iter().map(|c| c.points.len()).sum();
            assert!(corners <= raw_corners);
        }
    }
}
