use super::*;
use threers::cameras::Camera;

const W: u32 = 1280;
const H: u32 = 720;
const FOCAL: f64 = 1100.0;

struct Rand(u64);
impl Rand {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    /// About normal, with a spread of one.
    fn noise(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }
}

/// A camera at `eye` looking at `target`, with +y up.
fn looking(frame: u32, eye: V3, target: V3) -> SolvedFrame {
    let back = unit(sub(eye, target));
    let right = unit(cross([0.0, 1.0, 0.0], back));
    SolvedFrame {
        frame,
        position: eye,
        right,
        up: cross(back, right),
        back,
    }
}

/// A camera going sideways and a little in, turning to keep a place ahead
/// in view, over `n` frames.
fn path(n: u32) -> Vec<SolvedFrame> {
    (0..n)
        .map(|i| {
            let t = f64::from(i) / f64::from(n - 1);
            let eye = [3.0 * t - 1.5, 0.3 * (t * 3.0).sin(), 0.6 * t];
            looking(i, eye, [0.4 * t, 0.0, -8.0])
        })
        .collect()
}

fn cloud(n: usize, seed: u64) -> Vec<V3> {
    let mut r = Rand(seed);
    (0..n)
        .map(|_| {
            [
                r.between(-5.0, 5.0),
                r.between(-3.0, 3.0),
                r.between(-14.0, -5.0),
            ]
        })
        .collect()
}

/// Each point's marks in the frames that see it, `noise` pixels off, and
/// only from its own first frame to its last.
fn tracks(
    frames: &[SolvedFrame],
    points: &[V3],
    noise: f64,
    windows: bool,
    seed: u64,
) -> Vec<Track> {
    let mut r = Rand(seed);
    let n = frames.len();
    points
        .iter()
        .map(|p| {
            let (from, to) = if windows {
                let from = (r.unit() * n as f64 * 0.6) as usize;
                (
                    from,
                    (from + n / 3 + (r.unit() * n as f64 * 0.5) as usize).min(n),
                )
            } else {
                (0, n)
            };
            let marks = frames[from..to]
                .iter()
                .filter_map(|f| {
                    let at = f.project(*p, FOCAL, W, H)?;
                    let inside = at[0] >= 0.0
                        && at[1] >= 0.0
                        && at[0] < f64::from(W)
                        && at[1] < f64::from(H);
                    inside.then(|| {
                        (
                            f.frame,
                            [at[0] + noise * r.noise(), at[1] + noise * r.noise()],
                        )
                    })
                })
                .collect();
            Track { marks }
        })
        .collect()
}

/// How far the solved cameras are from the true ones once they are laid
/// over each other by their first frame and the length of the path: the
/// worst place, as a share of that length, and the worst turn in degrees.
fn against(solve: &Solve, truth: &[SolvedFrame]) -> (f64, f64) {
    let own = |frames: &[SolvedFrame], f: &SolvedFrame| {
        let base = &frames[0];
        let d = sub(f.position, base.position);
        // In the first camera's own axes.
        let place = [dot(d, base.right), dot(d, base.up), dot(d, base.back)];
        let axes = [f.right, f.up, f.back]
            .map(|a| [dot(a, base.right), dot(a, base.up), dot(a, base.back)]);
        (place, axes)
    };
    let truth: Vec<SolvedFrame> = solve
        .frames
        .iter()
        .map(|f| *truth.iter().find(|t| t.frame == f.frame).unwrap())
        .collect();
    let length =
        |frames: &[SolvedFrame]| norm(sub(frames[frames.len() - 1].position, frames[0].position));
    let (ls, lt) = (length(&solve.frames), length(&truth));
    let (mut place, mut turn) = (0.0f64, 0.0f64);
    for (s, t) in solve.frames.iter().zip(&truth) {
        let (ps, as_) = own(&solve.frames, s);
        let (pt, at) = own(&truth, t);
        place = place.max(norm(sub(scale(ps, 1.0 / ls), scale(pt, 1.0 / lt))));
        for (a, b) in as_.iter().zip(&at) {
            turn = turn.max(dot(*a, *b).clamp(-1.0, 1.0).acos().to_degrees());
        }
    }
    (place, turn)
}

#[test]
fn exact_tracks_give_the_camera_back() {
    let truth = path(24);
    let points = cloud(80, 3);
    let marks = tracks(&truth, &points, 0.0, false, 5);
    let solve = solve_camera(&marks, &SolveOptions::new(W, H).focal(FOCAL)).unwrap();
    assert_eq!(solve.frames.len(), 24);
    assert!(solve.error < 1e-3, "{}", solve.error);
    let (place, turn) = against(&solve, &truth);
    assert!(place < 1e-4 && turn < 1e-3, "{place} {turn}");
    // Every feature seen through most of the shot is placed.
    for (track, point) in marks.iter().zip(&solve.points) {
        assert!(
            track.marks.len() < 12 || point.is_some(),
            "{}",
            track.marks.len()
        );
    }
    // Each feature falls on its marks through the solved cameras.
    for (track, point) in marks.iter().zip(&solve.points) {
        let Some(point) = point else { continue };
        for (frame, at) in &track.marks {
            let f = solve.frames.iter().find(|f| f.frame == *frame).unwrap();
            let seen = f.project(*point, solve.focal, W, H).unwrap();
            assert!((seen[0] - at[0]).hypot(seen[1] - at[1]) < 0.01);
        }
    }
    // The same seed, the same answer.
    let again = solve_camera(&marks, &SolveOptions::new(W, H).focal(FOCAL)).unwrap();
    assert_eq!(again, solve);
}

#[test]
fn noise_wrong_tracks_and_short_tracks_are_lived_with() {
    let truth = path(28);
    let points = cloud(140, 11);
    let mut marks = tracks(&truth, &points, 0.4, true, 13);
    // A tenth of the tracks follow nothing: marks anywhere.
    let mut r = Rand(17);
    let wrong: Vec<usize> = (0..marks.len()).step_by(10).collect();
    for &t in &wrong {
        for m in &mut marks[t].marks {
            m.1 = [r.between(0.0, f64::from(W)), r.between(0.0, f64::from(H))];
        }
    }
    let solve = solve_camera(&marks, &SolveOptions::new(W, H).focal(FOCAL)).unwrap();
    assert_eq!(solve.frames.len(), 28);
    // About the noise that was put in, in both directions together.
    assert!(solve.error > 0.3 && solve.error < 0.8, "{}", solve.error);
    let (place, turn) = against(&solve, &truth);
    assert!(place < 0.02 && turn < 0.15, "{place} {turn}");
    let kept = wrong.iter().filter(|&&t| solve.points[t].is_some()).count();
    assert!(kept <= wrong.len() / 4, "{kept} of {}", wrong.len());
    let placed = solve.points.iter().filter(|p| p.is_some()).count();
    let seen = marks.iter().filter(|t| t.marks.len() >= 8).count();
    assert!(placed * 10 > seen * 7, "{placed} of {seen}");
}

#[test]
fn the_lens_is_found_when_it_is_not_given() {
    let truth = path(20);
    let points = cloud(90, 23);
    let marks = tracks(&truth, &points, 0.2, false, 29);
    let solve = solve_camera(&marks, &SolveOptions::new(W, H)).unwrap();
    assert!((solve.focal / FOCAL - 1.0).abs() < 0.03, "{}", solve.focal);
    assert!(solve.error < 0.5, "{}", solve.error);
    let (place, turn) = against(&solve, &truth);
    assert!(place < 0.03 && turn < 0.3, "{place} {turn}");
    let want = (2.0 * (360.0 / FOCAL).atan()).to_degrees();
    assert!((f64::from(solve.fov()) - want).abs() < 1.5);
}

#[test]
fn what_cannot_be_solved_is_refused() {
    let options = SolveOptions::new(W, H).focal(FOCAL);
    assert!(solve_camera(&[], &options).is_err());
    let truth = path(10);
    let few = tracks(&truth, &cloud(5, 1), 0.0, false, 1);
    assert!(solve_camera(&few, &options).is_err());
    // A camera that only turns shows no depth.
    let turning: Vec<SolvedFrame> = (0..12)
        .map(|i| looking(i, [0.0; 3], [0.2 * f64::from(i) - 1.0, 0.0, -8.0]))
        .collect();
    let marks = tracks(&turning, &cloud(80, 7), 0.2, false, 9);
    let e = solve_camera(&marks, &options).unwrap_err();
    assert!(e.0.contains("far enough apart"), "{e}");
    assert!(solve_camera(&marks, &SolveOptions::new(W, H).focal(-1.0)).is_err());
    let bad = SolveOptions {
        keyframes: Some((0, 99)),
        ..options
    };
    assert!(solve_camera(&tracks(&truth, &cloud(40, 2), 0.0, false, 2), &bad).is_err());
}

#[test]
fn a_solve_becomes_cameras_in_a_scene() {
    let truth = path(16);
    let points = cloud(60, 31);
    let marks = tracks(&truth, &points, 0.0, false, 37);
    let mut solve = solve_camera(&marks, &SolveOptions::new(W, H).focal(FOCAL)).unwrap();
    // The scale, by two features whose distance is known.
    let mut placed = (0..points.len()).filter(|&i| solve.points[i].is_some());
    let (a, b) = (placed.next().unwrap(), placed.next().unwrap());
    let far = |s: &Solve| norm(sub(s.points[a].unwrap(), s.points[b].unwrap()));
    let real = norm(sub(points[a], points[b]));
    solve.rescale(real / far(&solve));
    assert!((far(&solve) - real).abs() < 1e-9);
    let path_length = norm(sub(solve.frames[15].position, solve.frames[0].position));
    let true_length = norm(sub(truth[15].position, truth[0].position));
    assert!(
        (path_length / true_length - 1.0).abs() < 1e-3,
        "{path_length}"
    );
    // One feature the middle, and the true up as up.
    let first = solve.frames[0];
    let t0 = truth[0];
    // The world's up as the solved world has it: by the first camera's axes.
    let share = [t0.right[1], t0.up[1], t0.back[1]];
    let up = add(
        add(scale(first.right, share[0]), scale(first.up, share[1])),
        scale(first.back, share[2]),
    );
    solve.orient(solve.points[a].unwrap(), up);
    assert!(norm(solve.points[a].unwrap()) < 1e-9);
    for (f, t) in solve.frames.iter().zip(&truth) {
        assert!(
            (f.position[1] - (t.position[1] - points[a][1])).abs() < 2e-3,
            "{f:?}"
        );
        assert!((f.up[1] - t.up[1]).abs() < 1e-3);
    }
    // Through a scene's camera the features fall on their marks still.
    for i in [0usize, 7, 15] {
        let camera = solve.camera(i);
        let vp = camera.projection_matrix().multiply(&camera.view_matrix());
        for (track, point) in marks.iter().zip(&solve.points).take(20) {
            let (Some(point), Some(mark)) = (
                point,
                track.marks.iter().find(|m| m.0 == solve.frames[i].frame),
            ) else {
                continue;
            };
            let p = threers::math::Vector3::new(point[0] as f32, point[1] as f32, point[2] as f32);
            let ndc = p.apply_matrix4(&vp);
            let x = (f64::from(ndc.x) + 1.0) * 0.5 * f64::from(W);
            let y = (1.0 - f64::from(ndc.y)) * 0.5 * f64::from(H);
            assert!(
                (x - mark.1[0]).hypot(y - mark.1[1]) < 0.5,
                "{x} {y} for {:?}",
                mark.1
            );
        }
    }
    let clip = solve.clip(24.0);
    assert_eq!(clip.keys.len(), 16);
    assert!((clip.keys[15].time - 15.0 / 24.0).abs() < 1e-6);
    let eye = clip.keys[7].pose.eye();
    let want = solve.frames[7].position;
    assert!((f64::from(eye.x) - want[0]).abs() < 1e-3 && (f64::from(eye.z) - want[2]).abs() < 1e-3);
}

/// The shot's marks as a lens with this distortion would have drawn them.
fn bowed(marks: &[Track], k: [f64; 2]) -> Vec<Track> {
    let lens = Lens {
        focal: FOCAL,
        k,
        radius: 0.5 * f64::from(W).hypot(f64::from(H)),
    };
    let (cx, cy) = (f64::from(W) * 0.5, f64::from(H) * 0.5);
    marks
        .iter()
        .map(|t| Track {
            marks: t
                .marks
                .iter()
                .map(|(f, at)| {
                    let d = lens.distort([at[0] - cx, at[1] - cy]);
                    (*f, [d[0] + cx, d[1] + cy])
                })
                .collect(),
        })
        .collect()
}

#[test]
fn a_lens_that_distorts_is_allowed_for_and_found() {
    let truth = path(20);
    let points = cloud(110, 41);
    let k = [-0.11, 0.025];
    let marks = bowed(&tracks(&truth, &points, 0.15, false, 43), k);
    // Out and back is where it was.
    let lens = Lens {
        focal: FOCAL,
        k,
        radius: 700.0,
    };
    for at in [[0.0, 0.0], [300.0, -200.0], [-640.0, 360.0]] {
        let back = lens.undistort(lens.distort(at));
        assert!((back[0] - at[0]).hypot(back[1] - at[1]) < 1e-8, "{back:?}");
    }
    // Taken for a pinhole, the corners are tens of pixels off: what is left
    // to believe is the middle of the picture, and the solve is worse.
    let blind = solve_camera(&marks, &SolveOptions::new(W, H).focal(FOCAL));
    let blind_off = blind.map_or(f64::MAX, |s| against(&s, &truth).0);
    // Told the distortion, it is as good as without any.
    let told = SolveOptions::new(W, H).focal(FOCAL).distortion(k[0], k[1]);
    let solve = solve_camera(&marks, &told).unwrap();
    assert_eq!(solve.frames.len(), 20);
    assert!(solve.error < 0.4, "{}", solve.error);
    let (place, turn) = against(&solve, &truth);
    assert!(place < 0.01 && turn < 0.1, "{place} {turn}");
    assert!(blind_off > 2.0 * place, "{blind_off} against {place}");
    // Features fall on their marks through the lens, and not without it.
    let (track, point) = marks
        .iter()
        .zip(&solve.points)
        .filter(|(t, p)| p.is_some() && !t.marks.is_empty())
        .max_by(|a, b| {
            let far = |t: &Track| (t.marks[0].1[0] - 640.0).hypot(t.marks[0].1[1] - 360.0);
            far(a.0).total_cmp(&far(b.0))
        })
        .unwrap();
    let (frame, mark) = track.marks[0];
    let at = solve.frames.iter().position(|f| f.frame == frame).unwrap();
    let drawn = solve.project(at, point.unwrap()).unwrap();
    assert!(
        (drawn[0] - mark[0]).hypot(drawn[1] - mark[1]) < 1.0,
        "{drawn:?} {mark:?}"
    );
    let ideal = solve.frames[at]
        .project(point.unwrap(), solve.focal, W, H)
        .unwrap();
    assert!(
        (ideal[0] - mark[0]).hypot(ideal[1] - mark[1]) > 5.0,
        "{ideal:?} {mark:?}"
    );
    let back = solve.distort(solve.undistort(mark));
    assert!((back[0] - mark[0]).hypot(back[1] - mark[1]) < 1e-6);
    // Not told, it finds it.
    let found = solve_camera(
        &marks,
        &SolveOptions::new(W, H).focal(FOCAL).find_distortion(),
    )
    .unwrap();
    assert_eq!(found.frames.len(), 20);
    assert!(
        (found.distortion[0] - k[0]).abs() < 0.01,
        "{:?}",
        found.distortion
    );
    assert!(
        (found.distortion[1] - k[1]).abs() < 0.015,
        "{:?}",
        found.distortion
    );
    assert!(found.error < 0.4, "{}", found.error);
    let (place, turn) = against(&found, &truth);
    assert!(place < 0.02 && turn < 0.2, "{place} {turn}");
}

/// The whole of it: pictures in, a camera out. The features of a scene are
/// drawn as soft dots through a moving camera, followed by the tracker, and
/// the camera solved from what it followed.
#[test]
fn footage_is_tracked_and_solved() {
    use super::super::track::{track_features, TrackOptions};
    let (w, h, focal) = (480u32, 270u32, 412.5);
    let truth = path(16);
    let points = cloud(420, 53);
    let mut r = Rand(59);
    let looks: Vec<(f64, f64)> = points
        .iter()
        .map(|_| (r.between(1.6, 3.2), r.between(-70.0, 70.0)))
        .collect();
    let frames: Vec<Vec<u8>> = truth
        .iter()
        .map(|f| {
            let mut v = vec![128.0f64; (w * h) as usize];
            for (p, (wide, bright)) in points.iter().zip(&looks) {
                let Some(c) = f.project(*p, focal, w, h) else {
                    continue;
                };
                let reach = (3.5 * wide).ceil() as i64;
                for y in c[1] as i64 - reach..=c[1] as i64 + reach {
                    for x in c[0] as i64 - reach..=c[0] as i64 + reach {
                        if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) {
                            continue;
                        }
                        let (dx, dy) = (x as f64 + 0.5 - c[0], y as f64 + 0.5 - c[1]);
                        v[(y * i64::from(w) + x) as usize] +=
                            bright * (-(dx * dx + dy * dy) / (2.0 * wide * wide)).exp();
                    }
                }
            }
            v.iter()
                .map(|b| b.clamp(0.0, 255.0).round() as u8)
                .collect()
        })
        .collect();
    let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    let marks = track_features(&refs, w, h, &TrackOptions::default());
    assert!(marks.len() > 80, "{}", marks.len());
    let solve = solve_camera(&marks, &SolveOptions::new(w, h).focal(focal)).unwrap();
    assert_eq!(solve.frames.len(), 16);
    assert!(solve.error < 0.6, "{}", solve.error);
    let (place, turn) = against(&solve, &truth);
    assert!(place < 0.03 && turn < 0.4, "{place} {turn}");
    let placed = solve.points.iter().filter(|p| p.is_some()).count();
    assert!(placed * 2 > marks.len(), "{placed} of {}", marks.len());
}
