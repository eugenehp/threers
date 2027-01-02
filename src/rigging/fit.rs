//! A skeleton put in a figure.
//!
//! The figure is filled with cells, and the five places furthest along it from
//! its middle are its hands, its feet and the top of its head. The joints go
//! on the lines from there to the middle, where the limbs say: an arm ends
//! where it becomes much thicker, the legs where they become one.
//!
//! It is tried as it is and then with what is thin taken off, which parts an
//! arm from a side it lies against; and as one that stands, and then as one
//! that does not. Last, it is taken as one whose arms hang down its sides
//! and are sunk in them: there the hands are no ends of it, and the arms are
//! found level by level, as what makes its sides thicker than a body alone.

use super::{add, cross, dot, fail, lerp, norm, scale, sub, unit, Joint, Rig, RigError, Skin, V3};
use crate::core::BufferGeometry;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// How [`Rig::fit`] looks at a mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitOptions {
    /// Which way is up in the mesh.
    pub up: V3,
    /// Which way the figure looks. `None` goes by its feet, and by +z where
    /// they do not say.
    pub front: Option<V3>,
    /// How many cells high it is taken to be. More finds thinner limbs and
    /// takes longer.
    pub cells: usize,
    /// Looks for five fingers on each hand, and gives each three joints. A
    /// hand whose fingers lie together, or a fist, is refused then, unless
    /// [`fists`](Self::fists) is set.
    pub fingers: bool,
    /// With [`fingers`](Self::fingers): a hand whose five fingers are not
    /// found, as in a fist or a mitten, gets none and ends at its tip,
    /// where the figure would be refused. Each hand on its own: ask
    /// [`Rig::joint`] for `LeftHandIndex1` to know.
    pub fists: bool,
}

impl Default for FitOptions {
    fn default() -> Self {
        FitOptions {
            up: [0.0, 1.0, 0.0],
            front: None,
            cells: 96,
            fingers: false,
            fists: false,
        }
    }
}

impl Rig {
    /// A skeleton for a figure with a head, two arms and two legs, standing
    /// with its arms away from its body.
    ///
    /// The joints have the names that Mixamo gives them, without the prefix:
    /// `Hips`, `Spine`, `LeftArm`, `RightUpLeg`, and with
    /// [`FitOptions::fingers`] `LeftHandIndex1` to `3` and the like. The mesh
    /// may be of several pieces and have small holes. Its arms may hang by
    /// its sides and lie against them, or be sunk into them by up to half
    /// of how thick they are, if they hang straight down; deeper than that
    /// nothing in the shape says where they are, and it is refused.
    ///
    /// A figure that stands is measured by its height. One that sits or
    /// kneels, or has a leg up, is taken by how its limbs join and where
    /// they bend: a knee, an ankle or an elbow is put where the lines of
    /// the limb's two straight parts meet. One with a tail or
    /// wings, or whose limbs lie against each other, is refused or comes out
    /// wrong: look at [`Rig::joints`] and move what is off.
    pub fn fit(geometry: &BufferGeometry, options: &FitOptions) -> Result<Rig, RigError> {
        let skin = Skin::new(geometry)?;
        let up = unit(options.up);
        if !(norm(up) > 0.5) || options.cells < 24 || options.cells > 400 {
            return fail("up has to point somewhere, and the cells be 24 to 400");
        }
        let some = if up[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let x = unit(cross(some, up));
        let z = cross(x, up);
        let cells = Cells::new(&skin, [x, up, z], options.cells)?;
        // As it is, and then with what is thin taken off it: that parts an
        // arm from the side it lies against.
        let mut why: Vec<RigError> = Vec::new();
        for stands in [true, false] {
            for thin in [0.0, 1.0, 1.8, 2.6] {
                let cells = cells.without(thin);
                let found = cells.limbs().and_then(|(tips, paths)| match stands {
                    true => fit(&cells, &skin, &tips, &paths, options, false),
                    false => posed(&cells, &skin, tips, &paths, options),
                });
                match found {
                    Ok(rig) => return Ok(rig),
                    Err(e) if thin == 0.0 => why.push(e),
                    Err(_) => {}
                }
            }
        }
        // Last, as one that stands with its arms down its sides and in them
        // a little: there a hand is no end of it. Looked at twice as finely,
        // for what parts such an arm from a side is slight.
        let fine = Cells::new(&skin, [x, up, z], (2 * options.cells).min(400))?;
        let found = fine
            .ends_of()
            .and_then(|(tips, paths)| fit(&fine, &skin, &tips, &paths, options, true));
        match found {
            Ok(rig) => return Ok(rig),
            // Why not, if it is its arms that it was refused for.
            Err(e) if why.first().is_some_and(|w| w.0.starts_with("an arm")) => return Err(e),
            Err(_) => {}
        }
        match &why[..] {
            [stands, other] if stands != other => fail(format!(
                "{stands}; and taken as one that does not stand, {other}"
            )),
            _ => Err(why.swap_remove(0)),
        }
    }
}

/// The inside of a mesh as cells in a grid, in a frame whose y is up.
struct Cells {
    axes: [V3; 3],
    lo: V3,
    step: f64,
    n: [usize; 3],
    /// How far each cell is from the outside, in cells; 0 is outside.
    deep: Vec<f32>,
    /// How much was taken off all round, as a length.
    off: f64,
}

impl Cells {
    fn new(skin: &Skin, axes: [V3; 3], high: usize) -> Result<Cells, RigError> {
        let turn = |p: V3| axes.map(|a| dot(a, p));
        let points: Vec<V3> = skin.points.iter().map(|p| turn(*p)).collect();
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for p in skin.triangles.iter().flatten().map(|&i| points[i]) {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let step = (hi[1] - lo[1]) / high as f64;
        Cells::fill(&points, &skin.triangles, axes, [lo, hi], step, false)
    }

    /// The cells of a box in a frame, from the skin's points there. With a
    /// `floor`, the box's lowest layer is a wall that closes what is cut off
    /// there.
    fn fill(
        points: &[V3],
        triangles: &[[usize; 3]],
        axes: [V3; 3],
        [lo, hi]: [V3; 2],
        step: f64,
        floor: bool,
    ) -> Result<Cells, RigError> {
        let n = [0, 1, 2].map(|k| ((hi[k] - lo[k]) / step).ceil() as usize + 3);
        if !(step > 0.0) || n[0] * n[1] * n[2] > 64_000_000 {
            return fail("it is not taller than wide, as a figure is");
        }
        let mut lo = lo.map(|c| c - 1.5 * step);
        if floor {
            lo[1] += 1.5 * step;
        }
        let id = |c: [usize; 3]| (c[2] * n[1] + c[1]) * n[0] + c[0];
        // 1 is skin, 2 outside, 3 a wall.
        let mut kind = vec![0u8; n[0] * n[1] * n[2]];
        let within = |p: V3| {
            let c = [0, 1, 2].map(|k| ((p[k] - lo[k]) / step).floor());
            let is = (0..3).all(|k| c[k] >= 1.0 && c[k] < (n[k] - 1) as f64);
            is.then(|| c.map(|c| c as usize))
        };
        for t in triangles {
            let [a, b, c] = t.map(|i| points[i]);
            let out = |k: usize| {
                let (low, high) = (lo[k], lo[k] + n[k] as f64 * step);
                (a[k] < low && b[k] < low && c[k] < low)
                    || (a[k] > high && b[k] > high && c[k] > high)
            };
            if out(0) || out(1) || out(2) {
                continue;
            }
            let long = norm(sub(b, a)).max(norm(sub(c, b))).max(norm(sub(a, c)));
            let m = (long / (0.5 * step)).ceil().max(1.0) as usize;
            for i in 0..=m {
                for j in 0..=m - i {
                    let (s, t) = (i as f64 / m as f64, j as f64 / m as f64);
                    let p = add(a, add(scale(sub(b, a), s), scale(sub(c, a), t)));
                    if let Some(cell) = within(p) {
                        kind[id(cell)] = 1;
                    }
                }
            }
        }
        if floor {
            for x in 0..n[0] {
                for z in 0..n[2] {
                    kind[id([x, 0, z])] = 3;
                    kind[id([x, 1, z])] = 3;
                }
            }
        }
        let far = [n[0] - 1, n[1] - 1, n[2] - 1];
        let mut stack = vec![far];
        kind[id(far)] = 2;
        while let Some(c) = stack.pop() {
            for k in 0..3 {
                for way in [-1i64, 1] {
                    let to = c[k] as i64 + way;
                    if to < 0 || to >= n[k] as i64 {
                        continue;
                    }
                    let mut d = c;
                    d[k] = to as usize;
                    if kind[id(d)] == 0 {
                        kind[id(d)] = 2;
                        stack.push(d);
                    }
                }
            }
        }
        // The distance to the outside, an axis at a time.
        let far = 1e12f32;
        let mut deep: Vec<f32> = kind
            .iter()
            .map(|&k| if k >= 2 { 0.0 } else { far })
            .collect();
        let strides = [1, n[0], n[0] * n[1]];
        for k in 0..3 {
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            let mut line = vec![0.0f32; n[k]];
            for i in 0..n[a] {
                for j in 0..n[b] {
                    let first = i * strides[a] + j * strides[b];
                    for (m, l) in line.iter_mut().enumerate() {
                        *l = deep[first + m * strides[k]];
                    }
                    lower(&mut line);
                    for (m, l) in line.iter().enumerate() {
                        deep[first + m * strides[k]] = *l;
                    }
                }
            }
        }
        deep.iter_mut().for_each(|d| *d = d.sqrt());
        Ok(Cells {
            axes,
            lo,
            step,
            n,
            deep,
            off: 0.0,
        })
    }

    /// The same with so many cells taken off all round.
    fn without(&self, thin: f32) -> Cells {
        Cells {
            deep: self.deep.iter().map(|d| (d - thin).max(0.0)).collect(),
            off: f64::from(thin) * self.step,
            ..*self
        }
    }

    fn cell(&self, i: usize) -> [usize; 3] {
        let (w, h) = (self.n[0], self.n[1]);
        [i % w, i / w % h, i / (w * h)]
    }

    /// The middle of a cell, in the frame whose y is up.
    fn at(&self, i: usize) -> V3 {
        let c = self.cell(i);
        [0, 1, 2].map(|k| self.lo[k] + (c[k] as f64 + 0.5) * self.step)
    }

    fn id(&self, p: V3) -> Option<usize> {
        let c = [0, 1, 2].map(|k| ((p[k] - self.lo[k]) / self.step).floor());
        if (0..3).any(|k| c[k] < 0.0 || c[k] >= self.n[k] as f64) {
            return None;
        }
        let c = c.map(|c| c as usize);
        Some((c[2] * self.n[1] + c[1]) * self.n[0] + c[0])
    }

    fn home(&self, p: V3) -> V3 {
        let [x, y, z] = self.axes;
        add(scale(x, p[0]), add(scale(y, p[1]), scale(z, p[2])))
    }

    /// The cells inside round one, and how many steps away they are. None is
    /// at the grid's edge, which is outside.
    fn round(&self, i: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        let (w, l) = (self.n[0] as i64, (self.n[0] * self.n[1]) as i64);
        (0..27).filter(|k| *k != 13).filter_map(move |k: i64| {
            let d = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
            let j = (i as i64 + d[0] + d[1] * w + d[2] * l) as usize;
            let far = ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as f32).sqrt();
            (self.deep[j] > 0.0).then_some((j, far))
        })
    }

    /// How far each cell is from the nearest of some, and the next one on the
    /// way there. `central` ways keep to the middle of what they go through.
    fn ways(&self, from: &[usize], central: bool) -> (Vec<f32>, Vec<u32>) {
        #[derive(PartialEq)]
        struct Far(f32);
        impl Eq for Far {}
        impl PartialOrd for Far {
            fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(o))
            }
        }
        impl Ord for Far {
            fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                self.0.total_cmp(&o.0)
            }
        }
        let mut far = vec![f32::INFINITY; self.deep.len()];
        let mut next = vec![u32::MAX; self.deep.len()];
        let mut heap = BinaryHeap::new();
        for &i in from {
            far[i] = 0.0;
            heap.push(Reverse((Far(0.0), i)));
        }
        while let Some(Reverse((Far(d), i))) = heap.pop() {
            if d > far[i] {
                continue;
            }
            for (j, step) in self.round(i) {
                let cost = if central {
                    step * (0.02 + 1.0 / (self.deep[j] * self.deep[j]))
                } else {
                    step
                };
                if d + cost < far[j] {
                    far[j] = d + cost;
                    next[j] = i as u32;
                    heap.push(Reverse((Far(d + cost), j)));
                }
            }
        }
        (far, next)
    }

    /// The five ends furthest along the figure, and the way from each to its
    /// middle.
    fn limbs(&self) -> Result<([V3; 5], Vec<Vec<V3>>), RigError> {
        let (tips, paths) = self.ends_of()?;
        match <[V3; 5]>::try_from(tips) {
            Ok(tips) => Ok((tips, paths)),
            Err(tips) => fail(format!(
                "it has {} limbs: a figure has a head, two arms and two legs, apart",
                tips.len()
            )),
        }
    }

    /// Up to five ends furthest along the figure, and the way from each to
    /// its middle.
    fn ends_of(&self) -> Result<(Vec<V3>, Vec<Vec<V3>>), RigError> {
        let inside: Vec<usize> = (0..self.deep.len())
            .filter(|&i| self.deep[i] > 0.0)
            .collect();
        let sum = inside.iter().fold([0.0; 3], |s, &i| add(s, self.at(i)));
        let mean = scale(sum, 1.0 / inside.len().max(1) as f64);
        let Some(mut middle) = inside.iter().copied().min_by(|&a, &b| {
            let off = |i| norm(sub(self.at(i), mean));
            off(a).total_cmp(&off(b))
        }) else {
            return fail("there is nothing in it");
        };
        while let Some((j, _)) = self
            .round(middle)
            .filter(|r| self.deep[r.0] > self.deep[middle])
            .max_by(|a, b| self.deep[a.0].total_cmp(&self.deep[b.0]))
        {
            middle = j;
        }
        Ok(self.ends(middle, 5, 0.1 * self.n[1] as f64))
    }

    /// Up to `most` ends that are furthest along what hangs together with a
    /// cell, each more than `least` cells from the ways to those before it,
    /// and the way from each to that cell.
    fn ends(&self, middle: usize, most: usize, least: f64) -> (Vec<V3>, Vec<Vec<V3>>) {
        let (_, home) = self.ways(&[middle], true);
        let mut known = vec![middle];
        let mut tips = Vec::new();
        let mut paths = Vec::new();
        for _ in 0..most {
            let (far, _) = self.ways(&known, false);
            let end = (0..self.deep.len()).filter(|&i| self.deep[i] > 0.0 && far[i].is_finite());
            let end = end.max_by(|&a, &b| far[a].total_cmp(&far[b]));
            let Some(end) = end.filter(|&e| f64::from(far[e]) > least) else {
                break;
            };
            let mut path = vec![end];
            let mut i = end;
            while home[i] != u32::MAX {
                i = home[i] as usize;
                path.push(i);
            }
            known.extend(&path);
            tips.push(self.at(end));
            paths.push(path.into_iter().map(|i| self.at(i)).collect());
        }
        (tips, paths)
    }

    /// How far inside a place is, as a length; 0 is outside.
    fn inside(&self, p: V3) -> f64 {
        match self.id(p).map(|i| f64::from(self.deep[i])) {
            Some(d) if d > 0.0 => d * self.step + self.off,
            _ => 0.0,
        }
    }

    /// The slice through a place, across a way: its cells that hang together
    /// with that place.
    fn slice(&self, p: V3, way: V3) -> Vec<usize> {
        let Some(start) = self.id(p).filter(|&i| self.deep[i] > 0.0) else {
            return Vec::new();
        };
        let mut seen = std::collections::HashSet::from([start]);
        let mut out = vec![start];
        let mut n = 0;
        while n < out.len() {
            for (j, _) in self.round(out[n]) {
                let off = dot(sub(self.at(j), p), way).abs();
                if off <= 0.6 * self.step && seen.insert(j) {
                    out.push(j);
                }
            }
            n += 1;
        }
        out
    }

    fn mean(&self, cells: &[usize]) -> V3 {
        let sum = cells.iter().fold([0.0; 3], |s, &i| add(s, self.at(i)));
        scale(sum, 1.0 / cells.len().max(1) as f64)
    }
}

/// The lower envelope of a parabola on each sample: squared distances along a
/// line (Felzenszwalb and Huttenlocher).
fn lower(line: &mut [f32]) {
    let n = line.len();
    let f: Vec<f64> = line.iter().map(|&x| f64::from(x)).collect();
    let (mut v, mut z) = (vec![0usize; n], vec![0.0f64; n + 1]);
    let mut k = 0;
    (z[0], z[1]) = (f64::NEG_INFINITY, f64::INFINITY);
    for q in 1..n {
        let meet = |p: usize| {
            let (a, b) = ((q * q) as f64, (p * p) as f64);
            ((f[q] + a) - (f[p] + b)) / (2.0 * (q - p) as f64)
        };
        let mut s = meet(v[k]);
        while s <= z[k] {
            k -= 1;
            s = meet(v[k]);
        }
        k += 1;
        v[k] = q;
        (z[k], z[k + 1]) = (s, f64::INFINITY);
    }
    k = 0;
    for (q, l) in line.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let d = q as f64 - v[k] as f64;
        *l = (d * d + f[v[k]]) as f32;
    }
}

const UP: V3 = [0.0, 1.0, 0.0];

/// A place a share of the way along a line of places.
fn along(path: &[V3], share: f64) -> V3 {
    let long: f64 = path.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
    let mut left = share * long;
    for w in path.windows(2) {
        let l = norm(sub(w[1], w[0]));
        if left <= l {
            return lerp(w[0], w[1], left / l.max(1e-300));
        }
        left -= l;
    }
    path[path.len() - 1]
}

/// The joint in the middle of a limb: where it bends, or else at `share`.
fn hinge(path: &[V3], share: f64) -> V3 {
    let (a, b) = (path[0], path[path.len() - 1]);
    let way = unit(sub(b, a));
    let off = |p: V3| {
        let d = sub(p, a);
        norm(sub(d, scale(way, dot(d, way))))
    };
    let bent = (0..=20)
        .map(|i| along(path, share - 0.15 + 0.3 * f64::from(i) / 20.0))
        .max_by(|p, q| off(*p).total_cmp(&off(*q)));
    match bent {
        Some(p) if off(p) > 0.12 * norm(sub(b, a)) => p,
        _ => along(path, share),
    }
}

/// A path without the steps of its cells.
/// Where a limb bends, more closely than [`hinge`] has it: where the lines
/// of its two straight parts come nearest to each other. The way along a
/// limb cuts the corner of a bend, and its straight parts do not.
///
/// `None` for a limb that is nearly straight, or one too short to tell.
fn corner(path: &[V3], near: V3) -> Option<V3> {
    let at = (0..path.len())
        .min_by(|&a, &b| norm(sub(path[a], near)).total_cmp(&norm(sub(path[b], near))))?;
    // A part's line: through the middle of it, away from its ends.
    let line = |part: &[V3]| -> Option<(V3, V3)> {
        let n = part.len();
        let some = &part[n * 2 / 10..(n * 65 / 100).max(n * 2 / 10)];
        if some.len() < 4 {
            return None;
        }
        let mean = |p: &[V3]| {
            scale(
                p.iter().fold([0.0; 3], |s, q| add(s, *q)),
                1.0 / p.len() as f64,
            )
        };
        let (a, b) = some.split_at(some.len() / 2);
        let way = sub(mean(b), mean(a));
        (norm(way) > 1e-12).then(|| (mean(some), unit(way)))
    };
    let back: Vec<V3> = path[at..].iter().rev().copied().collect();
    let ((p, u), (q, v)) = (line(&path[..=at])?, line(&back)?);
    let turn = dot(u, v);
    // Both lines run towards the bend: straight on is −1.
    if turn < -0.94 {
        return None;
    }
    let w = sub(p, q);
    let (d, e) = (dot(u, w), dot(v, w));
    let low = 1.0 - turn * turn;
    if low < 1e-9 {
        return None;
    }
    let (s, t) = ((turn * e - d) / low, (e - turn * d) / low);
    let found = lerp(add(p, scale(u, s)), add(q, scale(v, t)), 0.5);
    let long: f64 = path.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
    (norm(sub(found, near)) < 0.15 * long).then_some(found)
}

fn smooth(path: &[V3], times: usize) -> Vec<V3> {
    let mut p = path.to_vec();
    for _ in 0..times {
        for i in 1..p.len().saturating_sub(1) {
            p[i] = add(scale(p[i], 0.5), scale(add(p[i - 1], p[i + 1]), 0.25));
        }
    }
    p
}

struct Leg {
    hip: V3,
    knee: V3,
    ankle: V3,
    ball: V3,
    toe: V3,
}

/// What a skeleton is made from, the left of each pair first.
struct Parts {
    hips: V3,
    neck: V3,
    skull: V3,
    /// The top of the head.
    crown: V3,
    arms: Vec<Arm>,
    legs: [Leg; 2],
}

struct Arm {
    shoulder: V3,
    elbow: V3,
    wrist: V3,
    tip: V3,
}

/// An arm that hangs beside the body, which it may lie against under the
/// shoulder: `None` for one that is held away. The way from the hand leaves
/// such an arm where it first touches, so its shoulder is looked for on the
/// arm's own line, under where that comes out of the body.
fn hanging(cells: &Cells, path: &[V3], thick: &[f64], tall: f64, up: V3) -> Option<Arm> {
    let first = (0.2 * tall / cells.step) as usize;
    let mut leave = None;
    for i in first.max(8)..path.len() {
        let mut some = thick[3..i].to_vec();
        some.sort_by(f64::total_cmp);
        if thick[i] > 2.0 * some[some.len() / 2] {
            leave = Some(i);
            break;
        }
    }
    let leave = leave?.checked_sub(2)?;
    let from = path[leave];
    let way = unit(sub(from, path[leave * 6 / 10]));
    // Within 40 degrees of straight down.
    if dot(way, up) < 0.77 {
        return None;
    }
    let wide = cells.inside(path[leave.saturating_sub(3)]);
    let mut out = None;
    for i in 1..(0.4 * tall / cells.step) as usize {
        let p = add(from, scale(way, i as f64 * 0.5 * cells.step));
        if cells.inside(p) == 0.0 {
            out = Some(add(p, scale(way, cells.off)));
            break;
        }
    }
    let shoulder = sub(out?, scale(way, 1.2 * wide));
    if dot(sub(shoulder, from), way) < 0.0 {
        return None;
    }
    let mut limb = vec![shoulder];
    limb.extend(path[..=leave].iter().rev());
    Some(Arm {
        shoulder,
        elbow: hinge(&limb, 0.423),
        wrist: along(&limb, 0.754),
        tip: add(
            path[0],
            scale(unit(sub(path[0], path[leave / 4])), cells.off),
        ),
    })
}

/// A finger: its three joints from the palm out, and its tip.
struct Finger {
    joints: [V3; 3],
    tip: V3,
}

/// The fingers of a hand, the thumb first and the smallest last. The hand is
/// what is past `wrist` towards `tip`, both in the frame of `axes`, and it is
/// looked at again in cells of its own, much smaller than the figure's.
fn fingers(skin: &Skin, axes: [V3; 3], wrist: V3, tip: V3) -> Result<Vec<Finger>, RigError> {
    if !(norm(sub(tip, wrist)) > 0.0) {
        return fail("a hand has no length");
    }
    // Cut a little up the arm, so that all of the thumb is past the cut.
    let wrist = lerp(wrist, tip, -0.3);
    let long = norm(sub(tip, wrist));
    let y = unit(sub(tip, wrist));
    let some = if y[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let x = unit(cross(some, y));
    let z = cross(x, y);
    let to = |p: &V3| {
        let q = sub(axes.map(|a| dot(a, *p)), wrist);
        [dot(q, x), dot(q, y), dot(q, z)]
    };
    let back = |q: V3| {
        add(
            wrist,
            add(scale(x, q[0]), add(scale(y, q[1]), scale(z, q[2]))),
        )
    };
    let points: Vec<V3> = skin.points.iter().map(to).collect();
    let step = long / 80.0;
    let reach = 0.7 * long;
    let space = [[-reach, 0.0, -reach], [reach, 1.3 * long, reach]];
    let cells = Cells::fill(&points, &skin.triangles, [x, y, z], space, step, true)?;
    // Where the arm was cut: the cell inside that is nearest to its middle.
    let near = (0..cells.deep.len())
        .filter(|&i| cells.deep[i] > 0.0 && cells.cell(i)[1] < 5)
        .min_by(|&a, &b| norm(cells.at(a)).total_cmp(&norm(cells.at(b))));
    let Some(start) = near.filter(|&i| norm(cells.at(i)) < 0.5 * long) else {
        return fail("a hand is not where its arm ends");
    };
    let (_, paths) = cells.ends(start, 5, 0.15 * long / step);
    if paths.len() != 5 {
        return fail(format!(
            "a hand has {} fingers that are apart: it needs five",
            paths.len()
        ));
    }
    // Each from its tip to where it is as thick as two: the web.
    let mut found = Vec::new();
    for path in &paths {
        let path = smooth(path, 4);
        let n = path.len();
        let thick: Vec<f64> = (0..n)
            .map(|i| {
                let (a, b) = (i.saturating_sub(3), (i + 3).min(n - 1));
                cells.slice(path[i], unit(sub(path[b], path[a]))).len() as f64
            })
            .collect();
        let first = ((0.09 * long / step) as usize).max(4);
        let web = (first..n).find(|&i| {
            let mut some = thick[2..i].to_vec();
            some.sort_by(f64::total_cmp);
            thick[i] > 1.8 * some[some.len() / 2]
        });
        let Some(web) = web else {
            return fail("a finger does not end at a palm");
        };
        found.push((path, web));
    }
    let base = |f: &(Vec<V3>, usize)| f.0[f.1];
    // The thumb leaves the hand nearest to the wrist.
    let thumb = (0..5)
        .min_by(|&a, &b| base(&found[a])[1].total_cmp(&base(&found[b])[1]))
        .unwrap_or(0);
    let rest: Vec<usize> = (0..5).filter(|&i| i != thumb).collect();
    let mean = rest.iter().fold([0.0; 3], |s, &i| add(s, base(&found[i])));
    let mut across = sub(base(&found[thumb]), scale(mean, 0.25));
    across[1] = 0.0;
    let across = unit(across);
    let mut order = rest;
    order.sort_by(|&a, &b| dot(base(&found[b]), across).total_cmp(&dot(base(&found[a]), across)));
    order.insert(0, thumb);
    let mut out = Vec::new();
    for i in order {
        let (path, web) = &found[i];
        let seen: Vec<V3> = path[..=*web].iter().rev().copied().collect();
        let visible: f64 = seen.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
        let rest = &path[*web..];
        let left: f64 = rest.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
        // How far into the hand its first joint is, along the way to the wrist.
        let inward = |by: f64| along(rest, (by * visible / left.max(1e-300)).min(0.8));
        let joints = if i == thumb {
            [inward(0.9), path[*web], along(&seen, 0.5)]
        } else {
            let first = inward(0.25);
            let mut whole = vec![first];
            whole.extend(&seen);
            [first, along(&whole, 0.45), along(&whole, 0.72)]
        };
        out.push(Finger {
            joints: joints.map(back),
            tip: back(path[0]),
        });
    }
    Ok(out)
}

///
/// With `sunk`, its hands are not among its ends: its arms are looked for
/// down its sides.
fn fit(
    cells: &Cells,
    skin: &Skin,
    tips: &[V3],
    paths: &[Vec<V3>],
    options: &FitOptions,
    sunk: bool,
) -> Result<Rig, RigError> {
    if tips.len() < if sunk { 3 } else { 5 } {
        return fail("it has no head over two legs");
    }
    let mut order: Vec<usize> = (0..tips.len()).collect();
    order.sort_by(|&a, &b| tips[a][1].total_cmp(&tips[b][1]));
    let feet = [order[0], order[1]];
    let ground = tips[feet[0]][1].min(tips[feet[1]][1]) - cells.off;
    let tall = cells.n[1] as f64 * cells.step;
    if tips[feet[1]][1] - ground > 0.2 * tall {
        return fail("it does not stand on two feet");
    }
    let flat = |p: V3| [p[0], 0.0, p[2]];
    let (head, hands, side) = if sunk {
        // Across it is the way its chest is widest.
        let chest = (0..cells.deep.len())
            .filter(|&i| cells.deep[i] > 0.0)
            .map(|i| cells.at(i))
            .filter(|p| (0.55 * tall..0.8 * tall).contains(&(p[1] - ground)));
        let chest: Vec<V3> = chest.collect();
        let mean = scale(
            chest.iter().fold([0.0; 3], |s, p| add(s, *p)),
            1.0 / chest.len().max(1) as f64,
        );
        let (mut xx, mut xz, mut zz) = (0.0, 0.0, 0.0);
        for p in &chest {
            let d = sub(*p, mean);
            xx += d[0] * d[0];
            xz += d[0] * d[2];
            zz += d[2] * d[2];
        }
        let turn = 0.5 * f64::atan2(2.0 * xz, xx - zz);
        (order[order.len() - 1], None, [turn.cos(), 0.0, turn.sin()])
    } else {
        let rest = [order[2], order[3], order[4]];
        // The two furthest apart sideways are the hands.
        let pairs = [[0, 1, 2], [0, 2, 1], [1, 2, 0]].map(|p| p.map(|i| rest[i]));
        let wide = |p: &[usize; 3]| norm(flat(sub(tips[p[0]], tips[p[1]])));
        let [one, two, head] = pairs
            .into_iter()
            .max_by(|a, b| wide(a).total_cmp(&wide(b)))
            .unwrap();
        let side = unit(flat(sub(tips[one], tips[two])));
        (head, Some([one, two]), side)
    };

    // Which way it looks.
    let mut front = cross(side, UP);
    let given = options
        .front
        .map(|f| flat(cells.axes.map(|a| dot(a, f))))
        .filter(|f| norm(*f) > 1e-9);
    let mut toes = 0.0;
    for &f in &feet {
        let leg = paths[f].iter().find(|p| p[1] > ground + 0.1 * tall);
        let Some(&leg) = leg else { continue };
        let low = (0..cells.deep.len())
            .filter(|&i| cells.deep[i] > 0.0)
            .map(|i| cells.at(i))
            .filter(|p| p[1] < ground + 0.05 * tall)
            .filter(|p| norm(flat(sub(*p, leg))) < 0.2 * tall);
        let (lo, hi) = low
            .map(|p| dot(sub(p, leg), front))
            .fold((0.0f64, 0.0f64), |m, d| (m.0.min(d), m.1.max(d)));
        toes += lo + hi;
    }
    let way = match given {
        Some(g) => dot(front, g),
        None if toes.abs() > 0.02 * tall => toes,
        None => dot(front, cells.axes.map(|a| a[2])),
    };
    if way < 0.0 {
        front = scale(front, -1.0);
    }
    let left = cross(UP, front);
    let by_side = |a: usize, b: usize| {
        if dot(sub(tips[a], tips[b]), left) > 0.0 {
            [a, b]
        } else {
            [b, a]
        }
    };
    let hands = hands.map(|[one, two]| by_side(one, two));
    let feet = by_side(feet[0], feet[1]);

    // The legs end where a level slice through one is through the other.
    let mut crotch = None;
    for p in &paths[feet[0]] {
        if p[1] < ground + 0.15 * tall {
            continue;
        }
        let slice: std::collections::HashSet<usize> = cells.slice(*p, UP).into_iter().collect();
        let other = paths[feet[1]]
            .iter()
            .filter(|q| q[1] > ground + 0.15 * tall);
        if other
            .filter_map(|q| cells.id(*q))
            .any(|i| slice.contains(&i))
        {
            crotch = Some(p[1]);
            break;
        }
    }
    let Some(crotch) = crotch else {
        return fail("its legs do not meet");
    };
    let leg = crotch - ground;
    if !(0.15 * tall..0.8 * tall).contains(&leg) {
        return fail("its legs are not apart");
    }
    // A leg that is bent is longer than it is high.
    let both = paths[feet[0]].iter().rev().zip(paths[feet[1]].iter().rev());
    let same = both.take_while(|(p, q)| p == q).count();
    for f in feet {
        let own = &paths[f][..paths[f].len() - same.min(paths[f].len())];
        let long: f64 = own.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
        if long > 1.8 * leg {
            return fail("its legs are bent: it does not stand");
        }
    }
    let between = lerp(tips[feet[0]], tips[feet[1]], 0.5);
    let legs = feet.map(|f| {
        let path = smooth(&paths[f], 8);
        let level = |y: f64| {
            let p = path.iter().find(|p| p[1] >= y).copied().unwrap_or(tips[f]);
            let slice = cells.slice(p, UP);
            if slice.is_empty() {
                p
            } else {
                cells.mean(&slice)
            }
        };
        let top = level(crotch - 2.0 * cells.step);
        let hip = add(top, [0.0, 0.1 * leg, 0.0]);
        let ankle = level(ground + 0.09 * leg);
        let steps = 24;
        let shin: Vec<V3> = (0..=steps)
            .map(|i| {
                let t = f64::from(i) / f64::from(steps);
                if i == 0 {
                    hip
                } else {
                    level(hip[1] + (ankle[1] - hip[1]) * t.max(0.15))
                }
            })
            .collect();
        let knee = hinge(&shin, 0.5);
        let low = (0..cells.deep.len())
            .filter(|&i| cells.deep[i] > 0.0)
            .map(|i| cells.at(i))
            .filter(|p| p[1] < ankle[1] && norm(flat(sub(*p, ankle))) < 0.5 * leg)
            .filter(|p| dot(sub(*p, between), left) * dot(sub(ankle, between), left) > 0.0);
        let far = low.map(|p| dot(sub(p, ankle), front)).fold(0.0, f64::max);
        let far = (far + cells.off).max(0.05 * leg);
        let floor = |d: f64, y: f64| {
            let p = add(ankle, scale(front, d));
            [p[0], ground + y * (ankle[1] - ground), p[2]]
        };
        Leg {
            hip,
            knee,
            ankle,
            ball: floor(0.65 * far, 0.4),
            toe: floor(far, 0.3),
        }
    });

    let mut arms = Vec::new();
    if hands.is_none() {
        let legs = [&paths[feet[0]][..], &paths[feet[1]][..]];
        arms = beside(cells, legs, left, front, ground, tall)?;
    }
    for h in hands.into_iter().flatten() {
        let path = smooth(&paths[h], 8);
        let thick: Vec<f64> = (0..path.len())
            .map(|i| {
                let (a, b) = (i.saturating_sub(4), (i + 4).min(path.len() - 1));
                cells.slice(path[i], unit(sub(path[b], path[a]))).len() as f64
            })
            .collect();
        let n = path.len();
        if let Some(arm) = hanging(cells, &path, &thick, tall, UP) {
            arms.push(arm);
            continue;
        }
        let mut some = thick[n * 15 / 100..(n * 45 / 100).max(n * 15 / 100 + 1)].to_vec();
        some.sort_by(f64::total_cmp);
        let usual = some[some.len() / 2];
        let Some(end) = (n * 30 / 100..n).find(|&i| thick[i] > 2.0 * usual) else {
            return fail("an arm does not end at a body");
        };
        // On the arm's own line, as far out as the body below is wide.
        let chest = lerp([0.0, crotch, 0.0], path[end], 0.6)[1];
        let trunk = paths[head].iter().chain(&path);
        let trunk = trunk.min_by(|a, b| (a[1] - chest).abs().total_cmp(&(b[1] - chest).abs()));
        let out = |p: V3| dot(sub(p, between), left).abs();
        let wide = trunk.map_or(0.0, |p| {
            let slice = cells.slice(*p, UP);
            slice.iter().map(|&i| out(cells.at(i))).fold(0.0, f64::max)
        });
        let (a, b) = (path[end / 2], path[end]);
        let t = (wide - out(a)) / (out(b) - out(a)).min(-1e-9);
        let on = lerp(a, b, t);
        let off = sub(on, b);
        let most = 0.06 * tall;
        let shoulder = add(b, scale(off, (most / norm(off).max(1e-300)).min(1.0)));
        let mut limb = vec![shoulder];
        limb.extend(path[..end].iter().rev());
        arms.push(Arm {
            shoulder,
            elbow: hinge(&limb, 0.423),
            wrist: along(&limb, 0.754),
            tip: add(path[0], scale(unit(sub(path[0], path[end / 4])), cells.off)),
        });
    }

    if arms
        .iter()
        .any(|a| norm(sub(a.tip, a.shoulder)) < 0.2 * tall)
    {
        return fail("an arm is too short to be one: its arms have to be apart from its body");
    }
    let hips = lerp(legs[0].hip, legs[1].hip, 0.5);
    let hips = add(hips, [0.0, 0.06 * leg, 0.0]);
    let between = lerp(arms[0].shoulder, arms[1].shoulder, 0.5);
    let top = add(tips[head], [0.0, cells.off, 0.0]);
    if !(top[1] > between[1] && between[1] > hips[1]) {
        return fail("its head is not over its shoulders, or those not over its hips");
    }
    // The neck is the narrowest slice over the shoulders.
    let mut narrow: Option<(usize, V3)> = None;
    for p in &paths[head] {
        let share = (p[1] - between[1]) / (top[1] - between[1]);
        if !(0.05..0.65).contains(&share) {
            continue;
        }
        let slice = cells.slice(*p, UP);
        if !slice.is_empty() && narrow.as_ref().is_none_or(|n| slice.len() < n.0) {
            narrow = Some((slice.len(), cells.mean(&slice)));
        }
    }
    let throat = narrow.map_or(lerp(between, top, 0.3), |n| n.1);
    let neck = lerp(between, throat, 0.5);
    let skull = lerp(throat, [throat[0], top[1], throat[2]], 0.12);
    let parts = Parts {
        hips,
        neck,
        skull,
        crown: [skull[0], top[1], skull[2]],
        arms,
        legs,
    };
    build(cells, skin, options, &parts)
}

/// The arms of a figure that hang down its sides, each against its side or
/// in it a little, the left first.
///
/// At each level the figure is measured from front to back, from its side
/// inwards. An arm is a rise there with a dip behind it, before the body
/// rises higher; where an arm is sunk by more than a third of itself there
/// is no such dip, and it is not found.
fn beside(
    cells: &Cells,
    legs: [&[V3]; 2],
    left: V3,
    front: V3,
    ground: f64,
    tall: f64,
) -> Result<Vec<Arm>, RigError> {
    let step = cells.step;
    let full = |p: V3| cells.id(p).is_some_and(|i| cells.deep[i] > 0.0);
    let upper = (0..cells.deep.len())
        .filter(|&i| cells.deep[i] > 0.0)
        .map(|i| cells.at(i))
        .filter(|p| p[1] > ground + 0.5 * tall);
    let (sum, n) = upper.fold(([0.0; 3], 0usize), |(s, n), p| (add(s, p), n + 1));
    let mid = scale(sum, 1.0 / n.max(1) as f64);
    let (across, deep) = ((0.5 * tall / step) as usize, (0.3 * tall / step) as i64);
    let mut arms = Vec::new();
    let mut long = Vec::new();
    for (leg, sign) in legs.into_iter().zip([1.0, -1.0]) {
        let out = scale(left, sign);
        // At each level: where the arm is, and half how wide.
        let mut found: Vec<Option<(V3, f64)>> = Vec::new();
        let levels = (0.25 * tall / step) as usize..(0.95 * tall / step) as usize;
        for j in levels {
            let y = ground + j as f64 * step;
            let at = |k: f64, f: f64| {
                let p = add(mid, add(scale(out, k * step), scale(front, f * step)));
                [p[0], y, p[2]]
            };
            let mut thick = vec![0.0f64; across];
            let mut forth = vec![0.0f64; across];
            for (k, (t, f)) in thick.iter_mut().zip(&mut forth).enumerate() {
                for d in -deep..=deep {
                    if full(at(k as f64, d as f64)) {
                        *t += 1.0;
                        *f += d as f64;
                    }
                }
            }
            found.push((|| {
                let last = thick.iter().rposition(|t| *t > 0.0)?;
                // In from the side it rises, then no more: that is across
                // the arm. Where it rises fast again, or there is nothing,
                // the arm ends. A body alone only ever rises more slowly.
                let v = |i: usize| thick[last - i];
                let flat = (2..=last).find(|&i| v(i) >= 3.0 && v(i) - v(i - 2) <= 2.0)?;
                let rise = (flat + 1..=last).find(|&i| v(i) - v(i - 2) >= 4.0 || v(i) == 0.0)?;
                let inner = if v(rise) == 0.0 { rise } else { rise - 2 };
                let most = (0..=inner).map(v).fold(0.0, f64::max);
                let k = last - inner;
                // An arm is thin, and what it is beside is not.
                let body = thick[..k].iter().any(|t| *t >= 1.15 * most + 1.0);
                if most * step > 0.09 * tall || !body {
                    return None;
                }
                // Not a leg: the way up one is not through it.
                let own = leg.iter().find(|p| (p[1] - y).abs() <= step);
                if own.is_some_and(|p| dot(sub(*p, mid), out) >= k as f64 * step) {
                    return None;
                }
                // It is round: its middle is half its thickness in.
                let along = (last as f64 + 0.5 - 0.5 * most).max(k as f64);
                let (mut all, mut forward) = (0.0, 0.0);
                for i in k..=last {
                    all += thick[i];
                    forward += forth[i];
                }
                Some((at(along, forward / all), 0.5 * most * step))
            })());
        }
        // The longest run of levels that follow one another.
        let mut best: Vec<(V3, f64)> = Vec::new();
        let mut run: Vec<(V3, f64)> = Vec::new();
        let mut missed = 0;
        for f in found.into_iter().chain([None, None, None]) {
            let near = |p: V3| run.last().is_none_or(|l| norm(sub(p, l.0)) < 4.0 * step);
            // What is much thicker than the arm was is not the arm.
            let f = f.filter(|f| run.last().is_none_or(|l| f.1 < 1.5 * l.1 || !near(f.0)));
            match f {
                Some((p, r)) if near(p) => {
                    run.push((p, r));
                    missed = 0;
                }
                Some(one) => {
                    if run.len() > best.len() {
                        best = std::mem::take(&mut run);
                    }
                    run = vec![one];
                    missed = 0;
                }
                None => {
                    missed += 1;
                    if missed > 2 {
                        if run.len() > best.len() {
                            best = std::mem::take(&mut run);
                        }
                        run.clear();
                    }
                }
            }
        }
        let n = best.len();
        if (n as f64) * step < 0.2 * tall {
            return fail(
                "an arm cannot be told from its body: its arms have to be apart from it, or down \
                 its sides and no more than a third in them",
            );
        }
        let way = |a: usize, b: usize| unit(sub(best[a].0, best[b].0));
        let round = |from: usize, to: usize| {
            let mut r: Vec<f64> = best[from..to].iter().map(|b| b.1).collect();
            r.sort_by(f64::total_cmp);
            r[r.len() / 2]
        };
        let top = best[n - 1].0;
        let shoulder = sub(top, scale(way(n - 1, n * 3 / 4), round(n * 3 / 4, n)));
        let tip = add(best[0].0, scale(way(0, n / 4), round(0, n / 4 + 1)));
        let mut limb = vec![shoulder];
        limb.extend(best.iter().rev().map(|b| b.0));
        limb.push(tip);
        let limb = smooth(&limb, 8);
        long.push(norm(sub(tip, shoulder)));
        arms.push(Arm {
            shoulder,
            elbow: hinge(&limb, 0.423),
            wrist: along(&limb, 0.754),
            tip,
        });
    }
    // Found by so little, they are only believed if they are alike.
    if (long[0] - long[1]).abs() > 0.15 * long[0].max(long[1]) {
        return fail(
            "its arms cannot be told from its body: one was found much shorter than the other",
        );
    }
    Ok(arms)
}

/// The way along a limb from its end, and where it leaves the limb for the
/// body: where it is across twice what it was until there.
fn limb(cells: &Cells, path: &[V3], tall: f64) -> (Vec<V3>, Vec<f64>, Option<usize>) {
    let path = smooth(path, 8);
    let n = path.len();
    let thick: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(4), (i + 4).min(n - 1));
            cells.slice(path[i], unit(sub(path[b], path[a]))).len() as f64
        })
        .collect();
    let first = ((0.2 * tall / cells.step) as usize).max(8);
    let leave = (first..n).find(|&i| {
        let mut some = thick[3..i].to_vec();
        some.sort_by(f64::total_cmp);
        thick[i] > 2.0 * some[some.len() / 2]
    });
    (path, thick, leave)
}

/// A skeleton for a figure that does not stand: which limbs are which is
/// told by where the ways along them meet, and its joints are where its
/// limbs bend.
fn posed(
    cells: &Cells,
    skin: &Skin,
    tips: [V3; 5],
    paths: &[Vec<V3>],
    options: &FitOptions,
) -> Result<Rig, RigError> {
    let tall = cells.n[1] as f64 * cells.step;
    // How much of their ways to the middle two limbs have in common.
    let shared = |a: usize, b: usize| {
        let both = paths[a].iter().rev().zip(paths[b].iter().rev());
        both.take_while(|(p, q)| p == q).count() as i64
    };
    // The legs meet each other, and the arms and the head each other, before
    // any of them meets one of the others.
    let mut best: Option<(i64, [usize; 2], [usize; 3])> = None;
    for a in 0..5 {
        for b in a + 1..5 {
            let rest: Vec<usize> = (0..5).filter(|&i| i != a && i != b).collect();
            let [c, d, e] = [rest[0], rest[1], rest[2]];
            let own = shared(c, d).min(shared(c, e)).min(shared(d, e));
            let cross = rest.iter().map(|&r| shared(a, r).max(shared(b, r))).max();
            let score = shared(a, b) + own - 2 * cross.unwrap_or(0);
            if best.is_none_or(|o| score > o.0) {
                best = Some((score, [a, b], [c, d, e]));
            }
        }
    }
    let Some((_, feet, upper)) = best.filter(|b| b.0 >= 3) else {
        return fail("its arms cannot be told from its legs");
    };
    // The head is the shortest of the three that meet at the chest.
    let own = |i: usize| {
        let most = upper.iter().filter(|&&o| o != i).map(|&o| shared(i, o));
        paths[i].len() as i64 - most.max().unwrap_or(0)
    };
    let head = upper
        .into_iter()
        .min_by_key(|&i| own(i))
        .unwrap_or(upper[0]);
    let hands: Vec<usize> = upper.into_iter().filter(|&i| i != head).collect();
    let meet = |a: usize, b: usize| {
        let n = paths[a].len() as i64 - shared(a, b);
        paths[a][n.max(0) as usize]
    };
    let (pelvis, chest) = (meet(feet[0], feet[1]), meet(hands[0], hands[1]));
    if norm(sub(chest, pelvis)) < 0.08 * tall {
        return fail("its chest is not away from its hips");
    }
    let spine = unit(sub(chest, pelvis));

    struct Bent {
        hip: V3,
        knee: V3,
        ankle: V3,
        tip: V3,
    }
    let mut legs = Vec::new();
    for (f, other) in [(feet[0], feet[1]), (feet[1], feet[0])] {
        // A leg ends where the ways along the two come together: the last
        // place that is further from the other than the leg is thick.
        let path = smooth(&paths[f], 8);
        let beside = smooth(&paths[other], 8);
        let joined = (paths[f].len() as i64 - shared(f, other)).max(1) as usize;
        let joined = joined.min(path.len() - 1);
        let apart = |p: V3| {
            beside
                .iter()
                .map(|q| norm(sub(*q, p)))
                .fold(f64::MAX, f64::min)
        };
        let end = (0..=joined)
            .rev()
            .find(|&i| apart(path[i]) >= 1.6 * cells.inside(path[i]));
        let end = end.unwrap_or(joined);
        if end < 8 {
            return fail("a leg is too short to be one");
        }
        let way: Vec<V3> = path[..=end].to_vec();
        let long: f64 = way.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
        // The hip is further in on the thigh's own line, as far as the
        // thigh is thick, or under where that line comes out at the back.
        let into = unit(sub(way[end], way[end * 7 / 10]));
        let wide = cells.inside(way[end]);
        let mut hip = add(way[end], scale(into, 1.4 * wide));
        for i in 1..=28 {
            let p = add(way[end], scale(into, 0.05 * f64::from(i) * wide));
            if cells.inside(p) == 0.0 {
                hip = sub(p, scale(into, 1.2 * wide - cells.off));
                break;
            }
        }
        // The foot turns off the shin at the ankle.
        let far = along(&way, 0.35);
        let chord = unit(sub(far, way[0]));
        let off = |p: V3| {
            let d = sub(p, way[0]);
            norm(sub(d, scale(chord, dot(d, chord))))
        };
        let turn = (1..=24)
            .map(|i| along(&way, 0.05 + 0.25 * f64::from(i) / 24.0))
            .max_by(|p, q| off(*p).total_cmp(&off(*q)));
        let ankle = match turn {
            Some(p) if off(p) > 0.04 * long => p,
            _ => along(&way, 0.12),
        };
        // More closely: where the foot's line meets the shin's.
        let low = (0..way.len())
            .find(|&i| norm(sub(way[i], way[0])) >= 0.45 * long)
            .unwrap_or(way.len() - 1);
        let ankle = corner(&way[..=low], ankle).unwrap_or(ankle);
        let start = way
            .iter()
            .position(|p| norm(sub(*p, way[0])) >= norm(sub(ankle, way[0])));
        let mut shin = vec![hip];
        shin.extend(way[start.unwrap_or(0)..].iter().rev());
        let tip = add(way[0], scale(unit(sub(way[0], ankle)), cells.off));
        let knee = hinge(&shin, 0.5);
        legs.push(Bent {
            hip,
            knee: corner(&shin, knee).unwrap_or(knee),
            ankle,
            tip,
        });
    }

    // How wide the body is under the arms, across the way the arms are apart.
    let sides = [hands[0], hands[1]].map(|h| limb(cells, &paths[h], tall));
    let reach = |s: &(Vec<V3>, Vec<f64>, Option<usize>)| s.0[s.2.unwrap_or(s.0.len() - 1)];
    let across = sub(reach(&sides[0]), reach(&sides[1]));
    let across = unit(sub(across, scale(spine, dot(across, spine))));
    let centre = lerp(pelvis, chest, 0.6);
    let out = |p: V3| dot(sub(p, centre), across).abs();
    let body = cells.slice(centre, spine);
    let wide = body.iter().map(|&i| out(cells.at(i))).fold(0.0, f64::max);
    let mut arms = Vec::new();
    for (path, thick, leave) in &sides {
        if let Some(arm) = hanging(cells, path, thick, tall, spine) {
            arms.push(arm);
            continue;
        }
        let Some(end) = *leave else {
            return fail("an arm does not end at a body");
        };
        // On the arm's own line, as far out as the body is wide.
        let (a, b) = (path[end / 2], path[end]);
        let t = (wide - out(a)) / (out(b) - out(a)).min(-1e-9);
        let off = sub(lerp(a, b, t), b);
        let most = 0.06 * tall;
        let shoulder = add(b, scale(off, (most / norm(off).max(1e-300)).min(1.0)));
        let mut whole = vec![shoulder];
        whole.extend(path[..end].iter().rev());
        let elbow = hinge(&whole, 0.423);
        arms.push(Arm {
            shoulder,
            elbow: corner(&whole, elbow).unwrap_or(elbow),
            wrist: along(&whole, 0.754),
            tip: add(path[0], scale(unit(sub(path[0], path[end / 4])), cells.off)),
        });
    }
    if arms
        .iter()
        .any(|a| norm(sub(a.tip, a.shoulder)) < 0.15 * tall)
    {
        return fail("an arm is too short to be one: its arms have to be apart from its body");
    }

    // Which way it looks: as told, as its feet point, or along +z.
    let across = sub(arms[0].shoulder, arms[1].shoulder);
    let across = sub(across, scale(spine, dot(across, spine)));
    let mut front = unit(cross(unit(across), spine));
    let given = (options.front)
        .map(|f| cells.axes.map(|a| dot(a, f)))
        .filter(|f| norm(*f) > 1e-9);
    let toes: f64 = legs.iter().map(|l| dot(sub(l.tip, l.ankle), front)).sum();
    let sign = match given {
        Some(g) => dot(front, g),
        None if toes.abs() > 0.02 * tall => toes,
        None => dot(front, cells.axes.map(|a| a[2])),
    };
    if sign < 0.0 {
        front = scale(front, -1.0);
    }
    let left = cross(spine, front);
    if dot(sub(arms[0].shoulder, arms[1].shoulder), left) < 0.0 {
        arms.swap(0, 1);
    }
    if dot(sub(legs[0].hip, legs[1].hip), left) < 0.0 {
        legs.swap(0, 1);
    }

    let long = norm(sub(legs[0].hip, legs[0].knee)) + norm(sub(legs[0].knee, legs[0].ankle));
    let hips = lerp(legs[0].hip, legs[1].hip, 0.5);
    let hips = add(hips, scale(spine, 0.06 * long));
    let between = lerp(arms[0].shoulder, arms[1].shoulder, 0.5);
    let top = add(tips[head], scale(spine, cells.off));
    let high = dot(sub(top, between), spine);
    if !(high > 0.0 && dot(sub(between, hips), spine) > 0.0) {
        return fail("its head is not past its shoulders, or those not past its hips");
    }
    // The neck is the narrowest slice past the shoulders.
    let mut narrow: Option<(usize, V3)> = None;
    for p in &paths[head] {
        let share = dot(sub(*p, between), spine) / high;
        if !(0.05..0.65).contains(&share) {
            continue;
        }
        let slice = cells.slice(*p, spine);
        if !slice.is_empty() && narrow.as_ref().is_none_or(|n| slice.len() < n.0) {
            narrow = Some((slice.len(), cells.mean(&slice)));
        }
    }
    let throat = narrow.map_or(lerp(between, top, 0.3), |n| n.1);
    let neck = lerp(between, throat, 0.5);
    let over = |p: V3| add(p, scale(spine, dot(sub(top, p), spine)));
    let skull = lerp(throat, over(throat), 0.12);
    let legs: Vec<Leg> = (legs.iter())
        .map(|l| Leg {
            hip: l.hip,
            knee: l.knee,
            ankle: l.ankle,
            ball: lerp(l.ankle, l.tip, 0.6),
            toe: l.tip,
        })
        .collect();
    let Ok(legs) = <[Leg; 2]>::try_from(legs) else {
        return fail("it has no two legs");
    };
    let parts = Parts {
        hips,
        neck,
        skull,
        crown: over(skull),
        arms,
        legs,
    };
    build(cells, skin, options, &parts)
}

fn build(cells: &Cells, skin: &Skin, options: &FitOptions, parts: &Parts) -> Result<Rig, RigError> {
    let Parts {
        hips,
        neck,
        skull,
        crown,
        arms,
        legs,
    } = parts;
    let (hips, neck, skull) = (*hips, *neck, *skull);
    let mut joints = Vec::new();
    let mut put = |name: &str, parent: Option<usize>, at: V3, end: Option<V3>| {
        let mut j = Joint::new(name, parent, cells.home(at));
        j.end = end.map(|e| cells.home(e));
        joints.push(j);
        joints.len() - 1
    };
    let root = put("Hips", None, hips, None);
    let mut last = root;
    for (name, t) in [("Spine", 0.18), ("Spine1", 0.42), ("Spine2", 0.68)] {
        last = put(name, Some(last), lerp(hips, neck, t), None);
    }
    let chest = last;
    let n = put("Neck", Some(chest), neck, None);
    put("Head", Some(n), skull, Some(*crown));
    let mut hands = Vec::new();
    for arm in arms {
        hands.push(match options.fingers {
            true => match fingers(skin, cells.axes, arm.wrist, arm.tip) {
                Ok(found) => found,
                Err(_) if options.fists => Vec::new(),
                Err(e) => return Err(e),
            },
            false => Vec::new(),
        });
    }
    for ((name, arm), fingers) in ["Left", "Right"].iter().zip(arms).zip(&hands) {
        let inner = [neck[0], arm.shoulder[1], neck[2]];
        let collar = lerp(inner, arm.shoulder, 0.3);
        let a = put(&format!("{name}Shoulder"), Some(chest), collar, None);
        let b = put(&format!("{name}Arm"), Some(a), arm.shoulder, None);
        let c = put(&format!("{name}ForeArm"), Some(b), arm.elbow, None);
        let end = fingers.is_empty().then_some(arm.tip);
        let hand = put(&format!("{name}Hand"), Some(c), arm.wrist, end);
        let names = ["Thumb", "Index", "Middle", "Ring", "Pinky"];
        for (finger, f) in names.iter().zip(fingers) {
            let mut last = hand;
            for (k, at) in f.joints.iter().enumerate() {
                let end = (k == 2).then_some(f.tip);
                last = put(
                    &format!("{name}Hand{finger}{}", k + 1),
                    Some(last),
                    *at,
                    end,
                );
            }
        }
    }
    for (name, leg) in ["Left", "Right"].iter().zip(legs) {
        let a = put(&format!("{name}UpLeg"), Some(root), leg.hip, None);
        let b = put(&format!("{name}Leg"), Some(a), leg.knee, None);
        let c = put(&format!("{name}Foot"), Some(b), leg.ankle, None);
        put(&format!("{name}ToeBase"), Some(c), leg.ball, Some(leg.toe));
    }
    Rig::new(joints)
}
