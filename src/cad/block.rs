//! The metal on a machine as it is milled away, and what the tool runs into.

use super::build::Frame;
use super::mill::Cutter;
use super::CadError;
use crate::core::{BufferAttribute, BufferGeometry};
use crate::exporters::GcodePath;
use crate::geometries::finger_box::{offset_round, PlanarRegion};
use crate::nurbs::{v3, V3};

type V2 = [f64; 2];

/// A cutter with what holds it. Heights are from its tip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tool {
    pub cutter: Cutter,
    /// How far up it cuts.
    pub flute: f64,
    /// Above that, as wide as this.
    pub shank: f64,
    /// Where the holder starts, and how wide it is.
    pub reach: f64,
    pub holder: f64,
}

impl Tool {
    /// A shank as thick as the cutter.
    pub fn new(cutter: Cutter, flute: f64, reach: f64, holder: f64) -> Tool {
        Tool {
            cutter,
            flute,
            shank: cutter.diameter,
            reach,
            holder,
        }
    }

    fn check(&self) -> Result<(), CadError> {
        self.cutter.check()?;
        let sizes = [self.flute, self.shank, self.reach, self.holder];
        if sizes.iter().any(|s| !(*s > 0.0 && s.is_finite())) || self.reach < self.flute {
            return fail("a tool has a flute, then a shank and then a holder, each with a size");
        }
        Ok(())
    }
}

/// What a tool ran into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrashKind {
    /// Metal, or a clamp, while it goes from one path to the next.
    Rapid,
    /// Metal, straight down, with a cutter that does not drill.
    Plunge,
    /// Metal above what cuts.
    Flute,
    /// Metal at the shank, above what cuts.
    Shank,
    /// Metal at the holder.
    Holder,
    /// A clamp, with any part of it.
    Clamp,
}

/// Where a tool first runs into something on a path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crash {
    pub kind: CrashKind,
    /// The path's number.
    pub path: usize,
    /// Where the tip is.
    pub at: V3,
    /// How far into it, up or down.
    pub deep: f64,
}

/// A block of metal seen from above, as high as it still is at each place of a
/// grid. It is as fine as its cells: what is narrower than one is not seen.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{Cutter, Frame, Milling, Roughing, Block, Tool};
///
/// let ball = Body::sphere([0.0; 3], 20.0);
/// let mill = Milling::new(&ball, &Frame::XY.offset(20.0), 0.02)?;
/// let [lo, hi] = mill.bounds();
/// let mut stock = Block::new(lo, hi, 0.5)?;
/// let wide = Cutter::flat(12.0);
/// let first = mill.rough(&wide, &Roughing::new(5.0, 5.0))?;
/// // A tool that is long enough, 5 above the block from path to path.
/// let crashes = stock.run(&first, &Tool::new(wide, 45.0, 50.0, 40.0), 5.0, &[])?;
/// assert!(crashes.is_empty());
/// // A short one's holder would hit the block.
/// let mut stock = Block::new(lo, hi, 0.5)?;
/// assert!(!stock.run(&first, &Tool::new(wide, 10.0, 15.0, 40.0), 5.0, &[])?.is_empty());
/// # Ok::<(), threers::cad::CadError>(())
/// ```
#[derive(Debug, Clone)]
pub struct Block {
    lo: V3,
    cell: f64,
    count: [usize; 2],
    top: Vec<f64>,
}

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

impl Block {
    /// A block by its lowest and highest corner, in the setup's coordinates.
    pub fn new(lo: V3, hi: V3, cell: f64) -> Result<Block, CadError> {
        if (0..3).any(|k| !(lo[k] < hi[k] && lo[k].is_finite() && hi[k].is_finite())) {
            return fail("the stock has no size");
        }
        if !(cell > 0.0) {
            return fail("the cells have no size");
        }
        let count = [0, 1].map(|k| ((hi[k] - lo[k]) / cell).ceil().max(1.0));
        if count[0] * count[1] > 2.5e7 {
            return fail("the cells are too small for so large a block");
        }
        let count = count.map(|n| n as usize);
        Ok(Block {
            lo,
            cell,
            count,
            top: vec![hi[2]; count[0] * count[1]],
        })
    }

    /// How high it is at a place; `None` beside it.
    pub fn height(&self, at: V2) -> Option<f64> {
        let c = [0, 1].map(|k| ((at[k] - self.lo[k]) / self.cell).floor());
        let on = (0..2).all(|k| c[k] >= 0.0 && c[k] < self.count[k] as f64);
        on.then(|| self.top[c[1] as usize * self.count[0] + c[0] as usize])
    }

    /// How much there is.
    pub fn volume(&self) -> f64 {
        let high = self.top.iter().map(|t| (t - self.lo[2]).max(0.0));
        high.sum::<f64>() * self.cell * self.cell
    }

    fn middle(&self, x: usize, y: usize) -> V2 {
        [
            self.lo[0] + (x as f64 + 0.5) * self.cell,
            self.lo[1] + (y as f64 + 0.5) * self.cell,
        ]
    }

    /// The cells within `r` of a place, with how far they are.
    fn near(&self, at: V2, r: f64) -> impl Iterator<Item = (usize, f64)> + '_ {
        let span = |k: usize| {
            let on = |v: f64| {
                let v = ((v - self.lo[k]) / self.cell).max(0.0) as usize;
                v.min(self.count[k])
            };
            on(at[k] - r)..on(at[k] + r + self.cell)
        };
        let (xs, ys) = (span(0), span(1));
        ys.flat_map(move |y| xs.clone().map(move |x| (x, y)))
            .filter_map(move |(x, y)| {
                let p = self.middle(x, y);
                let d = (p[0] - at[0]).hypot(p[1] - at[1]);
                (d <= r).then_some((y * self.count[0] + x, d))
            })
    }

    /// Cells higher than `z` that `own` takes, as regions.
    pub(super) fn above(&self, z: f64, own: impl Fn(V2) -> bool) -> Vec<PlanarRegion> {
        let mut all = Vec::new();
        for y in 0..self.count[1] {
            let is = |x: usize| {
                x < self.count[0] && self.top[y * self.count[0] + x] > z && own(self.middle(x, y))
            };
            let mut x = 0;
            while x < self.count[0] {
                if !is(x) {
                    x += 1;
                    continue;
                }
                let from = x;
                while is(x) {
                    x += 1;
                }
                let at = |x: usize, y: usize| {
                    [
                        self.lo[0] + x as f64 * self.cell,
                        self.lo[1] + y as f64 * self.cell,
                    ]
                };
                all.push(PlanarRegion {
                    outer: vec![at(from, y), at(x, y), at(x, y + 1), at(from, y + 1)],
                    holes: Vec::new(),
                });
            }
        }
        offset_round(&all, 0.02 * self.cell, 0.01 * self.cell)
    }

    /// Mills paths out of it, going up to `safe_z` between them as
    /// [`write_gcode`](crate::exporters::write_gcode) does, and says what the
    /// tool runs into, for each path the first of each kind. `clamps` are
    /// boxes, by their lowest and highest corner.
    ///
    /// Metal is milled away even where that is a crash, so that what comes
    /// after can be seen.
    pub fn run(
        &mut self,
        paths: &[GcodePath],
        tool: &Tool,
        safe_z: f64,
        clamps: &[[V3; 2]],
    ) -> Result<Vec<Crash>, CadError> {
        tool.check()?;
        let mut out: Vec<Crash> = Vec::new();
        let slack = self.cell;
        let parts = [
            (tool.cutter.radius(), 0.0),
            (0.5 * tool.shank, tool.flute),
            (0.5 * tool.holder, tool.reach),
        ];
        let mut before: Option<V3> = None;
        for (path, p) in paths.iter().enumerate() {
            let Some(&start) = p.points.first() else {
                continue;
            };
            let mut told: Vec<CrashKind> = Vec::new();
            let mut tell = |kind: CrashKind, at: V3, deep: f64| {
                if !told.contains(&kind) {
                    told.push(kind);
                    out.push(Crash {
                        kind,
                        path,
                        at,
                        deep,
                    });
                }
            };
            let over = [start[0], start[1], safe_z.max(start[2])];
            // There, down, and along; then up again where it was cut.
            let from = before.map_or(over, |b| [b[0], b[1], over[2]]);
            let down = p.points.len() > 1;
            let mut moves = vec![(from, over, 0), (over, start, 1)];
            moves.extend(p.points.windows(2).map(|w| (w[0], w[1], 2)));
            for (a, b, kind) in moves {
                let long = (a[0] - b[0]).hypot(a[1] - b[1]);
                let step = self.cell.min(0.25 * tool.cutter.diameter);
                let n = ((long / step).ceil() as usize).max(1);
                for i in 1..=n {
                    let q = v3::add(a, v3::scale(v3::sub(b, a), i as f64 / n as f64));
                    for (r, up) in parts {
                        for [lo, hi] in clamps {
                            let off = [0, 1].map(|k| (lo[k] - q[k]).max(q[k] - hi[k]).max(0.0));
                            let deep = hi[2] - q[2] - up;
                            if off[0].hypot(off[1]) < r && deep > 1e-9 {
                                tell(CrashKind::Clamp, q, deep);
                            }
                        }
                    }
                    let r = tool.cutter.radius();
                    let mut most = 0.0f64;
                    let mut cut: Vec<(usize, f64)> = Vec::new();
                    for (c, d) in self.near([q[0], q[1]], r) {
                        let z = q[2] + tool.cutter.rise(d);
                        if self.top[c] > z {
                            most = most.max(self.top[c] - z);
                            cut.push((c, z));
                        }
                    }
                    let fine = 1e-6 + 0.01 * slack;
                    if kind == 0 && most > fine {
                        tell(CrashKind::Rapid, q, most);
                    }
                    if kind == 1 && down && most > slack {
                        tell(CrashKind::Plunge, q, most);
                    }
                    if kind > 0 {
                        if most > tool.flute + fine {
                            tell(CrashKind::Flute, q, most - tool.flute);
                        }
                        for (c, z) in cut {
                            self.top[c] = z;
                        }
                    }
                    for (k, (r, up)) in parts.into_iter().enumerate().skip(1) {
                        // A cell only partly under it may be free there.
                        let r = r - 0.75 * slack;
                        let tops = self.near([q[0], q[1]], r).map(|(c, _)| self.top[c]);
                        let deep = tops.fold(f64::MIN, f64::max) - q[2] - up;
                        if deep > fine {
                            let kind = [CrashKind::Shank, CrashKind::Holder][k - 1];
                            tell(kind, q, deep);
                        }
                    }
                }
            }
            before = p.points.last().copied();
        }
        Ok(out)
    }

    /// Its top, to look at.
    pub fn mesh(&self) -> BufferGeometry {
        let [nx, ny] = self.count;
        let mut p = Vec::with_capacity(nx * ny * 3);
        for y in 0..ny {
            for x in 0..nx {
                let m = self.middle(x, y);
                let z = self.top[y * nx + x];
                p.extend([m[0] as f32, m[1] as f32, z as f32]);
            }
        }
        let mut index = Vec::new();
        for y in 1..ny {
            for x in 1..nx {
                let i = (y * nx + x) as u32;
                let (a, b, c) = (i - 1 - nx as u32, i - nx as u32, i - 1);
                index.extend([a, b, i, a, i, c]);
            }
        }
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(p, 3));
        g.set_index(index);
        g
    }
}

/// How a table that tilts about x (A) and then turns about z (C) is to stand,
/// in radians, for the tool to come down along a setup's normal: milling from
/// more sides than one without clamping anew. `None` if it is beyond what the
/// table tilts, `most`.
pub fn tilt(setup: &Frame, most: f64) -> Option<[f64; 2]> {
    let n = setup.normal();
    let a = n[2].clamp(-1.0, 1.0).acos();
    if a > most {
        return None;
    }
    // Turned so that the normal leans along y, then tilted upright.
    let c = match n[0].hypot(n[1]) {
        flat if flat < 1e-9 => 0.0,
        _ => n[0].atan2(n[1]),
    };
    Some([a, c])
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::brep::{Body, BooleanOp};

    /// A block with a pocket whose corners a large cutter cannot reach.
    fn pocket() -> Milling {
        let block = Body::cuboid([60.0, 40.0, 20.0]);
        let hole = Body::cuboid([30.0, 20.0, 40.0]).translated([0.0, 0.0, 22.0]);
        let part = block
            .boolean(&hole.unwrap(), BooleanOp::Difference, 1e-3)
            .unwrap();
        Milling::new(&part, &Frame::XY.offset(10.0), 0.01).unwrap()
    }

    #[test]
    fn what_is_left_is_milled_by_a_smaller_one() {
        let mill = pocket();
        let [lo, hi] = mill.bounds();
        let mut stock = Block::new(lo, hi, 0.25).unwrap();
        let (large, small) = (Cutter::flat(12.0), Cutter::flat(4.0));
        let first = mill.rough(&large, &Roughing::new(4.0, 6.0)).unwrap();
        let tool = Tool::new(large, 25.0, 40.0, 30.0);
        assert_eq!(stock.run(&first, &tool, 5.0, &[]).unwrap(), []);
        let own = 60.0 * 40.0 * 20.0 - 30.0 * 20.0 * 8.0;
        let corners = (4.0 - std::f64::consts::PI) * 36.0 * 8.0;
        assert!(
            (stock.volume() - own - corners).abs() < 25.0,
            "{}",
            stock.volume() - own
        );
        let all = mill.rough(&small, &Roughing::new(2.0, 2.0)).unwrap();
        let rest = mill.rest(&small, &Roughing::new(2.0, 2.0), &stock).unwrap();
        let long = |p: &[GcodePath]| -> f64 {
            let w = p.iter().flat_map(|p| p.points.windows(2));
            w.map(|w| v3::dist(w[0], w[1])).sum()
        };
        assert!(
            long(&rest) < 0.35 * long(&all),
            "{} {}",
            long(&rest),
            long(&all)
        );
        let tool = Tool::new(small, 9.0, 30.0, 20.0);
        assert_eq!(stock.run(&rest, &tool, 5.0, &[]).unwrap(), []);
        let corners = (4.0 - std::f64::consts::PI) * 4.0 * 8.0;
        assert!(
            (stock.volume() - own - corners).abs() < 25.0,
            "{}",
            stock.volume() - own
        );
        for (i, t) in stock.top.iter().enumerate() {
            let p = stock.middle(i % stock.count[0], i / stock.count[0]);
            let low = mill.lowest(&Cutter::flat(1e-6), p).unwrap();
            assert!(*t > low - 0.01);
        }
        assert!(stock.mesh().triangle_count() > 1000);
    }

    #[test]
    fn what_a_tool_runs_into_is_told() {
        let mill = pocket();
        let [lo, hi] = mill.bounds();
        let c = Cutter::flat(6.0);
        let paths = mill.rough(&c, &Roughing::new(4.0, 3.0)).unwrap();
        let kinds = |tool: Tool, safe: f64, clamps: &[[V3; 2]]| {
            let mut stock = Block::new(lo, hi, 0.5).unwrap();
            let all = stock.run(&paths, &tool, safe, clamps).unwrap();
            let mut k: Vec<CrashKind> = all.iter().map(|c| c.kind).collect();
            k.dedup();
            k
        };
        let good = Tool::new(c, 10.0, 30.0, 25.0);
        assert_eq!(kinds(good, 5.0, &[]), []);
        // The holder is wider than the pocket and only 5 up.
        let short = Tool::new(c, 5.0, 5.0, 25.0);
        assert!(kinds(short, 5.0, &[]).contains(&CrashKind::Holder));
        let thick = Tool {
            shank: 16.0,
            flute: 5.0,
            ..good
        };
        assert!(kinds(thick, 5.0, &[]).contains(&CrashKind::Shank));
        // Too low from one path to the next.
        assert!(kinds(good, -3.0, &[]).contains(&CrashKind::Rapid));
        // Paths that know of a clamp go round it.
        let clamp = [[-30.0, -25.0, -20.0], [-20.0, -10.0, 8.0]];
        assert!(kinds(good, 15.0, &[clamp]).contains(&CrashKind::Clamp));
        let mut held = pocket();
        held.keep_clear(&[clamp]).unwrap();
        let mut all = held.rough(&c, &Roughing::new(4.0, 3.0)).unwrap();
        all.extend(held.contour(&c, 4.0).unwrap());
        all.extend(held.parallel(&Cutter::flat(6.0), 3.0, 0.3).unwrap());
        let mut stock = Block::new(lo, hi, 0.5).unwrap();
        let slim = Tool::new(c, 25.0, 40.0, 6.0);
        let found = stock.run(&all, &slim, 15.0, &[clamp]).unwrap();
        assert!(
            found.iter().all(|c| c.kind != CrashKind::Clamp),
            "{found:?}"
        );
        // A straight way down into metal.
        let mut stock = Block::new(lo, hi, 0.5).unwrap();
        let p = GcodePath::new(vec![[0.0, 0.0, -4.0], [5.0, 0.0, -4.0]]);
        let found = stock.run(&[p], &good, 5.0, &[]).unwrap();
        assert_eq!(found[0].kind, CrashKind::Plunge);
    }

    #[test]
    fn a_table_tilts_to_a_setup() {
        let n = [0.3, -0.5, 0.7];
        let f = Frame::facing([0.0; 3], n, [1.0, 0.0, 0.0]).unwrap();
        let [a, c] = tilt(&f, 2.0).unwrap();
        let n = f.normal();
        // Turned about z by c, then tilted about x by a.
        let (s, k) = c.sin_cos();
        let p = [n[0] * k - n[1] * s, n[0] * s + n[1] * k, n[2]];
        let (s, k) = a.sin_cos();
        let p = [p[0], p[1] * k - p[2] * s, p[1] * s + p[2] * k];
        assert!(v3::dist(p, [0.0, 0.0, 1.0]) < 1e-9, "{p:?}");
        assert!(tilt(&f, 0.1).is_none());
        assert_eq!(tilt(&Frame::XY, 1.0), Some([0.0, 0.0]));
    }
}
