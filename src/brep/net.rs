//! A Delaunay triangulation in the plane that keeps given sides.

use crate::exact_csg::predicates::orient2d;
use std::collections::HashMap;

const NONE: usize = usize::MAX;

type Point = [f64; 2];

pub(crate) struct Net {
    at: Vec<Point>,
    /// Each triangle's corners, turning left.
    tris: Vec<[usize; 3]>,
    /// What is beyond the side from each corner to the next.
    beyond: Vec<[usize; 3]>,
    /// A triangle at each point.
    of: Vec<usize>,
    /// How often each side to keep was given.
    kept: HashMap<(usize, usize), usize>,
    last: usize,
}

fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Whether `d` is within the circle round a triangle, by more than rounding.
fn within(a: Point, b: Point, c: Point, d: Point) -> bool {
    let [a, b, c] = [a, b, c].map(|p| [p[0] - d[0], p[1] - d[1]]);
    let sq = |p: Point| p[0] * p[0] + p[1] * p[1];
    let parts = [
        (sq(a), b[0] * c[1], b[1] * c[0]),
        (sq(b), c[0] * a[1], c[1] * a[0]),
        (sq(c), a[0] * b[1], a[1] * b[0]),
    ];
    let value: f64 = parts.iter().map(|(s, x, y)| s * (x - y)).sum();
    let size: f64 = parts.iter().map(|(s, x, y)| s * (x.abs() + y.abs())).sum();
    value > 1e-12 * size
}

impl Net {
    /// The triangulation of `points`, no two in one place, with every one of
    /// `sides` in it: whole, or in parts where it runs through a point.
    /// The sides are between the `first` so many, and none of the rest is on
    /// one. `None` if two sides cross.
    pub(crate) fn new(points: &[Point], first: usize, sides: &[[usize; 2]]) -> Option<Net> {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in points {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let size = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        if !(size > 0.0 && size.is_finite()) {
            return None;
        }
        // One triangle round them all first.
        let mut at = vec![
            [lo[0] - 9.0 * size, lo[1] - 7.0 * size],
            [hi[0] + 9.0 * size, lo[1] - 7.3 * size],
            [lo[0] + 0.4 * size, hi[1] + 9.0 * size],
        ];
        at.extend(points);
        let mut net = Net {
            of: vec![0; at.len()],
            at,
            tris: vec![[0, 1, 2]],
            beyond: vec![[NONE; 3]],
            kept: HashMap::new(),
            last: 0,
        };
        for p in 3..first + 3 {
            net.insert(p)?;
        }
        for s in sides {
            net.keep(s[0] + 3, s[1] + 3)?;
        }
        let all = net.tris.iter();
        let all = all.flat_map(|t| (0..3).map(|k| (t[k], t[(k + 1) % 3])));
        let todo = all.filter(|(a, b)| a < b).collect();
        net.settle(todo);
        for p in first + 3..net.at.len() {
            net.insert(p)?;
        }
        Some(net)
    }

    /// The triangles inside: past an odd number of sides from outside.
    pub(crate) fn inside(&self) -> Option<Vec<[usize; 3]>> {
        let start = self.tris.iter().position(|t| t.iter().any(|&i| i < 3))?;
        let mut inside: Vec<Option<bool>> = vec![None; self.tris.len()];
        inside[start] = Some(false);
        let mut todo = vec![start];
        while let Some(i) = todo.pop() {
            let t = self.tris[i];
            for k in 0..3 {
                let j = self.beyond[i][k];
                if j == NONE {
                    continue;
                }
                let times = self.kept.get(&key(t[k], t[(k + 1) % 3]));
                let odd = times.is_some_and(|n| n % 2 == 1);
                let there = (inside[i] == Some(true)) != odd;
                match inside[j] {
                    None => {
                        inside[j] = Some(there);
                        todo.push(j);
                    }
                    Some(x) if x != there => return None,
                    _ => {}
                }
            }
        }
        let tris = self.tris.iter().zip(&inside);
        let tris = tris.filter(|(t, i)| **i == Some(true) && t.iter().all(|&v| v > 2));
        Some(tris.map(|(t, _)| t.map(|v| v - 3)).collect())
    }

    fn turn(&self, a: usize, b: usize, c: usize) -> f64 {
        orient2d(self.at[a], self.at[b], self.at[c])
    }

    /// The triangle a point is in or on the side of.
    fn find(&self, p: usize) -> Option<usize> {
        let out = |i: usize| {
            let t = self.tris[i];
            (0..3).find(|&k| self.turn(t[k], t[(k + 1) % 3], p) < 0.0)
        };
        let mut i = self.last;
        for _ in 0..self.tris.len() + 3 {
            match out(i) {
                None => return Some(i),
                Some(k) if self.beyond[i][k] == NONE => break,
                Some(k) => i = self.beyond[i][k],
            }
        }
        (0..self.tris.len()).find(|&i| out(i).is_none())
    }

    fn relink(&mut self, i: usize, from: usize, to: usize) {
        if i != NONE
            && let Some(b) = self.beyond[i].iter_mut().find(|b| **b == from)
        {
            *b = to;
        }
    }

    fn insert(&mut self, p: usize) -> Option<()> {
        let i = self.find(p)?;
        let [a, b, c] = self.tris[i];
        let [ab, bc, ca] = self.beyond[i];
        if [a, b, c].iter().any(|&q| self.at[q] == self.at[p]) {
            return None;
        }
        let (j, l) = (self.tris.len(), self.tris.len() + 1);
        self.tris[i] = [a, b, p];
        self.beyond[i] = [ab, j, l];
        self.tris.push([b, c, p]);
        self.beyond.push([bc, l, i]);
        self.tris.push([c, a, p]);
        self.beyond.push([ca, i, j]);
        self.relink(bc, i, j);
        self.relink(ca, i, l);
        self.of[a] = i;
        self.of[p] = i;
        self.of[b] = j;
        self.of[c] = l;
        self.last = i;
        // On a side, one of the three is flat: that side goes.
        let mut todo = vec![(a, b), (b, c), (c, a)];
        for (t, x, y) in [(i, a, b), (j, b, c), (l, c, a)] {
            if self.turn(x, y, p) == 0.0 {
                if self.kept.contains_key(&key(x, y)) {
                    return None;
                }
                let d = self.flip(t, 0)?;
                todo.extend([(x, d), (d, y)]);
            }
        }
        self.settle(todo);
        Some(())
    }

    /// Turns side `k` of a triangle and the one beyond it into the other
    /// way across the two. The far corner.
    fn flip(&mut self, t: usize, k: usize) -> Option<usize> {
        let u = self.beyond[t][k];
        if u == NONE {
            return None;
        }
        let (a, b, c) = (
            self.tris[t][k],
            self.tris[t][(k + 1) % 3],
            self.tris[t][(k + 2) % 3],
        );
        let j = self.tris[u].iter().position(|&x| x == b)?;
        let d = self.tris[u][(j + 2) % 3];
        let (bc, ca) = (self.beyond[t][(k + 1) % 3], self.beyond[t][(k + 2) % 3]);
        let (ad, db) = (self.beyond[u][(j + 1) % 3], self.beyond[u][(j + 2) % 3]);
        self.tris[t] = [c, a, d];
        self.beyond[t] = [ca, ad, u];
        self.tris[u] = [d, b, c];
        self.beyond[u] = [db, bc, t];
        self.relink(ad, u, t);
        self.relink(bc, t, u);
        self.of[a] = t;
        self.of[c] = t;
        self.of[d] = t;
        self.of[b] = u;
        Some(d)
    }

    /// The triangle with a side, and which of its sides that is. Looked for
    /// round both ends in step: one may have very many.
    fn side(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        let has = |i: usize| {
            let t = self.tris[i];
            let k = (0..3).find(|&k| key(t[k], t[(k + 1) % 3]) == key(a, b))?;
            Some((i, k))
        };
        let (mut x, mut y) = (self.round(a), self.round(b));
        loop {
            let (i, j) = (x.next(), y.next());
            if i.is_none() && j.is_none() {
                return None;
            }
            if let Some(found) = i.and_then(has).or_else(|| j.and_then(has)) {
                return Some(found);
            }
        }
    }

    /// The triangles round a point; round one of the first three, some.
    fn round(&self, p: usize) -> impl Iterator<Item = usize> + '_ {
        let start = self.of[p];
        let mut next = Some(start);
        std::iter::from_fn(move || {
            let i = next?;
            let k = self.tris[i].iter().position(|&x| x == p)?;
            let j = self.beyond[i][(k + 2) % 3];
            next = (j != start && j != NONE).then_some(j);
            Some(i)
        })
    }

    /// Whether two triangles make a shape their other diagonal is inside of,
    /// with the far corner.
    fn across(&self, i: usize, k: usize) -> Option<(usize, bool)> {
        let t = self.tris[i];
        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        let u = *self.tris.get(self.beyond[i][k])?;
        let d = *u.iter().find(|&&x| x != a && x != b)?;
        Some((d, self.turn(c, a, d) > 0.0 && self.turn(d, b, c) > 0.0))
    }

    /// Flips sides until no triangle's circle has another point in it.
    fn settle(&mut self, mut todo: Vec<(usize, usize)>) {
        let mut left = 64 * self.tris.len() + 1000;
        while let Some((a, b)) = todo.pop() {
            if self.kept.contains_key(&key(a, b)) || left == 0 {
                continue;
            }
            left -= 1;
            let Some((i, k)) = self.side(a, b) else {
                continue;
            };
            let Some((d, true)) = self.across(i, k) else {
                continue;
            };
            let t = self.tris[i];
            let c = t[(k + 2) % 3];
            if within(self.at[t[0]], self.at[t[1]], self.at[t[2]], self.at[d]) {
                self.flip(i, k);
                todo.extend([(a, c), (c, b), (b, d), (d, a)]);
            }
        }
    }

    /// Makes the way from one point to another run along sides.
    fn keep(&mut self, mut a: usize, b: usize) -> Option<()> {
        while a != b {
            // The side opposite `a` that the way goes out through, or the
            // next point if it is on the way.
            let mut to = None;
            let mut through = None;
            for i in self.round(a) {
                let t = self.tris[i];
                let k = t.iter().position(|&x| x == a)?;
                let (x, y) = (t[(k + 1) % 3], t[(k + 2) % 3]);
                let (sx, sy) = (self.turn(a, b, x), self.turn(a, b, y));
                if x == b || (sx == 0.0 && self.ahead(a, b, x)) {
                    to = Some(x);
                    break;
                }
                if y == b || (sy == 0.0 && self.ahead(a, b, y)) {
                    to = Some(y);
                    break;
                }
                if sx < 0.0 && sy > 0.0 {
                    through = Some((i, (k + 1) % 3));
                    break;
                }
            }
            let to = if let Some(to) = to {
                to
            } else {
                let mut crossed = Vec::new();
                let (mut i, mut k) = through?;
                let to = loop {
                    let t = self.tris[i];
                    let (x, y) = (t[k], t[(k + 1) % 3]);
                    if self.kept.contains_key(&key(x, y)) {
                        return None;
                    }
                    crossed.push((x, y));
                    let j = self.beyond[i][k];
                    let u = *self.tris.get(j)?;
                    let m = u.iter().position(|&c| c != x && c != y)?;
                    let s = self.turn(a, b, u[m]);
                    if u[m] == b || s == 0.0 {
                        break u[m];
                    }
                    // `y`, `x` and the corner turn left in the next one.
                    i = j;
                    k = if s > 0.0 { (m + 2) % 3 } else { m };
                };
                self.clear(a, to, crossed)?;
                to
            };
            *self.kept.entry(key(a, to)).or_insert(0) += 1;
            a = to;
        }
        Some(())
    }

    fn ahead(&self, a: usize, b: usize, c: usize) -> bool {
        let [a, b, c] = [a, b, c].map(|i| self.at[i]);
        (b[0] - a[0]) * (c[0] - a[0]) + (b[1] - a[1]) * (c[1] - a[1]) > 0.0
    }

    /// Flips the sides across a way until none is.
    fn clear(&mut self, a: usize, b: usize, crossed: Vec<(usize, usize)>) -> Option<()> {
        let mut left = 64 * crossed.len() * crossed.len() + 64;
        let mut todo = std::collections::VecDeque::from(crossed);
        while let Some((x, y)) = todo.pop_front() {
            left = left.checked_sub(1)?;
            let (i, k) = self.side(x, y)?;
            let (d, fits) = self.across(i, k)?;
            if !fits {
                todo.push_back((x, y));
                continue;
            }
            let c = self.tris[i][(k + 2) % 3];
            self.flip(i, k);
            let ends = |p: usize| p == a || p == b;
            if !ends(c) && !ends(d) && self.turn(a, b, c) * self.turn(a, b, d) < 0.0 {
                todo.push_back((c, d));
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_net_keeps_its_sides() {
        // A square with a square hole, a point on a side, and points inside.
        let mut p = vec![[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 9.0]];
        p.extend([[3.0, 3.0], [6.0, 3.0], [6.0, 6.0], [3.0, 6.0], [4.0, 0.0]]);
        let square = |k: usize| (0..4).map(move |i| [k + i, k + (i + 1) % 4]);
        let sides: Vec<[usize; 2]> = square(0).chain(square(4)).collect();
        let first = p.len();
        p.extend((1..9).flat_map(|i| [[i as f64, 1.5], [i as f64, 7.5]]));
        let tris = Net::new(&p, first, &sides).unwrap().inside().unwrap();
        let area = |t: &[usize; 3]| {
            let [a, b, c] = t.map(|i| p[i]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0
        };
        assert!(tris.iter().all(|t| area(t) > 0.0));
        assert!((tris.iter().map(area).sum::<f64>() - 72.0).abs() < 1e-9);
        // A side twice is none; two that cross cannot be.
        let twice: Vec<_> = square(0).chain([[0, 2], [2, 0]]).collect();
        let tris = Net::new(&p[..4], 4, &twice).unwrap().inside().unwrap();
        assert_eq!(tris.len(), 2);
        let across: Vec<_> = square(0).chain([[0, 2], [1, 3]]).collect();
        assert!(Net::new(&p[..4], 4, &across).is_none());
        // Many on one circle come to an end.
        let round: Vec<_> = (0..400)
            .map(|i| (std::f64::consts::TAU * i as f64 / 400.0).sin_cos())
            .map(|(s, c)| [c, s])
            .collect();
        let sides: Vec<_> = (0..400).map(|i| [i, (i + 1) % 400]).collect();
        let tris = Net::new(&round, 400, &sides).unwrap().inside().unwrap();
        assert_eq!(tris.len(), 398);
    }
}
