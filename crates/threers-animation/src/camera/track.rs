//! Following features through footage: the marks a camera solve goes by.
//!
//! A [`Tracker`] is given a shot's frames one after another, as grey
//! pictures. In the first it picks corners — places that look unlike what
//! is next to them in every direction, so that they can be found again —
//! and in each frame after it finds where every one of them went. One that
//! cannot be found, or that found from the new frame back does not come
//! out where it was, ends; when too few are left, new ones are picked
//! where there are none. What it gives is [`Track`]s for
//! [`solve_camera`](super::solve_camera).
//!
//! A feature is found by what is around it (Lucas and Kanade's way, from a
//! small picture of the frame to the full one, so that it may have moved
//! far). That takes footage in which things look the same from one frame
//! to the next: no cuts, no heavy blur, light that does not jump. Things
//! that move in the scene are followed too, and are the solve's to leave
//! out.

use super::solve::Track;

/// How features are picked and followed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackOptions {
    /// The most features followed at once.
    pub features: usize,
    /// The least distance between two, in pixels.
    pub spacing: f32,
    /// Half the side of the patch a feature is known by, in pixels.
    pub patch: usize,
    /// How many times the picture is halved: each halving doubles how far
    /// a feature may move between two frames, about `patch` pixels at none.
    pub levels: usize,
    /// How good a corner must be, as a share of the best in its frame.
    pub quality: f32,
    /// How far, in pixels, a feature found forwards and then backwards may
    /// come out from where it was.
    pub drift: f32,
    /// Tracks seen in fewer frames than this are not given.
    pub shortest: usize,
}

impl Default for TrackOptions {
    fn default() -> Self {
        TrackOptions {
            features: 300,
            spacing: 12.0,
            patch: 7,
            levels: 3,
            quality: 0.02,
            drift: 0.5,
            shortest: 5,
        }
    }
}

/// A grey picture, rows from the top.
#[derive(Clone)]
struct Grey {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Grey {
    /// The value at a place between pixels; pixel `(i, j)`'s is at its
    /// corner `(i, j)` here. Past the edge it is the edge's.
    fn at(&self, x: f32, y: f32) -> f32 {
        let x = x.clamp(0.0, (self.w - 1) as f32);
        let y = y.clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let row = |y: usize| self.v[y * self.w + x0] * (1.0 - fx) + self.v[y * self.w + x1] * fx;
        row(y0) * (1.0 - fy) + row(y1) * fy
    }

    fn get(&self, x: isize, y: isize) -> f32 {
        let x = x.clamp(0, self.w as isize - 1) as usize;
        let y = y.clamp(0, self.h as isize - 1) as usize;
        self.v[y * self.w + x]
    }

    /// Half the size, each pixel the smoothed middle of four.
    fn halved(&self) -> Grey {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        // 1 3 3 1 each way about the middle of each two by two.
        let k = [0.125, 0.375, 0.375, 0.125];
        let mut across = vec![0.0; w * self.h];
        for y in 0..self.h {
            for x in 0..w {
                let mut s = 0.0;
                for (i, k) in k.iter().enumerate() {
                    s += k * self.get(2 * x as isize + i as isize - 1, y as isize);
                }
                across[y * w + x] = s;
            }
        }
        let mut v = vec![0.0; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut s = 0.0;
                for (i, k) in k.iter().enumerate() {
                    let yy = (2 * y as isize + i as isize - 1).clamp(0, self.h as isize - 1);
                    s += k * across[yy as usize * w + x];
                }
                v[y * w + x] = s;
            }
        }
        Grey { w, h, v }
    }
}

/// A frame and its halvings, the full one first.
struct Pyramid {
    levels: Vec<Grey>,
}

impl Pyramid {
    fn new(width: usize, height: usize, luma: &[u8], levels: usize) -> Pyramid {
        let full = Grey {
            w: width,
            h: height,
            v: luma.iter().map(|&b| f32::from(b)).collect(),
        };
        let mut all = vec![full];
        for _ in 0..levels {
            let last = all.last().expect("one at least");
            if last.w.min(last.h) < 32 {
                break;
            }
            all.push(last.halved());
        }
        Pyramid { levels: all }
    }
}

/// Where the patch about `from` in `a` is in `b`, starting the search at
/// `guess`; nothing if it cannot be told.
fn follow(
    a: &Pyramid,
    b: &Pyramid,
    from: [f32; 2],
    guess: [f32; 2],
    patch: usize,
) -> Option<[f32; 2]> {
    let r = patch as isize;
    let side = (2 * patch + 1) * (2 * patch + 1);
    let mut template = vec![0.0f32; side];
    let mut gx = vec![0.0f32; side];
    let mut gy = vec![0.0f32; side];
    // How far it has moved, in the pixels of the level at hand.
    let top = a.levels.len().min(b.levels.len()) - 1;
    let shrink = (1u32 << top) as f32;
    let mut d = [(guess[0] - from[0]) / shrink, (guess[1] - from[1]) / shrink];
    for level in (0..=top).rev() {
        let (ia, ib) = (&a.levels[level], &b.levels[level]);
        let s = (1u32 << level) as f32;
        // A pixel's middle is half a pixel in from its corner, at every
        // size: so places halve about that.
        let p = [(from[0] + 0.5) / s - 0.5, (from[1] + 0.5) / s - 0.5];
        let (mut sxx, mut sxy, mut syy) = (0.0f32, 0.0f32, 0.0f32);
        let mut i = 0;
        for v in -r..=r {
            for u in -r..=r {
                let (x, y) = (p[0] + u as f32, p[1] + v as f32);
                template[i] = ia.at(x, y);
                gx[i] = 0.5 * (ia.at(x + 1.0, y) - ia.at(x - 1.0, y));
                gy[i] = 0.5 * (ia.at(x, y + 1.0) - ia.at(x, y - 1.0));
                sxx += gx[i] * gx[i];
                sxy += gx[i] * gy[i];
                syy += gy[i] * gy[i];
                i += 1;
            }
        }
        let det = sxx * syy - sxy * sxy;
        // Nothing to hold on to in one direction or in any.
        let least = 0.5 * (sxx + syy - ((sxx - syy).powi(2) + 4.0 * sxy * sxy).sqrt());
        if det <= 1e-6 || least < 1e-3 * side as f32 {
            if level == 0 {
                return None;
            }
            d = [d[0] * 2.0, d[1] * 2.0];
            continue;
        }
        for _ in 0..20 {
            let (mut bx, mut by) = (0.0f32, 0.0f32);
            let mut i = 0;
            for v in -r..=r {
                for u in -r..=r {
                    let now = ib.at(p[0] + d[0] + u as f32, p[1] + d[1] + v as f32);
                    let e = template[i] - now;
                    bx += e * gx[i];
                    by += e * gy[i];
                    i += 1;
                }
            }
            let step = [(syy * bx - sxy * by) / det, (sxx * by - sxy * bx) / det];
            d = [d[0] + step[0], d[1] + step[1]];
            if step[0].hypot(step[1]) < 0.01 {
                break;
            }
        }
        if level > 0 {
            d = [d[0] * 2.0, d[1] * 2.0];
        }
    }
    let to = [from[0] + d[0], from[1] + d[1]];
    let full = &b.levels[0];
    let edge = patch as f32 * 0.5;
    let inside = to[0] >= edge
        && to[1] >= edge
        && to[0] <= full.w as f32 - 1.0 - edge
        && to[1] <= full.h as f32 - 1.0 - edge;
    (inside && to[0].is_finite() && to[1].is_finite()).then_some(to)
}

/// How unlike their surroundings places of a picture are: for each pixel
/// the lesser of the two ways its patch changes (Shi and Tomasi's measure).
fn corners(g: &Grey, patch: usize) -> Vec<f32> {
    let (w, h) = (g.w, g.h);
    let mut products = vec![[0.0f32; 3]; w * h];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let dx = 0.5 * (g.get(x + 1, y) - g.get(x - 1, y));
            let dy = 0.5 * (g.get(x, y + 1) - g.get(x, y - 1));
            products[y as usize * w + x as usize] = [dx * dx, dx * dy, dy * dy];
        }
    }
    // Summed over the patch: along rows, then along columns, each a sum
    // that slides.
    let r = patch as isize;
    let mut rows = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        let mut run = [0.0f32; 3];
        let row = &products[y * w..(y + 1) * w];
        for x in -r..w as isize + r {
            let enter = x;
            if (0..w as isize).contains(&enter) {
                for k in 0..3 {
                    run[k] += row[enter as usize][k];
                }
            }
            let leave = x - 2 * r - 1;
            if (0..w as isize).contains(&leave) {
                for k in 0..3 {
                    run[k] -= row[leave as usize][k];
                }
            }
            let centre = x - r;
            if (0..w as isize).contains(&centre) {
                rows[y * w + centre as usize] = run;
            }
        }
    }
    let mut out = vec![0.0f32; w * h];
    for x in 0..w {
        let mut run = [0.0f32; 3];
        for y in -r..h as isize + r {
            if (0..h as isize).contains(&y) {
                for k in 0..3 {
                    run[k] += rows[y as usize * w + x][k];
                }
            }
            let leave = y - 2 * r - 1;
            if (0..h as isize).contains(&leave) {
                for k in 0..3 {
                    run[k] -= rows[leave as usize * w + x][k];
                }
            }
            let centre = y - r;
            if (0..h as isize).contains(&centre) {
                let [a, b, c] = run;
                out[centre as usize * w + x] =
                    0.5 * (a + c - ((a - c) * (a - c) + 4.0 * b * b).sqrt());
            }
        }
    }
    out
}

/// A feature being followed.
struct Live {
    track: usize,
    at: [f32; 2],
}

/// Follows features through a shot, a frame at a time: see the
/// [module](self).
///
/// ```
/// use threers_animation::camera::{TrackOptions, Tracker};
///
/// // Two frames of a picture with a bright square in it, moved by three.
/// let frame = |shift: usize| -> Vec<u8> {
///     (0..96 * 96)
///         .map(|i| {
///             let (x, y) = (i % 96, i / 96);
///             let inside = (30 + shift..60 + shift).contains(&x) && (30..60).contains(&y);
///             if inside { 220 } else { 30 }
///         })
///         .collect()
/// };
/// let mut tracker = Tracker::new(96, 96, TrackOptions { shortest: 2, ..Default::default() });
/// tracker.push(0, &frame(0));
/// tracker.push(1, &frame(3));
/// let tracks = tracker.finish();
/// // Its four corners, each three to the right.
/// assert_eq!(tracks.len(), 4);
/// for t in &tracks {
///     assert!((t.marks[1].1[0] - t.marks[0].1[0] - 3.0).abs() < 0.1);
/// }
/// ```
pub struct Tracker {
    width: usize,
    height: usize,
    options: TrackOptions,
    last: Option<Pyramid>,
    live: Vec<Live>,
    tracks: Vec<Track>,
}

impl Tracker {
    /// For frames `width` by `height`.
    ///
    /// # Panics
    /// If either is nothing.
    pub fn new(width: u32, height: u32, options: TrackOptions) -> Tracker {
        assert!(width > 0 && height > 0, "a frame has a size");
        Tracker {
            width: width as usize,
            height: height as usize,
            options: TrackOptions {
                patch: options.patch.max(1),
                ..options
            },
            last: None,
            live: Vec::new(),
            tracks: Vec::new(),
        }
    }

    /// How many features are being followed now.
    pub fn following(&self) -> usize {
        self.live.len()
    }

    /// The next frame of the shot, by its number: its brightness, one
    /// byte a pixel, rows from the top. Frames come in order; one may be
    /// missing.
    ///
    /// # Panics
    /// If `luma` is not `width × height` bytes.
    pub fn push(&mut self, frame: u32, luma: &[u8]) {
        assert_eq!(
            luma.len(),
            self.width * self.height,
            "a frame is one byte a pixel"
        );
        let o = self.options;
        let now = Pyramid::new(self.width, self.height, luma, o.levels);
        if let Some(before) = &self.last {
            let mut kept = Vec::with_capacity(self.live.len());
            for f in self.live.drain(..) {
                let Some(to) = follow(before, &now, f.at, f.at, o.patch) else {
                    continue;
                };
                // From there back, it comes out where it was.
                let Some(back) = follow(&now, before, to, f.at, o.patch) else {
                    continue;
                };
                if (back[0] - f.at[0]).hypot(back[1] - f.at[1]) > o.drift {
                    continue;
                }
                kept.push(Live {
                    track: f.track,
                    at: to,
                });
            }
            // Two that have run together are one: the older stays.
            let mut apart: Vec<Live> = Vec::with_capacity(kept.len());
            for f in kept {
                let near = apart
                    .iter()
                    .any(|g| (g.at[0] - f.at[0]).hypot(g.at[1] - f.at[1]) < 0.25 * o.spacing);
                if !near {
                    apart.push(f);
                }
            }
            self.live = apart;
        }
        if self.live.len() * 10 < o.features * 7 || self.last.is_none() {
            self.pick(&now.levels[0]);
        }
        for f in &self.live {
            // A pixel's middle is half a pixel from its corner.
            let at = [f64::from(f.at[0]) + 0.5, f64::from(f.at[1]) + 0.5];
            self.tracks[f.track].marks.push((frame, at));
        }
        self.last = Some(now);
    }

    /// New features where there are none, the best corners first.
    fn pick(&mut self, picture: &Grey) {
        let o = self.options;
        let score = corners(picture, o.patch);
        let best = score.iter().copied().fold(0.0f32, f32::max);
        if best <= 0.0 {
            return;
        }
        let (w, h) = (picture.w, picture.h);
        let edge = o.patch + 2;
        let mut found: Vec<(f32, usize)> = Vec::new();
        for y in edge..h.saturating_sub(edge) {
            for x in edge..w.saturating_sub(edge) {
                let s = score[y * w + x];
                if s < o.quality * best {
                    continue;
                }
                // The best of its own neighbours.
                let peak = (-1isize..=1).all(|v| {
                    (-1isize..=1).all(|u| {
                        let other = (y as isize + v) as usize * w + (x as isize + u) as usize;
                        score[other] <= s
                    })
                });
                if peak {
                    found.push((s, y * w + x));
                }
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        // Which squares of the picture have a feature, to keep them apart.
        let cell = o.spacing.max(1.0);
        let (gw, gh) = (
            (w as f32 / cell) as usize + 1,
            (h as f32 / cell) as usize + 1,
        );
        let mut grid: Vec<Vec<[f32; 2]>> = vec![Vec::new(); gw * gh];
        let square = |at: [f32; 2]| {
            ((at[1] / cell) as usize).min(gh - 1) * gw + ((at[0] / cell) as usize).min(gw - 1)
        };
        for f in &self.live {
            grid[square(f.at)].push(f.at);
        }
        for (_, i) in found {
            if self.live.len() >= o.features {
                break;
            }
            let at = [(i % w) as f32, (i / w) as f32];
            let (cx, cy) = ((at[0] / cell) as isize, (at[1] / cell) as isize);
            let mut free = true;
            for v in -1..=1 {
                for u in -1..=1 {
                    let (x, y) = (cx + u, cy + v);
                    if x < 0 || y < 0 || x >= gw as isize || y >= gh as isize {
                        continue;
                    }
                    free &= grid[y as usize * gw + x as usize]
                        .iter()
                        .all(|p| (p[0] - at[0]).hypot(p[1] - at[1]) >= o.spacing);
                }
            }
            if !free {
                continue;
            }
            grid[square(at)].push(at);
            self.live.push(Live {
                track: self.tracks.len(),
                at,
            });
            self.tracks.push(Track::default());
        }
    }

    /// The tracks, those long enough to go by.
    pub fn finish(self) -> Vec<Track> {
        let shortest = self.options.shortest;
        self.tracks
            .into_iter()
            .filter(|t| t.marks.len() >= shortest.max(1))
            .collect()
    }
}

/// Follows features through a whole shot: its frames in order, each the
/// brightness of a picture `width` by `height`, one byte a pixel; they are
/// numbered from 0.
///
/// # Panics
/// If a frame is not `width × height` bytes.
pub fn track_features(
    frames: &[&[u8]],
    width: u32,
    height: u32,
    options: &TrackOptions,
) -> Vec<Track> {
    let mut tracker = Tracker::new(width, height, *options);
    for (i, frame) in frames.iter().enumerate() {
        tracker.push(i as u32, frame);
    }
    tracker.finish()
}

#[cfg(test)]
mod tests;
