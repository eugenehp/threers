//! The open heightfield: the walkable span tops alone, each knowing which
//! of its four neighbours an agent can step to.
//!
//! The solid heightfield says where the level is; this says where the agent
//! can be. Every walkable surface becomes one *open span*, a floor height
//! and the free space above it, and two open spans in adjacent cells are
//! linked when the step between their floors is within the agent's climb
//! and the agent fits through the opening the two share.

use crate::heightfield::Heightfield;

/// "No span", in a link.
pub(crate) const NONE: u32 = u32::MAX;

/// Free height above a floor with nothing over it. Large, and safe to add
/// to a floor height.
const OPEN: u32 = 1 << 30;

/// The four ways out of a cell, in the order the links are stored: -x, +z,
/// +x, -z. Each is a quarter turn on from the one before, which the contour
/// walk relies on.
pub(crate) const DIRS: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];

#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenSpan {
    pub x: u32,
    pub z: u32,
    /// Floor height in cells.
    pub y: u32,
    /// Free cells above the floor.
    pub h: u32,
    /// The span stepped to in each of `DIRS`, or `NONE`.
    pub links: [u32; 4],
}

pub(crate) struct OpenField {
    pub width: usize,
    pub depth: usize,
    /// For each cell, where its spans start in `spans` and how many.
    pub cells: Vec<(u32, u32)>,
    pub spans: Vec<OpenSpan>,
    /// Cleared for spans the erosion takes away. A link to a dead span is
    /// no link.
    pub alive: Vec<bool>,
}

impl OpenField {
    pub fn build(hf: &Heightfield, height: u32, climb: u32) -> Self {
        let mut cells = Vec::with_capacity(hf.columns.len());
        let mut spans = Vec::new();
        for (cell, column) in hf.columns.iter().enumerate() {
            let start = spans.len() as u32;
            for (i, s) in column.iter().enumerate() {
                if !s.walkable {
                    continue;
                }
                let h = column.get(i + 1).map_or(OPEN, |above| above.smin - s.smax);
                spans.push(OpenSpan {
                    x: (cell % hf.width) as u32,
                    z: (cell / hf.width) as u32,
                    y: s.smax,
                    h,
                    links: [NONE; 4],
                });
            }
            cells.push((start, spans.len() as u32 - start));
        }
        let mut field = Self {
            width: hf.width,
            depth: hf.depth,
            cells,
            alive: vec![true; spans.len()],
            spans,
        };
        for i in 0..field.spans.len() {
            let s = field.spans[i];
            for (dir, (dx, dz)) in DIRS.into_iter().enumerate() {
                let (nx, nz) = (s.x as i32 + dx, s.z as i32 + dz);
                if nx < 0 || nz < 0 || nx >= field.width as i32 || nz >= field.depth as i32 {
                    continue;
                }
                for j in field.column(nx as usize, nz as usize) {
                    let n = field.spans[j];
                    let bottom = s.y.max(n.y);
                    let top = (s.y + s.h).min(n.y + n.h);
                    if top >= bottom + height && s.y.abs_diff(n.y) <= climb {
                        field.spans[i].links[dir] = j as u32;
                        break;
                    }
                }
            }
        }
        field
    }

    /// The indices of the spans in a cell, lowest first.
    pub fn column(&self, x: usize, z: usize) -> std::ops::Range<usize> {
        let (start, count) = self.cells[x + z * self.width];
        start as usize..(start + count) as usize
    }

    /// The living span stepped to from `i` in direction `dir`.
    pub fn link(&self, i: usize, dir: usize) -> Option<usize> {
        let j = self.spans[i].links[dir];
        (j != NONE && self.alive[j as usize]).then_some(j as usize)
    }

    /// The link whether or not its far end is alive: the level's
    /// connectivity before erosion.
    pub fn raw_link(&self, i: usize, dir: usize) -> Option<usize> {
        let j = self.spans[i].links[dir];
        (j != NONE).then_some(j as usize)
    }
}

#[cfg(test)]
impl OpenField {
    /// A single flat floor with a span wherever `open` says, for tests.
    pub fn flat(open: &[bool], width: usize, depth: usize) -> Self {
        use crate::heightfield::Span;
        let mut hf = Heightfield::new(threers_math::Vector3::ZERO, width, depth, 1.0, 1.0);
        for (cell, &is_open) in open.iter().enumerate() {
            if is_open {
                hf.columns[cell] = vec![Span {
                    smin: 0,
                    smax: 1,
                    walkable: true,
                }];
            }
        }
        Self::build(&hf, 4, 1)
    }

    /// A random 28 x 22 floor with up to `blocks` rectangles knocked out.
    pub fn random(rng: &mut threers_math::Rng, blocks: usize) -> (Self, Vec<bool>) {
        let (w, d) = (28usize, 22usize);
        let mut open = vec![true; w * d];
        for _ in 0..blocks {
            let (x0, z0) = (rng.below(w), rng.below(d));
            let (sx, sz) = (1 + rng.below(5), 1 + rng.below(5));
            for z in z0..(z0 + sz).min(d) {
                for x in x0..(x0 + sx).min(w) {
                    open[x + z * w] = false;
                }
            }
        }
        (Self::flat(&open, w, d), open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::Span;
    use threers_math::Vector3;

    /// Three cells in a row: a floor at 2, a floor at 4 under a slab, a
    /// floor at 9. Climb 2 joins the first two; the third is too high. With
    /// the slab's underside lowered to leave less than the agent's height
    /// above the higher floor, the first link goes too.
    #[test]
    fn links_need_a_small_step_and_a_tall_enough_opening() {
        let mut hf = Heightfield::new(Vector3::ZERO, 3, 1, 1.0, 1.0);
        hf.columns[0] = vec![Span {
            smin: 0,
            smax: 2,
            walkable: true,
        }];
        hf.columns[1] = vec![
            Span {
                smin: 0,
                smax: 4,
                walkable: true,
            },
            Span {
                smin: 10,
                smax: 11,
                walkable: false,
            },
        ];
        hf.columns[2] = vec![Span {
            smin: 0,
            smax: 9,
            walkable: true,
        }];
        let f = OpenField::build(&hf, 6, 2);
        assert_eq!(f.spans.len(), 3);
        assert_eq!(f.spans[0].links, [NONE, NONE, 1, NONE]);
        assert_eq!(f.spans[1].links, [0, NONE, NONE, NONE]);
        assert_eq!(f.spans[2].links, [NONE; 4]);

        hf.columns[1][1].smin = 9;
        let f = OpenField::build(&hf, 6, 2);
        assert_eq!(f.spans[0].links, [NONE; 4]);
    }
}
