//! The three passes that decide which span tops an agent may stand on,
//! beyond the slope of the triangle that made them.

use crate::heightfield::Heightfield;

/// Kerbs and debris: a span that is not walkable itself but sits no more
/// than a step above walkable ground in the same cell is stepped onto, so it
/// is made walkable. The test reads the flags as they were, so one low
/// obstacle does not make the one stacked on it walkable in turn.
pub(crate) fn filter_low_obstacles(hf: &mut Heightfield, climb: u32) {
    for column in &mut hf.columns {
        let mut below: Option<(u32, bool)> = None;
        for span in column.iter_mut() {
            let was = span.walkable;
            if let Some((top, true)) = below
                && !was
                && span.smax - top <= climb
            {
                span.walkable = true;
            }
            below = Some((span.smax, was));
        }
    }
}

/// Head room: a surface with fewer than `height` free cells above it is not
/// walkable.
pub(crate) fn filter_low_ceilings(hf: &mut Heightfield, height: u32) {
    for column in &mut hf.columns {
        for i in 0..column.len().saturating_sub(1) {
            if column[i + 1].smin - column[i].smax < height {
                column[i].walkable = false;
            }
        }
    }
}

/// Ledges: a walkable surface is dropped when a neighbouring cell offers
/// nothing to step to but a fall of more than `climb` cells, and also when
/// the neighbours it can step to differ among themselves by more than that
/// (a spot on a slope too steep to stand on, whatever its triangle said).
///
/// A neighbour's surface counts only where the agent would fit between it
/// and whatever is above: `height` free cells shared by both columns. The
/// world's edge and an empty cell are bottomless.
pub(crate) fn filter_ledges(hf: &mut Heightfield, height: u32, climb: u32) {
    const OPEN: i64 = i64::MAX / 4;
    let (width, depth) = (hf.width as i64, hf.depth as i64);
    let (height, climb) = (height as i64, climb as i64);
    let mut ledges = Vec::new();
    for z in 0..depth {
        for x in 0..width {
            let column = &hf.columns[(x + z * width) as usize];
            for (i, span) in column.iter().enumerate() {
                if !span.walkable {
                    continue;
                }
                let floor = span.smax as i64;
                let ceiling = column.get(i + 1).map_or(OPEN, |s| s.smin as i64);
                // The furthest down any neighbour makes the agent step, and
                // the range of the surfaces within a step of this one.
                let mut lowest_step = OPEN;
                let (mut near_min, mut near_max) = (floor, floor);
                for (dx, dz) in [(-1, 0), (0, 1), (1, 0), (0, -1)] {
                    let (nx, nz) = (x + dx, z + dz);
                    if nx < 0 || nz < 0 || nx >= width || nz >= depth {
                        lowest_step = -OPEN;
                        continue;
                    }
                    let neighbour = &hf.columns[(nx + nz * width) as usize];
                    // The gap under the neighbour's lowest span: a pit.
                    let first_bottom = neighbour.first().map_or(OPEN, |s| s.smin as i64);
                    if ceiling.min(first_bottom) - floor >= height {
                        lowest_step = -OPEN;
                    }
                    for (j, n) in neighbour.iter().enumerate() {
                        let n_floor = n.smax as i64;
                        let n_ceiling = neighbour.get(j + 1).map_or(OPEN, |s| s.smin as i64);
                        if ceiling.min(n_ceiling) - floor.max(n_floor) >= height {
                            lowest_step = lowest_step.min(n_floor - floor);
                            if (n_floor - floor).abs() <= climb {
                                near_min = near_min.min(n_floor);
                                near_max = near_max.max(n_floor);
                            }
                        }
                    }
                }
                if lowest_step < -climb || near_max - near_min > climb {
                    ledges.push(((x + z * width) as usize, i));
                }
            }
        }
    }
    for (cell, i) in ledges {
        hf.columns[cell][i].walkable = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::Span;
    use threers_math::Vector3;

    fn field(width: usize, depth: usize) -> Heightfield {
        Heightfield::new(Vector3::ZERO, width, depth, 1.0, 1.0)
    }

    #[test]
    fn a_kerb_is_stepped_onto_but_a_crate_is_not() {
        let mut hf = field(2, 1);
        hf.columns[0] = vec![
            Span {
                smin: 0,
                smax: 4,
                walkable: true,
            },
            Span {
                smin: 5,
                smax: 6,
                walkable: false,
            },
            Span {
                smin: 7,
                smax: 8,
                walkable: false,
            },
        ];
        hf.columns[1] = vec![
            Span {
                smin: 0,
                smax: 4,
                walkable: true,
            },
            Span {
                smin: 5,
                smax: 9,
                walkable: false,
            },
        ];
        filter_low_obstacles(&mut hf, 2);
        // Two cells above walkable ground: stepped onto. The span above it
        // is two above a span that was not walkable to begin with: left.
        assert_eq!(
            hf.columns[0].iter().map(|s| s.walkable).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert_eq!(
            hf.columns[1].iter().map(|s| s.walkable).collect::<Vec<_>>(),
            [true, false]
        );
    }

    #[test]
    fn low_ceilings_close_the_floor_under_them() {
        let mut hf = field(1, 1);
        hf.columns[0] = vec![
            Span {
                smin: 0,
                smax: 1,
                walkable: true,
            },
            Span {
                smin: 4,
                smax: 5,
                walkable: true,
            },
            Span {
                smin: 9,
                smax: 10,
                walkable: true,
            },
        ];
        filter_low_ceilings(&mut hf, 4);
        assert_eq!(
            hf.columns[0].iter().map(|s| s.walkable).collect::<Vec<_>>(),
            [false, true, true]
        );
    }

    /// A 5 x 1 strip of floor at heights 10, 10, 8, 3, 3 with a step limit
    /// of 2: the fall from 8 to 3 makes the cell at 8 a ledge, the step from
    /// 10 to 8 does not make a ledge of the cell at 10, and the ends are
    /// ledges because the world stops there.
    #[test]
    fn ledges_are_where_the_next_cell_is_a_fall() {
        let mut hf = field(5, 3);
        for z in 0..3 {
            for (x, top) in [10, 10, 8, 3, 3].into_iter().enumerate() {
                hf.columns[x + z * 5] = vec![Span {
                    smin: 0,
                    smax: top,
                    walkable: true,
                }];
            }
        }
        filter_ledges(&mut hf, 4, 2);
        let middle: Vec<bool> = (0..5).map(|x| hf.columns[x + 5][0].walkable).collect();
        assert_eq!(middle, [false, true, false, true, false]);
        // The outer rows border the world's edge everywhere.
        assert!((0..5).all(|x| !hf.columns[x][0].walkable && !hf.columns[x + 10][0].walkable));
    }
}
