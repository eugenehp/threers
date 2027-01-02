//! Pictures bent out of shape: by pins stuck in them, as a puppet, or by a grid
//! of curves.
//!
//! [`Puppet`] covers what is not transparent in a picture with triangles and
//! moves them with its pins as stiffly as they can be: an arm bends at the
//! elbow and keeps its width. [`MeshWarp`] bends the whole picture by the
//! points and tangents of a grid. Both give a [`Warped`], to draw as an image
//! or to put in a scene as geometry.
//!
//! Places are in pixels, from the top left corner.
//!
//! ```
//! use threers::warp::{Pin, Puppet};
//!
//! // A white bar on nothing, held at one end and lifted at the other.
//! let (w, h) = (120, 80);
//! let mut image = vec![0u8; w * h * 4];
//! for (i, p) in image.chunks_exact_mut(4).enumerate() {
//!     let (x, y) = (i % w, i / w);
//!     if (10..110).contains(&x) && (35..45).contains(&y) {
//!         p.fill(255);
//!     }
//! }
//! let mut puppet = Puppet::new(w as u32, h as u32, &image, 6.0)?;
//! puppet.pins = vec![Pin::new([15.0, 40.0]), Pin::new([105.0, 40.0]).to([95.0, 20.0])];
//! let out = puppet.pose().draw(w as u32, h as u32, &image);
//! let alpha = |x: usize, y: usize| out[(y * w + x) * 4 + 3];
//! assert_eq!(alpha(95, 20), 255);
//! assert_eq!(alpha(105, 40), 0);
//! # Ok::<(), threers::warp::WarpError>(())
//! ```

use crate::core::{BufferAttribute, BufferGeometry};
use crate::utils::sparse::Symmetric;
use std::collections::HashMap;

type P2 = [f64; 2];

/// Why a picture cannot be bent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarpError(pub String);

impl std::fmt::Display for WarpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WarpError {}

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}

fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// Turned by the unit complex number `r`.
fn turn(r: P2, v: P2) -> P2 {
    [r[0] * v[0] - r[1] * v[1], r[1] * v[0] + r[0] * v[1]]
}

/// A picture cut in triangles that have moved.
#[derive(Debug, Clone, Default)]
pub struct Warped {
    /// Where each point is in the picture.
    pub from: Vec<P2>,
    /// Where it has gone.
    pub to: Vec<P2>,
    /// In the order they are drawn: later ones cover earlier ones.
    pub triangles: Vec<[u32; 3]>,
}

impl Warped {
    /// Draws an RGBA picture of `width` by `height` bent this way, in one of
    /// the same size.
    pub fn draw(&self, width: u32, height: u32, image: &[u8]) -> Vec<u8> {
        self.draw_in(width, height, image, [width, height], [0.0; 2])
    }

    /// The same in a picture of another `size`, whose top left corner is at
    /// `origin`: for what has moved out of the first.
    ///
    /// # Panics
    /// If `image` is not four bytes for each pixel.
    pub fn draw_in(
        &self,
        width: u32,
        height: u32,
        image: &[u8],
        size: [u32; 2],
        origin: P2,
    ) -> Vec<u8> {
        /// Places looked at in each pixel, across and down.
        const FINE: usize = 3;
        let (w, h) = (width as usize, height as usize);
        assert_eq!(image.len(), w * h * 4, "not an RGBA picture of that size");
        // Colours times their opacity: nothing bleeds in from clear pixels.
        let at = |x: i64, y: i64| -> [f32; 4] {
            if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                return [0.0; 4];
            }
            let p = &image[(y as usize * w + x as usize) * 4..][..4];
            let a = f32::from(p[3]) / 255.0;
            [0, 1, 2, 3].map(|k| {
                if k == 3 {
                    a
                } else {
                    f32::from(p[k]) / 255.0 * a
                }
            })
        };
        let look = |p: P2| -> [f32; 4] {
            // The edge of a picture is an edge, not a fade.
            if p[0] < 0.0 || p[1] < 0.0 || p[0] > w as f64 || p[1] > h as f64 {
                return [0.0; 4];
            }
            let x = (p[0] - 0.5).clamp(0.0, (w - 1) as f64);
            let y = (p[1] - 0.5).clamp(0.0, (h - 1) as f64);
            let (i, j) = (x.floor(), y.floor());
            let (s, t) = ((x - i) as f32, (y - j) as f32);
            let (i, j) = (i as i64, j as i64);
            let (i1, j1) = ((i + 1).min(w as i64 - 1), (j + 1).min(h as i64 - 1));
            let (a, b, c, d) = (at(i, j), at(i1, j), at(i, j1), at(i1, j1));
            [0, 1, 2, 3].map(|k| {
                let top = a[k] + (b[k] - a[k]) * s;
                let low = c[k] + (d[k] - c[k]) * s;
                top + (low - top) * t
            })
        };
        let (wide, high) = (size[0] as usize * FINE, size[1] as usize * FINE);
        let mut out = vec![0u8; size[0] as usize * size[1] as usize * 4];
        // A row of pixels at a time, with the triangles that reach it.
        let fine = FINE as f64;
        let place = |p: P2| [(p[0] - origin[0]) * fine, (p[1] - origin[1]) * fine];
        let mut rows: Vec<Vec<u32>> = vec![Vec::new(); size[1] as usize];
        for (n, t) in self.triangles.iter().enumerate() {
            let y = t.map(|i| place(self.to[i as usize])[1]);
            let lo = y[0].min(y[1]).min(y[2]) / fine;
            let hi = y[0].max(y[1]).max(y[2]) / fine;
            if !(hi >= 0.0 && lo <= f64::from(size[1])) {
                continue;
            }
            let last = (hi.floor() as usize).min(rows.len() - 1);
            for row in &mut rows[lo.floor().max(0.0) as usize..=last] {
                row.push(n as u32);
            }
        }
        let mut line = vec![[0.0f32; 4]; wide * FINE];
        for (row, over) in rows.iter().enumerate() {
            if over.is_empty() {
                continue;
            }
            line.fill([0.0; 4]);
            for &n in over {
                let t = self.triangles[n as usize];
                let [a, b, c] = t.map(|i| place(self.to[i as usize]));
                let [u, v, r] = t.map(|i| self.from[i as usize]);
                let area = cross(sub(b, a), sub(c, a));
                if area.abs() < 1e-12 {
                    continue;
                }
                let turned = area.signum();
                // What lies on an edge belongs to one of its two sides.
                let owns = |p: P2, q: P2| {
                    let d = [(q[0] - p[0]) * turned, (q[1] - p[1]) * turned];
                    d[1] < 0.0 || d[1] == 0.0 && d[0] > 0.0
                };
                let own = [owns(b, c), owns(c, a), owns(a, b)];
                let lo = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
                let hi = (a[0].max(b[0]).max(c[0]).ceil().max(0.0) as usize).min(wide);
                for j in 0..FINE {
                    let y = (row * FINE + j) as f64 + 0.5;
                    if y > high as f64 {
                        break;
                    }
                    for i in lo..hi {
                        let p = [i as f64 + 0.5, y];
                        let e = [
                            cross(sub(c, b), sub(p, b)),
                            cross(sub(a, c), sub(p, c)),
                            cross(sub(b, a), sub(p, a)),
                        ]
                        .map(|e| e * turned);
                        if (0..3).any(|k| e[k] < 0.0 || e[k] == 0.0 && !own[k]) {
                            continue;
                        }
                        let s = e.map(|e| e / area.abs());
                        let from = [0, 1].map(|k| s[0] * u[k] + s[1] * v[k] + s[2] * r[k]);
                        let new = look(from);
                        let under = &mut line[j * wide + i];
                        for k in 0..4 {
                            under[k] = new[k] + under[k] * (1.0 - new[3]);
                        }
                    }
                }
            }
            for x in 0..size[0] as usize {
                let mut sum = [0.0f32; 4];
                for j in 0..FINE {
                    for i in 0..FINE {
                        let p = line[j * wide + x * FINE + i];
                        (0..4).for_each(|k| sum[k] += p[k]);
                    }
                }
                if sum[3] <= 0.0 {
                    continue;
                }
                let to = &mut out[(row * size[0] as usize + x) * 4..][..4];
                for k in 0..3 {
                    to[k] = (sum[k] / sum[3] * 255.0 + 0.5) as u8;
                }
                to[3] = (sum[3] / (FINE * FINE) as f32 * 255.0 + 0.5) as u8;
            }
        }
        out
    }

    /// The triangles in a scene, one unit a pixel, the picture's middle at
    /// the origin and y up, to wear the picture as a texture. Those drawn
    /// later are a little nearer.
    pub fn geometry(&self, width: u32, height: u32) -> BufferGeometry {
        let (w, h) = (f64::from(width), f64::from(height));
        let mut position = Vec::with_capacity(self.to.len() * 3);
        let mut uv = Vec::with_capacity(self.to.len() * 2);
        let mut level = vec![0.0f32; self.to.len()];
        let step = 0.5 / self.triangles.len().max(1) as f32;
        for (n, t) in self.triangles.iter().enumerate() {
            for &i in t {
                level[i as usize] = level[i as usize].max(n as f32 * step);
            }
        }
        for (i, p) in self.to.iter().enumerate() {
            position.extend([(p[0] - w / 2.0) as f32, (h / 2.0 - p[1]) as f32, level[i]]);
            let f = self.from[i];
            uv.extend([(f[0] / w) as f32, (1.0 - f[1] / h) as f32]);
        }
        let normal = [0.0f32, 0.0, 1.0].repeat(self.to.len());
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(position, 3));
        g.set_attribute("normal", BufferAttribute::new(normal, 3));
        g.set_attribute("uv", BufferAttribute::new(uv, 2));
        // Down in a picture is up here: the other way round.
        let flip = |t: &[u32; 3]| [t[0], t[2], t[1]];
        g.set_index(self.triangles.iter().flat_map(flip).collect());
        g
    }
}

/// A pin in a [`Puppet`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pin {
    /// Where it is stuck in the picture as it was.
    pub at: P2,
    /// Where it is now.
    pub to: P2,
    /// How far what is round it is turned, in radians, clockwise as seen.
    /// `None` leaves that to the other pins.
    pub angle: Option<f64>,
    /// How much larger what is round it is, with [`angle`](Self::angle).
    pub scale: f64,
    /// How far in front what is round it passes: above 0 over the rest, below
    /// 0 behind it.
    pub front: f64,
    /// How many times as stiff as the rest what is round it is.
    pub stiff: f64,
    /// As far as `front` and `stiff` reach, in pixels.
    pub reach: f64,
}

impl Pin {
    /// One that holds its place.
    pub fn new(at: P2) -> Pin {
        Pin {
            at,
            to: at,
            angle: None,
            scale: 1.0,
            front: 0.0,
            stiff: 1.0,
            reach: 30.0,
        }
    }

    pub fn to(mut self, to: P2) -> Pin {
        self.to = to;
        self
    }

    pub fn angle(mut self, angle: f64) -> Pin {
        self.angle = Some(angle);
        self
    }

    pub fn scale(mut self, scale: f64) -> Pin {
        self.scale = scale;
        self.angle.get_or_insert(0.0);
        self
    }

    /// Passes `front` in front of the rest as far as `reach` pixels round.
    pub fn front(mut self, front: f64, reach: f64) -> Pin {
        (self.front, self.reach) = (front, reach);
        self
    }

    /// Keeps its shape `times` as much as the rest as far as `reach` round.
    pub fn stiff(mut self, times: f64, reach: f64) -> Pin {
        (self.stiff, self.reach) = (times, reach);
        self
    }
}

/// A picture with pins in it, moved as a sheet of rubber that hardly
/// stretches.
///
/// Move the pins and ask for a [`pose`](Self::pose), once a frame: it goes on
/// from the one before.
#[derive(Debug, Clone)]
pub struct Puppet {
    pub pins: Vec<Pin>,
    points: Vec<P2>,
    triangles: Vec<[u32; 3]>,
    spacing: f64,
    /// The pins' places and where all points were, for the next pose.
    last: Option<(Vec<P2>, Vec<P2>)>,
}

impl Puppet {
    /// Covers what is not clear in an RGBA picture with triangles about
    /// `spacing` pixels wide. Smaller ones bend more finely and take longer.
    pub fn new(width: u32, height: u32, image: &[u8], spacing: f64) -> Result<Puppet, WarpError> {
        let (w, h) = (width as usize, height as usize);
        if image.len() != w * h * 4 || image.is_empty() {
            return Err(WarpError("not an RGBA picture of that size".into()));
        }
        if !(spacing >= 2.0 && spacing.is_finite()) {
            return Err(WarpError("the triangles are less than 2 pixels".into()));
        }
        // How many pixels are seen up to each: any in a box in four looks.
        let mut sums = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += u32::from(image[(y * w + x) * 4 + 3] > 0);
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
            }
        }
        let seen = |lo: P2, hi: P2| {
            let x = [lo[0].floor(), hi[0].ceil()].map(|x| x.clamp(0.0, w as f64) as usize);
            let y = [lo[1].floor(), hi[1].ceil()].map(|y| y.clamp(0.0, h as f64) as usize);
            let s = |x: usize, y: usize| sums[y * (w + 1) + x];
            s(x[1], y[1]) + s(x[0], y[0]) > s(x[0], y[1]) + s(x[1], y[0])
        };
        let up = spacing * 0.75f64.sqrt();
        let place = |i: i64, j: i64| {
            let shift = if j.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
            [(i as f64 + shift) * spacing, j as f64 * up]
        };
        let mut names: HashMap<(i64, i64), u32> = HashMap::new();
        let mut points: Vec<P2> = Vec::new();
        let mut triangles = Vec::new();
        let (cols, rows) = ((w as f64 / spacing) as i64, (h as f64 / up) as i64);
        for j in -1..=rows {
            for i in -1..=cols {
                let odd = j.rem_euclid(2);
                let (a, b) = ((i, j), (i + 1, j));
                let (c, d) = ((i + odd, j + 1), (i + 1 + odd, j + 1));
                for t in [[a, b, c], [b, d, c]] {
                    let p = t.map(|(i, j)| place(i, j));
                    let of = |k: usize, f: fn(f64, f64) -> f64| f(f(p[0][k], p[1][k]), p[2][k]);
                    // A pixel more: its edge fades out within.
                    let lo = [0, 1].map(|k| of(k, f64::min) - 1.0);
                    let hi = [0, 1].map(|k| of(k, f64::max) + 1.0);
                    if seen(lo, hi) {
                        triangles.push(t.map(|n| {
                            *names.entry(n).or_insert_with(|| {
                                points.push(place(n.0, n.1));
                                points.len() as u32 - 1
                            })
                        }));
                    }
                }
            }
        }
        if triangles.is_empty() {
            return Err(WarpError("all of the picture is clear".into()));
        }
        Ok(Puppet {
            pins: Vec::new(),
            points,
            triangles,
            spacing,
            last: None,
        })
    }

    /// The picture with its pins where they are now. Without pins it stays as
    /// it is; a part without one, apart from the rest, stays where it is.
    pub fn pose(&mut self) -> Warped {
        let places: Vec<P2> = self.pins.iter().map(|p| p.at).collect();
        // The nearest point goes to each pin, so that one sits right on it.
        let mut rest = self.points.clone();
        let mut held: HashMap<usize, usize> = HashMap::new();
        for (n, pin) in self.pins.iter().enumerate() {
            let near = (0..rest.len())
                .filter(|i| !held.contains_key(i))
                .map(|i| (dot(sub(rest[i], pin.at), sub(rest[i], pin.at)), i))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, i)) = near {
                rest[i] = pin.at;
                held.insert(i, n);
            }
        }
        let mut fixed: Vec<Option<P2>> = vec![None; rest.len()];
        for (&i, &n) in &held {
            let pin = &self.pins[n];
            fixed[i] = Some(pin.to);
            let Some(angle) = pin.angle else { continue };
            let r = [angle.cos() * pin.scale, angle.sin() * pin.scale];
            for t in self.triangles.iter().filter(|t| t.contains(&(i as u32))) {
                for j in t.map(|j| j as usize) {
                    if !held.contains_key(&j) {
                        fixed[j] = Some(add(pin.to, turn(r, sub(rest[j], pin.at))));
                    }
                }
            }
        }
        // A part with no pin in it stays.
        let mut part: Vec<usize> = (0..rest.len()).collect();
        fn root(part: &mut [usize], mut i: usize) -> usize {
            while part[i] != i {
                part[i] = part[part[i]];
                i = part[i];
            }
            i
        }
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| root(&mut part, i as usize));
            part[b] = a;
            let c = root(&mut part, c);
            let a = root(&mut part, a);
            part[c] = a;
        }
        let roots: Vec<usize> = (0..rest.len()).map(|i| root(&mut part, i)).collect();
        let mut pinned = vec![false; rest.len()];
        for (i, f) in fixed.iter().enumerate() {
            pinned[roots[i]] |= f.is_some();
        }
        for i in 0..rest.len() {
            if !pinned[roots[i]] {
                fixed[i] = Some(rest[i]);
            }
        }

        let felt = |p: P2, of: fn(&Pin) -> f64| -> f64 {
            self.pins
                .iter()
                .map(|pin| {
                    let d = sub(p, pin.at);
                    let near = 1.0 - dot(d, d) / (pin.reach * pin.reach).max(1e-9);
                    of(pin) * near.max(0.0).powi(2)
                })
                .sum()
        };
        let middle = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| rest[i as usize]);
            [0, 1].map(|k| (a[k] + b[k] + c[k]) / 3.0)
        };
        let stiff: Vec<f64> = (self.triangles.iter())
            .map(|t| (1.0 + felt(middle(t), |p| p.stiff - 1.0)).max(1e-3))
            .collect();

        let same = |l: &&(Vec<P2>, Vec<P2>)| l.0 == places && l.1.len() == rest.len();
        let mut to = match self.last.as_ref().filter(same) {
            Some((_, last)) => last.clone(),
            None => rest.iter().map(|&p| self.led(p)).collect(),
        };
        rigid(
            &rest,
            &self.triangles,
            &stiff,
            &fixed,
            &mut to,
            self.spacing,
        );
        self.last = Some((places, to.clone()));

        let mut order: Vec<(f64, [u32; 3])> = (self.triangles.iter())
            .map(|t| (felt(middle(t), |p| p.front), *t))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        Warped {
            from: rest,
            to,
            triangles: order.into_iter().map(|t| t.1).collect(),
        }
    }

    /// Where the pins lead a place, the nearer ones more: a start that is not
    /// folded, to improve from.
    fn led(&self, p: P2) -> P2 {
        let w: Vec<f64> = (self.pins.iter())
            .map(|q| 1.0 / (dot(sub(q.at, p), sub(q.at, p)) + 1e-6))
            .collect();
        let sum: f64 = w.iter().sum();
        if !(sum > 0.0) {
            return p;
        }
        let mean = |of: fn(&Pin) -> P2| {
            let parts = self.pins.iter().zip(&w);
            let s = parts.fold([0.0; 2], |s, (q, w)| add(s, of(q).map(|c| c * w)));
            s.map(|c| c / sum)
        };
        let (from, to) = (mean(|q| q.at), mean(|q| q.to));
        let mut r = [0.0; 2];
        for (q, w) in self.pins.iter().zip(&w) {
            let (a, b) = (sub(q.at, from), sub(q.to, to));
            r = add(r, [dot(a, b) * w, cross(a, b) * w]);
            if let Some(angle) = q.angle {
                let w = w * self.spacing * self.spacing;
                r = add(r, [angle.cos() * w, angle.sin() * w]);
            }
        }
        let l = dot(r, r).sqrt();
        let r = if l > 1e-12 {
            r.map(|c| c / l)
        } else {
            [1.0, 0.0]
        };
        add(to, turn(r, sub(p, from)))
    }
}

/// Moves the points that are not fixed so that each triangle is turned and
/// moved but hardly changed: turns found for given places, and places for
/// given turns, by turns.
fn rigid(
    rest: &[P2],
    triangles: &[[u32; 3]],
    stiff: &[f64],
    fixed: &[Option<P2>],
    to: &mut [P2],
    size: f64,
) {
    for (t, f) in to.iter_mut().zip(fixed) {
        *t = f.unwrap_or(*t);
    }
    let mut free = vec![u32::MAX; rest.len()];
    let mut loose = Vec::new();
    for i in 0..rest.len() {
        if fixed[i].is_none() {
            free[i] = loose.len() as u32;
            loose.push(i);
        }
    }
    if loose.is_empty() {
        return;
    }
    // Each side weighs as the angle across from it says.
    let weights: Vec<[f64; 3]> = triangles
        .iter()
        .zip(stiff)
        .map(|(t, stiff)| {
            let p = t.map(|i| rest[i as usize]);
            [0, 1, 2].map(|k| {
                let (a, b) = (sub(p[(k + 1) % 3], p[k]), sub(p[(k + 2) % 3], p[k]));
                let cot = dot(a, b) / cross(a, b).abs().max(1e-9);
                stiff * (0.5 * cot).max(1e-3)
            })
        })
        .collect();
    let mut diagonal = vec![0.0; loose.len()];
    let mut entries = Vec::new();
    for (t, w) in triangles.iter().zip(&weights) {
        for k in 0..3 {
            let (i, j) = (t[(k + 1) % 3] as usize, t[(k + 2) % 3] as usize);
            for i in [i, j] {
                if free[i] != u32::MAX {
                    diagonal[free[i] as usize] += w[k];
                }
            }
            if free[i] != u32::MAX && free[j] != u32::MAX {
                entries.push((free[i], free[j], -w[k]));
            }
        }
    }
    let matrix = Symmetric::new(diagonal, &entries);
    let mut b = [vec![0.0; loose.len()], vec![0.0; loose.len()]];
    let mut x = [0, 1].map(|k| loose.iter().map(|&i| to[i][k]).collect::<Vec<f64>>());
    for _ in 0..200 {
        b.iter_mut().for_each(|b| b.fill(0.0));
        for (t, w) in triangles.iter().zip(&weights) {
            let mut r = [0.0; 2];
            for k in 0..3 {
                let (i, j) = (t[(k + 1) % 3] as usize, t[(k + 2) % 3] as usize);
                let (e, g) = (sub(rest[i], rest[j]), sub(to[i], to[j]));
                r = add(r, [dot(e, g) * w[k], cross(e, g) * w[k]]);
            }
            let l = dot(r, r).sqrt();
            let r = if l > 1e-12 {
                r.map(|c| c / l)
            } else {
                [1.0, 0.0]
            };
            for k in 0..3 {
                let (i, j) = (t[(k + 1) % 3] as usize, t[(k + 2) % 3] as usize);
                let e = turn(r, sub(rest[i], rest[j]));
                for (i, j, way) in [(i, j, 1.0), (j, i, -1.0)] {
                    if free[i] == u32::MAX {
                        continue;
                    }
                    for c in 0..2 {
                        let held = fixed[j].map_or(0.0, |p| p[c]);
                        b[c][free[i] as usize] += w[k] * (way * e[c] + held);
                    }
                }
            }
        }
        let mut moved = 0.0f64;
        for c in 0..2 {
            matrix.solve(&b[c], &mut x[c], 1e-7, 500);
            for (n, &i) in loose.iter().enumerate() {
                moved = moved.max((x[c][n] - to[i][c]).abs());
                to[i][c] = x[c][n];
            }
        }
        if moved < 1e-4 * size {
            break;
        }
    }
}

/// A point of a [`MeshWarp`]'s grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knot {
    pub at: P2,
    /// The handle to the right; the one to the left is its opposite, and both
    /// are a third of the way to the next point to start with.
    pub along: P2,
    /// The handle down.
    pub down: P2,
}

/// A picture on a grid of curves, bent by moving the grid's points and their
/// handles.
///
/// ```
/// use threers::warp::MeshWarp;
///
/// let mut warp = MeshWarp::new(100, 50, 2, 1)?;
/// assert_eq!(warp.place([0.25, 0.5]), [25.0, 25.0]);
/// // The middle of the upper edge, pulled up.
/// warp.knot_mut(1, 0).at[1] -= 20.0;
/// assert_eq!(warp.place([0.5, 0.0]), [50.0, -20.0]);
/// assert_eq!(warp.place([0.0, 0.0]), [0.0, 0.0]);
/// # Ok::<(), threers::warp::WarpError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct MeshWarp {
    size: P2,
    cols: usize,
    rows: usize,
    knots: Vec<Knot>,
}

impl MeshWarp {
    /// A grid of `cols` by `rows` cells over a picture, which bends nothing
    /// yet.
    pub fn new(width: u32, height: u32, cols: usize, rows: usize) -> Result<MeshWarp, WarpError> {
        if cols == 0 || rows == 0 || width == 0 || height == 0 {
            return Err(WarpError("a grid needs cells and a picture".into()));
        }
        let size = [f64::from(width), f64::from(height)];
        let cell = [size[0] / cols as f64, size[1] / rows as f64];
        let mut knots = Vec::new();
        for j in 0..=rows {
            for i in 0..=cols {
                knots.push(Knot {
                    at: [i as f64 * cell[0], j as f64 * cell[1]],
                    along: [cell[0] / 3.0, 0.0],
                    down: [0.0, cell[1] / 3.0],
                });
            }
        }
        Ok(MeshWarp {
            size,
            cols,
            rows,
            knots,
        })
    }

    /// The point `col` from the left and `row` from the top, from 0.
    ///
    /// # Panics
    /// If there is none.
    pub fn knot(&self, col: usize, row: usize) -> &Knot {
        assert!(col <= self.cols && row <= self.rows, "no such point");
        &self.knots[row * (self.cols + 1) + col]
    }

    /// The same, to move.
    ///
    /// # Panics
    /// If there is none.
    pub fn knot_mut(&mut self, col: usize, row: usize) -> &mut Knot {
        assert!(col <= self.cols && row <= self.rows, "no such point");
        &mut self.knots[row * (self.cols + 1) + col]
    }

    /// Sets each handle from the points on both sides, for a grid whose points
    /// have moved.
    pub fn smooth(&mut self) {
        let at: Vec<P2> = self.knots.iter().map(|k| k.at).collect();
        let (cols, rows) = (self.cols, self.rows);
        let n = |i: usize, j: usize| j * (cols + 1) + i;
        let third = |a: usize, b: usize, over: f64| sub(at[b], at[a]).map(|d| d / (3.0 * over));
        for j in 0..=rows {
            for i in 0..=cols {
                let (a, b) = (i.saturating_sub(1), (i + 1).min(cols));
                let along = third(n(a, j), n(b, j), (b - a) as f64);
                let (a, b) = (j.saturating_sub(1), (j + 1).min(rows));
                let down = third(n(i, a), n(i, b), (b - a) as f64);
                let k = &mut self.knots[n(i, j)];
                (k.along, k.down) = (along, down);
            }
        }
    }

    /// Where a place goes, given as shares of the picture's width and height.
    pub fn place(&self, uv: P2) -> P2 {
        let cell = |t: f64, n: usize| {
            let x = t * n as f64;
            let i = (x.floor().max(0.0) as usize).min(n - 1);
            (i, x - i as f64)
        };
        let ((i, s), (j, t)) = (cell(uv[0], self.cols), cell(uv[1], self.rows));
        // A point and its slope at 0, the same at 1, as shares of each.
        let share = |t: f64| {
            let (t2, t3) = (t * t, t * t * t);
            [
                2.0 * t3 - 3.0 * t2 + 1.0,
                3.0 * (t3 - 2.0 * t2 + t),
                3.0 * t2 - 2.0 * t3,
                3.0 * (t3 - t2),
            ]
        };
        let (s, t) = (share(s), share(t));
        let mut p = [0.0; 2];
        for (row, t) in [(j, [t[0], t[1]]), (j + 1, [t[2], t[3]])] {
            for (col, s) in [(i, [s[0], s[1]]), (i + 1, [s[2], s[3]])] {
                let k = self.knot(col, row);
                for c in 0..2 {
                    p[c] +=
                        k.at[c] * s[0] * t[0] + k.along[c] * s[1] * t[0] + k.down[c] * s[0] * t[1];
                }
            }
        }
        p
    }

    /// The picture bent, each cell cut in `fine` by `fine`.
    pub fn pose(&self, fine: usize) -> Warped {
        let fine = fine.max(1);
        let (w, h) = (self.cols * fine, self.rows * fine);
        let mut out = Warped::default();
        for j in 0..=h {
            for i in 0..=w {
                let uv = [i as f64 / w as f64, j as f64 / h as f64];
                out.from.push([uv[0] * self.size[0], uv[1] * self.size[1]]);
                out.to.push(self.place(uv));
            }
        }
        for j in 0..h {
            for i in 0..w {
                let a = (j * (w + 1) + i) as u32;
                let c = a + w as u32 + 1;
                out.triangles.extend([[a, a + 1, c + 1], [a, c + 1, c]]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(w: usize, h: usize, x: [usize; 2], y: [usize; 2]) -> Vec<u8> {
        let mut image = vec![0u8; w * h * 4];
        for (i, p) in image.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if (x[0]..x[1]).contains(&(i % w)) && (y[0]..y[1]).contains(&(i / w)) {
                *p = [200, (i % w) as u8, (i / w) as u8, 255];
            }
        }
        image
    }

    fn opaque(image: &[u8]) -> f64 {
        let p = image.as_chunks::<4>().0.iter();
        p.map(|p| f64::from(p[3]) / 255.0).sum()
    }

    #[test]
    fn a_picture_left_alone_is_the_same() {
        let image = bar(60, 40, [5, 50], [8, 30]);
        let out = MeshWarp::new(60, 40, 3, 2).unwrap().pose(4);
        let out = out.draw(60, 40, &image);
        let mut puppet = Puppet::new(60, 40, &image, 7.0).unwrap();
        puppet.pins = vec![Pin::new([20.0, 20.0])];
        let posed = puppet.pose().draw(60, 40, &image);
        for (i, p) in image.iter().enumerate() {
            // At an edge nine looks in a pixel see half a pixel further.
            let (x, y) = (i / 4 % 60, i / 240);
            let edge = [4, 5, 49, 50].contains(&x) || [7, 8, 29, 30].contains(&y);
            if !edge {
                assert!(p.abs_diff(out[i]) <= 1, "{x} {y}: {p} {}", out[i]);
                assert!(p.abs_diff(posed[i]) <= 1, "{x} {y}: {p} {}", posed[i]);
            }
        }
    }

    #[test]
    fn a_bent_bar_keeps_its_size() {
        let image = bar(200, 200, [20, 180], [90, 110]);
        let mut puppet = Puppet::new(200, 200, &image, 6.0).unwrap();
        puppet.pins = vec![
            Pin::new([30.0, 100.0]),
            Pin::new([100.0, 100.0]),
            Pin::new([170.0, 100.0]).to([100.0, 170.0]),
        ];
        let warped = puppet.pose();
        let out = warped.draw(200, 200, &image);
        let (a, b) = (opaque(&image), opaque(&out));
        assert!((a - b).abs() < 0.08 * a, "{a} {b}");
        // Each pin took its place with it.
        for pin in &puppet.pins {
            let i = warped.from.iter().position(|p| *p == pin.at).unwrap();
            assert_eq!(warped.to[i], pin.to);
        }
        // No triangle is turned over, and far from the bend they are the same.
        for t in &warped.triangles {
            let area = |p: &[P2]| {
                let [a, b, c] = t.map(|i| p[i as usize]);
                cross(sub(b, a), sub(c, a))
            };
            let (was, is) = (area(&warped.from), area(&warped.to));
            assert!(is > 0.2 * was, "{was} {is}");
        }
    }

    #[test]
    fn a_turned_pin_turns_what_is_round_it_and_one_can_pass_in_front() {
        let image = bar(160, 60, [10, 150], [20, 40]);
        let mut puppet = Puppet::new(160, 60, &image, 6.0).unwrap();
        puppet.pins = vec![Pin::new([80.0, 30.0]).angle(0.5)];
        let warped = puppet.pose();
        for (p, q) in warped.from.iter().zip(&warped.to) {
            let d = sub(*p, [80.0, 30.0]);
            let right = add([80.0, 30.0], turn([0.5f64.cos(), 0.5f64.sin()], d));
            let off = sub(*q, right);
            assert!(dot(off, off).sqrt() < 0.05, "{p:?} {q:?} {right:?}");
        }
        // The right end folded over the left one, in front and then behind.
        for (front, seen) in [(1.0, true), (-1.0, false)] {
            puppet.pins = vec![
                Pin::new([20.0, 30.0]),
                Pin::new([80.0, 30.0]),
                Pin::new([140.0, 30.0]).to([25.0, 30.0]).front(front, 50.0),
            ];
            let warped = puppet.pose();
            let last = warped.triangles.last().unwrap();
            let x = warped.from[last[0] as usize][0];
            assert_eq!(x > 90.0, seen, "{x}");
        }
    }

    #[test]
    fn a_part_without_a_pin_stays() {
        let mut image = bar(100, 40, [5, 30], [10, 30]);
        let other = bar(100, 40, [60, 95], [10, 30]);
        image.iter_mut().zip(&other).for_each(|(a, b)| *a |= b);
        let mut puppet = Puppet::new(100, 40, &image, 5.0).unwrap();
        puppet.pins = vec![Pin::new([15.0, 20.0]).to([15.0, 26.0])];
        let w = puppet.pose();
        for (p, q) in w.from.iter().zip(&w.to) {
            let down = if p[0] < 45.0 { 6.0 } else { 0.0 };
            assert!((q[1] - p[1] - down).abs() < 1e-3, "{p:?} {q:?}");
        }
        assert!(Puppet::new(4, 4, &[0; 64], 5.0).is_err());
        assert!(Puppet::new(4, 4, &[0; 63], 5.0).is_err());
    }

    #[test]
    fn a_grid_bends_smoothly_and_makes_geometry() {
        let mut warp = MeshWarp::new(90, 60, 3, 3).unwrap();
        warp.knot_mut(1, 1).at = [40.0, 10.0];
        warp.smooth();
        // Across a line of the grid the slope does not jump.
        let e = 1e-5;
        for t in [0.2, 0.5, 0.8] {
            let p = |x: f64| warp.place([x, t]);
            let x = 1.0 / 3.0;
            let (a, b) = (sub(p(x), p(x - e)), sub(p(x + e), p(x)));
            let off = sub(a, b).map(|d| d / e);
            assert!(dot(off, off).sqrt() < 0.05, "{off:?}");
        }
        let w = warp.pose(8);
        let g = w.geometry(90, 60);
        assert_eq!(g.triangle_count(), 2 * 24 * 24);
        let p: Vec<_> = g.positions().unwrap().collect();
        let [a, b, c] = g.triangle(0).map(|i| p[i as usize]);
        assert!((b - a).cross(c - a).z > 0.0);
    }
}
