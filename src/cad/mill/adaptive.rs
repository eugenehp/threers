//! Roughing that keeps the width of the cut the same.
//!
//! The metal of one level is kept as a grid of squares. The tool is walked
//! through it a small step at a time, turning at each step by as much as
//! makes the squares it newly covers as many as the width asked for.

use super::{ramped, thinned, Milling, V2, V3};
use crate::exporters::GcodePath;
use crate::geometries::finger_box::PlanarRegion;
use std::f64::consts::{FRAC_PI_2, TAU};

/// One level: where the middle of the tool may be, and the metal left.
struct Level<'a> {
    free: &'a [PlanarRegion],
    h: f64,
    r: f64,
    origin: V2,
    count: [usize; 2],
    /// The middle of the tool may be in this square.
    ok: Vec<bool>,
    /// And in all those round it.
    deep: Vec<bool>,
    /// Metal that the tool can get to and has not.
    todo: Vec<bool>,
    left: usize,
    /// All the metal there still is, with what the tool cannot get to.
    solid: Vec<bool>,
}

fn within(free: &[PlanarRegion], p: V2) -> bool {
    let mut odd = false;
    for region in free {
        for ring in std::iter::once(&region.outer).chain(&region.holes) {
            let n = ring.len();
            for i in 0..n {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                if (a[1] > p[1]) != (b[1] > p[1])
                    && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
                {
                    odd = !odd;
                }
            }
        }
    }
    odd
}

impl<'a> Level<'a> {
    fn new(free: &'a [PlanarRegion], r: f64, stock: [V2; 2]) -> Level<'a> {
        let wide = (stock[1][0] - stock[0][0]).max(stock[1][1] - stock[0][1]) + 2.0 * r;
        let h = (0.1 * r).max(wide / 700.0);
        let origin = [stock[0][0] - r - 2.0 * h, stock[0][1] - r - 2.0 * h];
        let count = [0, 1].map(|k| ((stock[1][k] + r + 2.0 * h - origin[k]) / h).ceil() as usize);
        let n = count[0] * count[1];
        let mut ok = vec![false; n];
        // Row by row, between the places where the outlines cross it.
        for y in 0..count[1] {
            let at = origin[1] + (y as f64 + 0.5) * h;
            let mut xs: Vec<f64> = Vec::new();
            for region in free {
                for ring in std::iter::once(&region.outer).chain(&region.holes) {
                    for i in 0..ring.len() {
                        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                        if (a[1] > at) != (b[1] > at) {
                            xs.push(a[0] + (b[0] - a[0]) * (at - a[1]) / (b[1] - a[1]));
                        }
                    }
                }
            }
            xs.sort_by(f64::total_cmp);
            for pair in xs.chunks_exact(2) {
                let first = ((pair[0] - origin[0]) / h - 0.5).ceil().max(0.0) as usize;
                let last = ((pair[1] - origin[0]) / h - 0.5).floor();
                if last < 0.0 {
                    continue;
                }
                for x in first..=(last as usize).min(count[0] - 1) {
                    ok[y * count[0] + x] = true;
                }
            }
        }
        let mut level = Level {
            free,
            h,
            r,
            origin,
            count,
            deep: vec![false; n],
            todo: vec![false; n],
            solid: vec![false; n],
            ok,
            left: 0,
        };
        // What a tool somewhere it may be covers: all it may be at, and
        // what is within its radius of the edge of that.
        let mut reach = level.ok.clone();
        for y in 0..count[1] {
            for x in 0..count[0] {
                let i = y * count[0] + x;
                if !level.ok[i] {
                    continue;
                }
                let inner = x > 0 && y > 0 && x + 1 < count[0] && y + 1 < count[1];
                let round = inner
                    && [i - 1, i + 1, i - count[0], i + count[0]]
                        .iter()
                        .all(|j| level.ok[*j]);
                let all = round
                    && [
                        i - count[0] - 1,
                        i - count[0] + 1,
                        i + count[0] - 1,
                        i + count[0] + 1,
                    ]
                    .iter()
                    .all(|j| level.ok[*j]);
                level.deep[i] = all;
                if !round {
                    level.under(level.middle(x, y), r, |j| reach[j] = true);
                }
            }
        }
        for y in 0..count[1] {
            for x in 0..count[0] {
                let p = level.middle(x, y);
                let metal = (0..2).all(|k| p[k] > stock[0][k] && p[k] < stock[1][k]);
                let i = y * count[0] + x;
                level.solid[i] = metal;
                level.todo[i] = metal && reach[i];
                level.left += usize::from(level.todo[i]);
            }
        }
        level
    }

    fn middle(&self, x: usize, y: usize) -> V2 {
        [
            self.origin[0] + (x as f64 + 0.5) * self.h,
            self.origin[1] + (y as f64 + 0.5) * self.h,
        ]
    }

    fn square(&self, p: V2) -> Option<usize> {
        let at = [0, 1].map(|k| ((p[k] - self.origin[k]) / self.h).floor());
        ((0..2).all(|k| at[k] >= 0.0 && (at[k] as usize) < self.count[k]))
            .then(|| at[1] as usize * self.count[0] + at[0] as usize)
    }

    /// Each square whose middle is within `far` of a place.
    fn under(&self, p: V2, far: f64, mut each: impl FnMut(usize)) {
        let span = |k: usize| {
            let lo = ((p[k] - far - self.origin[k]) / self.h - 0.5)
                .ceil()
                .max(0.0) as usize;
            let hi = ((p[k] + far - self.origin[k]) / self.h - 0.5).floor();
            (lo, hi)
        };
        let (xs, ys) = (span(0), span(1));
        if xs.1 < 0.0 || ys.1 < 0.0 {
            return;
        }
        for y in ys.0..=(ys.1 as usize).min(self.count[1] - 1) {
            for x in xs.0..=(xs.1 as usize).min(self.count[0] - 1) {
                let q = self.middle(x, y);
                if (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) <= far * far {
                    each(y * self.count[0] + x);
                }
            }
        }
    }

    /// May the middle of the tool be here?
    fn may(&self, p: V2) -> bool {
        match self.square(p) {
            Some(i) if self.deep[i] => true,
            Some(_) => within(self.free, p),
            None => false,
        }
    }

    /// How much metal a tool here would be in.
    fn metal(&self, p: V2) -> usize {
        let mut n = 0;
        self.under(p, self.r, |i| n += usize::from(self.todo[i]));
        n
    }

    fn cut(&mut self, p: V2) -> usize {
        let mut under = Vec::new();
        self.under(p, self.r, |i| under.push(i));
        let mut gone = 0;
        for i in under {
            self.solid[i] = false;
            gone += usize::from(std::mem::take(&mut self.todo[i]));
        }
        self.left -= gone;
        gone
    }

    /// No metal at all under a tool here, nor just beside it: it can come
    /// straight down.
    fn bare(&self, p: V2) -> bool {
        let mut any = false;
        self.under(p, self.r + 0.75 * self.h, |i| any |= self.solid[i]);
        !any
    }

    /// Nothing the tool is to cut on the straight way from one place to
    /// another, and all of it where the tool may be.
    fn open(&self, a: V2, b: V2) -> bool {
        let n = ((a[0] - b[0]).hypot(a[1] - b[1]) / self.h).ceil().max(1.0) as usize;
        (1..n).all(|i| {
            let t = i as f64 / n as f64;
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            self.may(p) && self.metal(p) == 0
        })
    }

    /// The metal nearest a place.
    fn nearest(&self, p: V2) -> Option<V2> {
        let mut best: Option<(f64, V2)> = None;
        for y in 0..self.count[1] {
            for x in 0..self.count[0] {
                if self.todo[y * self.count[0] + x] {
                    let q = self.middle(x, y);
                    let d = (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, q));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// How far each square the tool may be at is from one it may not, in
    /// squares, and those squares with the furthest first.
    fn room(&self) -> Vec<(f32, usize)> {
        let [w, h] = self.count;
        let mut far = vec![f32::MAX; w * h];
        for (i, ok) in self.ok.iter().enumerate() {
            if !ok {
                far[i] = 0.0;
            }
        }
        let diagonal = std::f32::consts::SQRT_2;
        let mut pass = |order: &mut dyn Iterator<Item = usize>, back: bool| {
            for i in order {
                let (x, y) = (i % w, i / w);
                let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
                if edge {
                    far[i] = far[i].min(1.0);
                    continue;
                }
                let near = if back {
                    [
                        (i + 1, 1.0),
                        (i + w, 1.0),
                        (i + w + 1, diagonal),
                        (i + w - 1, diagonal),
                    ]
                } else {
                    [
                        (i - 1, 1.0),
                        (i - w, 1.0),
                        (i - w - 1, diagonal),
                        (i - w + 1, diagonal),
                    ]
                };
                for (j, step) in near {
                    far[i] = far[i].min(far[j] + step);
                }
            }
        };
        pass(&mut (0..w * h), false);
        pass(&mut (0..w * h).rev(), true);
        let mut all: Vec<(f32, usize)> = (0..w * h).map(|i| (far[i], i)).collect();
        all.retain(|a| a.0 > 0.0);
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        all
    }
}

impl Milling {
    /// Clears one level with the width of the cut kept to `over`, adding its
    /// paths to `out`. `false` if there is metal it could not get into that
    /// way: a slot no wider than the tool, which is to be cut along.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn cleared(
        &self,
        free: &[PlanarRegion],
        r: f64,
        over: f64,
        ramp: f64,
        above: f64,
        z: f64,
        stock: [V2; 2],
        out: &mut Vec<GcodePath>,
    ) -> bool {
        let mut level = Level::new(free, r, stock);
        let h = level.h;
        let fine = 0.5 * self.tolerance;
        // A square of metal under a step as wide as asked for.
        let wanted = over * h / (h * h);
        // No tighter a turn towards the metal than half the tool.
        let turn = (2.0 * h / r).min(0.5);
        let mut room: Option<Vec<(f32, usize)>> = None;
        let mut at = out
            .last()
            .and_then(|p| p.points.last())
            .map_or(stock[0], |p| [p[0], p[1]]);
        let mut whole = true;
        let mut run: Vec<V3> = Vec::new();
        let finish = |run: &mut Vec<V3>, out: &mut Vec<GcodePath>| {
            if run.len() > 1 {
                out.push(GcodePath::new(thinned(run, fine)));
            }
            run.clear();
        };
        let mut rounds = 0usize;
        // Places the tool has been at, half a radius apart.
        let mut trail: Vec<V2> = Vec::new();
        // Whether the last try at some metal took none of it.
        let mut again = false;
        while level.left > 0 && rounds < 100_000 {
            rounds += 1;
            let Some(metal) = level.nearest(at) else {
                break;
            };
            // Somewhere beside it that is already clear.
            let mut start: Option<(V2, f64)> = None;
            // A thin strip along a wall is not met by going past it: then
            // the tool is put where it has a little of it already.
            let (fars, some) = match again {
                false => ([r + 0.75 * h, r + 1.5 * h], 0.0),
                true => ([r - 0.25 * h, r - h], 1.15 * wanted + 1.0),
            };
            for far in fars {
                for i in 0..48 {
                    let a = TAU * i as f64 / 48.0;
                    let p = [metal[0] + far * a.cos(), metal[1] + far * a.sin()];
                    if level.may(p) && level.metal(p) as f64 <= some {
                        let d = (p[0] - at[0]).hypot(p[1] - at[1]);
                        if start.is_none_or(|s| d < s.1) {
                            start = Some((p, d));
                        }
                    }
                }
                if start.is_some() {
                    break;
                }
            }
            let (mut p, mut way);
            let mut took = false;
            if start.is_none() && again {
                // Out of the tool's way: left for the round along the walls.
                again = false;
                let mut drop = Vec::new();
                level.under(metal, 2.0 * h, |i| drop.push(i));
                let mut gone = 0;
                for i in drop {
                    gone += usize::from(std::mem::take(&mut level.todo[i]));
                }
                level.left -= gone;
                continue;
            }
            if let Some((s, _)) = start {
                // There without lifting, if all between is clear.
                if run.is_empty() || !level.open(at, s) {
                    finish(&mut run, out);
                    // Down where there is no metal: there, or where the
                    // tool has been.
                    if !level.bare(s) {
                        let near = |t: &&V2| (t[0] - s[0]).powi(2) + (t[1] - s[1]).powi(2);
                        let mut order: Vec<&V2> = trail.iter().collect();
                        order.sort_by(|a, b| near(a).total_cmp(&near(b)));
                        let from = order.into_iter().take(200).find(|t| level.open(**t, s));
                        let Some(from) = from else {
                            // Not to be come at: left for the walls' round.
                            again = false;
                            let mut drop = Vec::new();
                            level.under(metal, 2.0 * h, |i| drop.push(i));
                            let mut gone = 0;
                            for i in drop {
                                gone += usize::from(std::mem::take(&mut level.todo[i]));
                            }
                            level.left -= gone;
                            continue;
                        };
                        run.push([from[0], from[1], z]);
                    }
                }
                run.push([s[0], s[1], z]);
                took |= level.cut(s) > 0;
                p = s;
                // The metal to the right.
                let to = [metal[0] - s[0], metal[1] - s[1]];
                way = to[0].atan2(-to[1]);
            } else {
                // Shut in by metal: down a helix where there is most room.
                finish(&mut run, out);
                let room = room.get_or_insert_with(|| level.room());
                let spot = room.iter().find(|s| level.todo[s.1]).copied();
                let wide = spot.map_or(0.0, |s| (f64::from(s.0) - 1.5) * h);
                let round = wide.min(0.8 * r);
                let Some((_, i)) = spot.filter(|_| round >= 0.15 * r) else {
                    // No room to go down in: what is near is left.
                    whole = false;
                    let mut gone = 0;
                    let mut drop = Vec::new();
                    level.under(metal, 2.0 * r, |i| drop.push(i));
                    for i in drop {
                        gone += usize::from(std::mem::take(&mut level.todo[i]));
                    }
                    level.left -= gone;
                    continue;
                };
                let middle = level.middle(i % level.count[0], i / level.count[0]);
                let fall = TAU * round * ramp.tan();
                let turns = ((above - z) / fall).max(0.0);
                let n = (turns * 24.0).ceil() as usize;
                let on = |a: f64| [middle[0] + round * a.cos(), middle[1] + round * a.sin()];
                for k in 0..n {
                    let a = TAU * turns * k as f64 / n as f64;
                    let q = on(a);
                    run.push([q[0], q[1], above + (z - above) * k as f64 / n as f64]);
                }
                let end = TAU * turns;
                for k in 0..=24 {
                    let q = on(end + TAU * k as f64 / 24.0);
                    run.push([q[0], q[1], z]);
                    trail.push(q);
                    took |= level.cut(q) > 0;
                }
                p = on(end);
                way = end + FRAC_PI_2;
            }
            // Walk, turning so that the cut stays as wide as asked for.
            let mut idle = 0usize;
            let mut kept = run.len();
            // The metal to the right; to the left if that way is shut.
            let mut side = 1.0;
            let mut steps = 0usize;
            let most = (2.0 * TAU / turn) as usize;
            for _ in 0..4_000_000usize {
                let to = |by: f64| {
                    let a = way + by;
                    [p[0] + h * a.cos(), p[1] + h * a.sin()]
                };
                // Of the turns it may take, from the tightest to the right
                // round to the left, the one that takes most nearly what is
                // asked for, and not much more.
                let mut best: Option<(f64, f64)> = None;
                for k in 0..24 {
                    let by = side * (-turn + (2.2 + turn) * k as f64 / 23.0);
                    let next = to(by);
                    let takes = level.metal(next) as f64;
                    if takes > 1.15 * wanted + 1.0 || !level.may(next) {
                        continue;
                    }
                    let off = (takes - wanted).abs() + 0.05 * by.abs();
                    if best.is_none_or(|b| off < b.0) {
                        best = Some((off, by));
                    }
                }
                // Metal on every side: it is come at from elsewhere.
                let Some((_, by)) = best else {
                    if steps == 0 && side > 0.0 && !took {
                        side = -1.0;
                        way += std::f64::consts::PI;
                        continue;
                    }
                    break;
                };
                steps += 1;
                let next = to(by);
                way += by;
                p = next;
                run.push([p[0], p[1], z]);
                if trail
                    .last()
                    .is_none_or(|t| (t[0] - p[0]).hypot(t[1] - p[1]) > 0.5 * r)
                {
                    trail.push(p);
                }
                if level.cut(p) > 0 {
                    took = true;
                    idle = 0;
                    kept = run.len();
                } else {
                    idle += 1;
                    if idle > most {
                        break;
                    }
                }
            }
            // Not the steps through air at its end.
            run.truncate(kept.max(1));
            if let Some(last) = run.last() {
                at = [last[0], last[1]];
            }
            if !took && !again {
                again = true;
                continue;
            }
            again = false;
            if !took {
                // It took nothing: what it was after is out of its way.
                let mut drop = Vec::new();
                level.under(metal, 2.0 * h, |i| drop.push(i));
                let mut gone = 0;
                for i in drop {
                    gone += usize::from(std::mem::take(&mut level.todo[i]));
                }
                level.left -= gone;
            }
        }
        finish(&mut run, out);
        if !whole {
            return false;
        }
        // Along the walls, for what the squares left there.
        let edge = |p: &V2| {
            (0..2).any(|k| {
                (p[k] - stock[0][k] + r).abs() < fine || (p[k] - stock[1][k] - r).abs() < fine
            })
        };
        for region in free {
            let rings = std::iter::once((&region.outer, true));
            let rings = rings.chain(region.holes.iter().map(|h| (h, false)));
            for (ring, outer) in rings {
                // Not round the block through air.
                if ring.iter().all(edge) {
                    continue;
                }
                // The wall to the right: anticlockwise inside an outline,
                // clockwise round an island.
                let n = ring.len();
                let twice: f64 = (0..n)
                    .map(|i| {
                        let (a, b) = (ring[i], ring[(i + 1) % n]);
                        a[0] * b[1] - a[1] * b[0]
                    })
                    .sum();
                let mut ring = ring.clone();
                if (twice > 0.0) != outer {
                    ring.reverse();
                }
                // From where the tool can come straight down, or down a
                // slope along the wall.
                match ring.iter().position(|p| level.bare(*p)) {
                    Some(k) => {
                        ring.rotate_left(k);
                        let mut p: Vec<V3> = ring.iter().map(|p| [p[0], p[1], z]).collect();
                        p.push(p[0]);
                        out.push(GcodePath::new(p));
                    }
                    None => out.push(ramped(&ring, above, z, ramp)),
                }
                for p in &ring {
                    level.cut(*p);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Cutter, Roughing};
    use super::*;
    use crate::brep::{Body, BooleanOp};
    use crate::cad::{Block, Frame, Tool};

    /// How wide the widest cut of paths at one level is, and how much of
    /// the metal a tool could get to is left: on squares of its own.
    ///
    /// The way down is counted only with `ramps`: it is not at the full
    /// depth.
    fn widest(
        paths: &[GcodePath],
        r: f64,
        z: f64,
        [lo, hi]: [V2; 2],
        part: &dyn Fn(V2) -> bool,
        ramps: bool,
    ) -> (f64, f64) {
        let h = r / 14.0;
        let count = [0, 1].map(|k| ((hi[k] - lo[k]) / h).ceil() as usize);
        let mut metal = vec![false; count[0] * count[1]];
        let mut all = 0usize;
        for y in 0..count[1] {
            for x in 0..count[0] {
                let p = [lo[0] + (x as f64 + 0.5) * h, lo[1] + (y as f64 + 0.5) * h];
                metal[y * count[0] + x] = !part(p);
                all += usize::from(!part(p));
            }
        }
        let mut take = |p: V2| {
            let mut n = 0;
            let span = |k: usize| {
                let a = ((p[k] - r - lo[k]) / h).floor().max(0.0) as usize;
                let b = (((p[k] + r - lo[k]) / h).ceil().max(0.0) as usize).min(count[k]);
                a..b
            };
            for y in span(1) {
                for x in span(0) {
                    let q = [lo[0] + (x as f64 + 0.5) * h, lo[1] + (y as f64 + 0.5) * h];
                    let i = y * count[0] + x;
                    if metal[i] && (q[0] - p[0]).hypot(q[1] - p[1]) <= r {
                        metal[i] = false;
                        n += 1;
                    }
                }
            }
            n
        };
        let step = 2.0 * h;
        let mut most = 0.0f64;
        let mut last: std::collections::VecDeque<(f64, f64)> = Default::default();
        for path in paths {
            for w in path.points.windows(2) {
                let long = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
                let n = (long / step).ceil().max(1.0) as usize;
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let p = [
                        w[0][0] + (w[1][0] - w[0][0]) * t,
                        w[0][1] + (w[1][1] - w[0][1]) * t,
                    ];
                    let zz = w[0][2] + (w[1][2] - w[0][2]) * t;
                    let gone = take(p) as f64 * h * h;
                    // On the way down a helix it is not the full depth.
                    if ramps || (zz <= z + 1e-9 && w[0][2] <= z + 1e-9) {
                        // Over the last half radius of the way: one step
                        // by itself is a few squares more or fewer.
                        last.push_back((long / n as f64, gone));
                        let mut way: f64 = last.iter().map(|l| l.0).sum();
                        while way - last[0].0 >= 0.5 * r {
                            way -= last.pop_front().unwrap().0;
                        }
                        if way >= 0.5 * r {
                            most = most.max(last.iter().map(|l| l.1).sum::<f64>() / way);
                        }
                    } else {
                        last.clear();
                    }
                }
            }
            last.clear();
        }
        let left = metal.iter().filter(|m| **m).count();
        (most, left as f64 / all as f64)
    }

    #[test]
    fn round_a_boss_the_cut_stays_as_wide_as_asked() {
        // A plate with a boss on it: all round the boss goes, from outside.
        let base = Body::cuboid([60.0, 40.0, 5.0]);
        let boss = Body::cuboid([20.0, 14.0, 10.0])
            .translated([0.0, 0.0, 7.5])
            .unwrap();
        let part = base.boolean(&boss, BooleanOp::Union, 1e-3).unwrap();
        let mill = Milling::new(&part, &Frame::XY.offset(12.5), 0.01).unwrap();
        let cutter = Cutter::flat(8.0);
        let how = Roughing::new(10.0, 2.0);
        let paths = mill.adaptive(&cutter, &how).unwrap();
        assert!(!paths.is_empty());
        // Nothing goes into the part.
        for p in paths.iter().flat_map(|p| &p.points) {
            let low = mill.lowest(&cutter, [p[0], p[1]]).unwrap_or(f64::MIN);
            assert!(p[2] >= low - 0.02, "{p:?} is under {low}");
        }
        let boss = |p: V2| p[0].abs() < 10.0 && p[1].abs() < 7.0;
        let all = [[-30.0, -20.0], [30.0, 20.0]];
        let (wide, left) = widest(&paths, 4.0, -10.0, all, &boss, false);
        assert!(wide < 2.8, "the cut got {wide} wide");
        assert!(left < 0.01, "{left} of the metal is left");
    }

    #[test]
    fn a_pocket_is_entered_down_a_helix() {
        let block = Body::cuboid([60.0, 40.0, 20.0]);
        let hole = Body::cuboid([40.0, 24.0, 20.0])
            .translated([0.0, 0.0, 5.0])
            .unwrap();
        let part = block.boolean(&hole, BooleanOp::Difference, 1e-3).unwrap();
        let mill = Milling::new(&part, &Frame::XY.offset(10.0), 0.01).unwrap();
        let cutter = Cutter::flat(8.0);
        let how = Roughing::new(15.0, 1.6);
        let paths = mill.adaptive(&cutter, &how).unwrap();
        // It starts at the top and comes down turning, never straight.
        let first = &paths[0].points;
        assert!(first[0][2].abs() < 1e-9);
        let down = first.iter().position(|p| p[2] <= -15.0 + 1e-9).unwrap();
        assert!(down > 24, "it is down in {down} steps");
        for w in first[..=down].windows(2) {
            let along = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
            assert!(w[0][2] - w[1][2] <= along * 0.06, "{w:?} is steep");
        }
        let walls = |p: V2| !(p[0].abs() < 20.0 && p[1].abs() < 12.0);
        let all = [[-30.0, -20.0], [30.0, 20.0]];
        let (wide, left) = widest(&paths, 4.0, -15.0, all, &walls, false);
        // A slot would be 8 wide, and the rounds of `rough` start with one.
        assert!(wide < 2.8, "the cut got {wide} wide");
        // But for the four corners that a round tool leaves: 1.43%.
        assert!(left < 0.0145, "{left} of the pocket is left");
        let plain = mill.rough(&cutter, &how).unwrap();
        let (plain, _) = widest(&plain, 4.0, -15.0, all, &walls, true);
        assert!(plain > 7.0, "{plain}");
        // And the block it leaves is the part, with the corners' metal.
        let mut stock = Block::new([-30.0, -20.0, -20.0], [30.0, 20.0, 0.0], 0.5).unwrap();
        let tool = Tool::new(cutter, 20.0, 40.0, 20.0);
        let crashes = stock.run(&paths, &tool, 5.0, &[]).unwrap();
        assert!(crashes.is_empty(), "{crashes:?}");
        let pocket = 40.0 * 24.0 * 15.0;
        let gone = 60.0 * 40.0 * 20.0 - stock.volume();
        assert!(
            gone > 0.96 * pocket && gone < 1.001 * pocket,
            "{gone} of {pocket}"
        );
    }
}
