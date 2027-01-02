use super::*;

struct Rand(u64);
impl Rand {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// A picture of soft spots of many sizes, as a function of the place: so
/// that it can be drawn moved by any part of a pixel.
struct Spots(Vec<([f32; 2], f32, f32)>);

impl Spots {
    fn new(count: usize, size: f32, seed: u64) -> Spots {
        let mut r = Rand(seed);
        Spots(
            (0..count)
                .map(|_| {
                    let at = [r.unit() * size, r.unit() * size];
                    (at, 2.0 + 4.0 * r.unit(), 60.0 * (r.unit() - 0.5))
                })
                .collect(),
        )
    }

    /// The frame `w` by `h` whose pixel `(x, y)` shows the place
    /// `zoom · (x, y) + shift` of the picture.
    fn frame(&self, w: usize, h: usize, shift: [f32; 2], zoom: f32) -> Vec<u8> {
        let mut v = vec![128.0f32; w * h];
        for (at, wide, bright) in &self.0 {
            // Where the spot is in the frame, and how wide there.
            let c = [(at[0] - shift[0]) / zoom, (at[1] - shift[1]) / zoom];
            let s = wide / zoom;
            let reach = (3.5 * s).ceil() as isize;
            for y in c[1] as isize - reach..=c[1] as isize + reach {
                for x in c[0] as isize - reach..=c[0] as isize + reach {
                    if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
                        continue;
                    }
                    // A pixel's middle.
                    let (dx, dy) = (x as f32 + 0.5 - c[0], y as f32 + 0.5 - c[1]);
                    v[y as usize * w + x as usize] +=
                        bright * (-(dx * dx + dy * dy) / (2.0 * s * s)).exp();
                }
            }
        }
        v.iter()
            .map(|b| b.clamp(0.0, 255.0).round() as u8)
            .collect()
    }
}

#[test]
fn features_are_followed_to_a_part_of_a_pixel() {
    let (w, h) = (200usize, 160usize);
    let spots = Spots::new(900, 400.0, 5);
    // The picture slides and grows a little each frame.
    let view = |i: usize| {
        let t = i as f32;
        ([60.0 + 2.3 * t, 50.0 - 1.4 * t], 1.0 - 0.004 * t)
    };
    let frames: Vec<Vec<u8>> = (0..12)
        .map(|i| spots.frame(w, h, view(i).0, view(i).1))
        .collect();
    let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    let options = TrackOptions {
        features: 120,
        ..TrackOptions::default()
    };
    let tracks = track_features(&refs, w as u32, h as u32, &options);
    assert!(tracks.len() >= 60, "{}", tracks.len());
    let whole = tracks.iter().filter(|t| t.marks.len() == 12).count();
    assert!(whole >= 40, "{whole}");
    // Each mark, taken back to the picture, is the place its track began at.
    let place = |frame: u32, at: [f64; 2]| {
        let (shift, zoom) = view(frame as usize);
        [
            f64::from(zoom) * at[0] + f64::from(shift[0]),
            f64::from(zoom) * at[1] + f64::from(shift[1]),
        ]
    };
    let (mut worst, mut sum, mut n) = (0.0f64, 0.0f64, 0);
    for t in &tracks {
        let from = place(t.marks[0].0, t.marks[0].1);
        for (frame, at) in &t.marks[1..] {
            let now = place(*frame, *at);
            let off = (now[0] - from[0]).hypot(now[1] - from[1]);
            worst = worst.max(off);
            sum += off;
            n += 1;
        }
        // In order, a frame once.
        assert!(t.marks.windows(2).all(|m| m[0].0 < m[1].0));
    }
    assert!(sum / f64::from(n) < 0.08, "{}", sum / f64::from(n));
    assert!(worst < 0.6, "{worst}");
    // No two start nearer than they may.
    for (i, a) in tracks.iter().enumerate() {
        for b in &tracks[..i] {
            if a.marks[0].0 == b.marks[0].0 {
                let (p, q) = (a.marks[0].1, b.marks[0].1);
                assert!((p[0] - q[0]).hypot(p[1] - q[1]) >= 12.0 - 1e-3);
            }
        }
    }
}

#[test]
fn a_far_move_is_found_through_the_small_pictures() {
    let (w, h) = (240usize, 200usize);
    let spots = Spots::new(500, 500.0, 9);
    // Nineteen pixels between two frames: more than a patch is wide.
    let a = spots.frame(w, h, [80.0, 80.0], 1.0);
    let b = spots.frame(w, h, [99.0, 73.0], 1.0);
    let options = TrackOptions {
        shortest: 2,
        features: 80,
        ..TrackOptions::default()
    };
    let far = track_features(&[&a, &b], w as u32, h as u32, &options);
    assert!(far.len() >= 30, "{}", far.len());
    let mut sum = 0.0;
    for t in &far {
        let d = [
            t.marks[1].1[0] - t.marks[0].1[0],
            t.marks[1].1[1] - t.marks[0].1[1],
        ];
        let off = (d[0] + 19.0).hypot(d[1] - 7.0);
        assert!(off < 0.6, "{d:?}");
        sum += off;
    }
    assert!(
        sum / (far.len() as f64) < 0.15,
        "{}",
        sum / far.len() as f64
    );
    // At full size only, it is too far.
    let flat = TrackOptions {
        levels: 0,
        ..options
    };
    let near = track_features(&[&a, &b], w as u32, h as u32, &flat);
    assert!(
        near.len() * 3 < far.len(),
        "{} of {}",
        near.len(),
        far.len()
    );
}

#[test]
fn features_end_and_new_ones_begin() {
    let (w, h) = (160usize, 120usize);
    let spots = Spots::new(1500, 700.0, 13);
    // Sliding a picture's width in all: what is in the first frame is gone
    // by the last.
    let frames: Vec<Vec<u8>> = (0..30)
        .map(|i| spots.frame(w, h, [40.0 + 6.0 * i as f32, 60.0], 1.0))
        .collect();
    let mut tracker = Tracker::new(
        w as u32,
        h as u32,
        TrackOptions {
            features: 60,
            ..Default::default()
        },
    );
    let mut counts = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        tracker.push(i as u32, f);
        counts.push(tracker.following());
    }
    // Never few: what leaves is made up for. (The picture has some sixty
    // spots in a frame, and not all are far enough from the next.)
    let least = *counts.iter().min().unwrap();
    assert!(least >= 15, "{counts:?}");
    let tracks = tracker.finish();
    assert!(tracks.iter().all(|t| t.marks.len() >= 5));
    assert!(tracks.iter().any(|t| t.marks[0].0 == 0));
    assert!(tracks.iter().any(|t| t.marks[0].0 > 15));
    assert!(tracks.iter().all(|t| t.marks.len() < 30));
    // A picture of nothing has nothing to follow.
    let blank = vec![90u8; w * h];
    assert!(track_features(
        &[&blank, &blank],
        w as u32,
        h as u32,
        &TrackOptions::default()
    )
    .is_empty());
}
