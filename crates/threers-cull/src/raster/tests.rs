//! The fill against brute force: every pixel of the target tested on its
//! own, in exact integers, by the top-left rule as Direct3D's documentation
//! words it and not as the rasteriser computes it.

use super::*;
use threers_math::Rng;

/// Twice the signed area of (a, b, q): which side of the line a-b the point
/// q is on.
fn side(a: &ScreenVertex, b: &ScreenVertex, q: (i64, i64)) -> i128 {
    (b.x - a.x) as i128 * (q.1 - a.y) as i128 - (b.y - a.y) as i128 * (q.0 - a.x) as i128
}

/// Whether the triangle owns the point, and the depth there.
///
/// "A top edge is an edge that is exactly horizontal, and the other edges
/// are below it. A left edge is an edge that is not exactly horizontal and
/// is on the left side of the triangle." A point on an edge is covered only
/// if the edge is one of those.
fn brute(t: &[ScreenVertex; 3], p: (i64, i64)) -> Option<f64> {
    let mut weights = [0.0f64; 3];
    for k in 0..3 {
        let (a, b, c) = (&t[k], &t[(k + 1) % 3], &t[(k + 2) % 3]);
        let (at_p, at_c) = (side(a, b, p), side(a, b, (c.x, c.y)));
        if at_c == 0 {
            return None;
        }
        if at_p == 0 {
            let top = a.y == b.y && c.y > a.y;
            // Not level, and the third corner lies to the right of where
            // the edge's line crosses that corner's height:
            //   a.x + (c.y - a.y)(b.x - a.x)/(b.y - a.y) < c.x
            let left = a.y != b.y && {
                let num = (c.y - a.y) as i128 * (b.x - a.x) as i128;
                let den = (b.y - a.y) as i128;
                let rhs = (c.x - a.x) as i128 * den;
                if den > 0 {
                    num < rhs
                } else {
                    num > rhs
                }
            };
            if !(top || left) {
                return None;
            }
        } else if (at_p > 0) != (at_c > 0) {
            return None;
        }
        // The weight of the corner opposite this edge.
        weights[(k + 2) % 3] = at_p as f64 / at_c as f64;
    }
    Some(weights[0] * t[0].z + weights[1] * t[1].z + weights[2] * t[2].z)
}

/// A coordinate that is often exactly on a pixel centre or boundary, where
/// the fill rule decides.
fn coordinate(rng: &mut Rng, pixels: u32) -> i64 {
    let span = pixels as i64 * SUB;
    match rng.below(4) {
        0 => rng.below(pixels as usize + 1) as i64 * SUB,
        1 => (rng.below(pixels as usize) as i64 * SUB + HALF).min(span),
        _ => rng.below(span as usize + 1) as i64,
    }
}

fn random_triangle(rng: &mut Rng, w: u32, h: u32) -> [ScreenVertex; 3] {
    std::array::from_fn(|_| ScreenVertex {
        x: coordinate(rng, w),
        y: coordinate(rng, h),
        z: rng.f32() as f64,
    })
}

#[test]
fn fill_matches_a_pixel_by_pixel_test_of_the_top_left_rule() {
    let mut rng = Rng::new(11);
    let (w, h) = (23, 14);
    let (mut covered, mut on_an_edge) = (0, 0);
    for _ in 0..4000 {
        let t = random_triangle(&mut rng, w, h);
        let mut target = DepthBuffer::new(w, h).unwrap();
        fill(&mut target, t);
        for y in 0..h {
            for x in 0..w {
                let p = (x as i64 * SUB + HALF, y as i64 * SUB + HALF);
                let got = target.get(x, y).unwrap();
                match brute(&t, p) {
                    Some(z) if z < 1.0 => {
                        covered += 1;
                        on_an_edge +=
                            usize::from((0..3).any(|k| side(&t[k], &t[(k + 1) % 3], p) == 0));
                        assert!(
                            (got as f64 - z).abs() < 1e-6,
                            "depth {got} for {z} at ({x}, {y}) of {t:?}"
                        );
                    }
                    Some(_) => {}
                    None => assert_eq!(got, 1.0, "({x}, {y}) is outside {t:?}"),
                }
            }
        }
    }
    // The cases the rule exists for did come up.
    assert!(
        covered > 50_000 && on_an_edge > 500,
        "{covered} covered, {on_an_edge} on an edge"
    );
}

#[test]
fn triangles_sharing_edges_cover_each_pixel_exactly_once() {
    let mut rng = Rng::new(12);
    let (w, h) = (31, 17);
    let (sw, sh) = (w as i64 * SUB, h as i64 * SUB);
    for _ in 0..300 {
        // A ring of points around the border of the screen, in order, and
        // a fan to them from a point inside: the fan tiles the whole screen.
        let mut ring = vec![(0, 0), (sw, 0), (sw, sh), (0, sh)];
        for _ in 0..rng.below(8) {
            ring.push(match rng.below(4) {
                0 => (coordinate(&mut rng, w), 0),
                1 => (sw, coordinate(&mut rng, h)),
                2 => (coordinate(&mut rng, w), sh),
                _ => (0, coordinate(&mut rng, h)),
            });
        }
        // Clockwise from the top-left corner along the border.
        let along = |&(x, y): &(i64, i64)| {
            if y == 0 {
                x
            } else if x == sw {
                sw + y
            } else if y == sh {
                sw + sh + (sw - x)
            } else {
                2 * sw + sh + (sh - y)
            }
        };
        ring.sort_by_key(along);
        let centre = (
            coordinate(&mut rng, w).clamp(1, sw - 1),
            coordinate(&mut rng, h).clamp(1, sh - 1),
        );
        let vertex = |(x, y): (i64, i64)| ScreenVertex { x, y, z: 0.5 };

        let mut count = vec![0u32; (w * h) as usize];
        for i in 0..ring.len() {
            let mut t = [
                vertex(centre),
                vertex(ring[i]),
                vertex(ring[(i + 1) % ring.len()]),
            ];
            // Either winding must give the same pixels.
            if rng.chance(0.5) {
                t.swap(1, 2);
            }
            let mut target = DepthBuffer::new(w, h).unwrap();
            fill(&mut target, t);
            for (n, d) in count.iter_mut().zip(target.as_slice()) {
                *n += u32::from(*d < 1.0);
            }
        }
        assert!(
            count.iter().all(|&n| n == 1),
            "a gap or an overlap: {count:?}"
        );
    }
}

#[test]
fn clipping_keeps_pieces_on_the_screen_and_drops_what_is_outside() {
    let mut rng = Rng::new(13);
    let (w, h) = (40u32, 30u32);
    let mut pieces = 0;
    for _ in 0..5000 {
        let triangle: [Clip; 3] = std::array::from_fn(|_| {
            [
                rng.range(-3.0, 3.0) as f64,
                rng.range(-3.0, 3.0) as f64,
                rng.range(-1.0, 3.0) as f64,
                rng.range(-1.0, 3.0) as f64,
            ]
        });
        clip_to_screen(triangle, w, h, |t| {
            pieces += 1;
            for v in t {
                assert!((0..=w as i64 * SUB).contains(&v.x) && (0..=h as i64 * SUB).contains(&v.y));
                assert!(v.z >= 0.0 && v.z.is_finite());
            }
        });
        // Wholly beyond one plane of the view volume: nothing to draw.
        let all = |f: fn(&Clip) -> bool| triangle.iter().all(f);
        if all(|v| v[2] < 0.0) || all(|v| v[0] > v[3]) || all(|v| v[1] < -v[3]) {
            let mut any = false;
            clip_to_screen(triangle, w, h, |_| any = true);
            assert!(!any);
        }
    }
    assert!(pieces > 1000);
    // Not finite: dropped, not drawn somewhere arbitrary.
    let mut any = false;
    clip_to_screen(
        [
            [f64::NAN, 0.0, 0.5, 1.0],
            [1.0, 0.0, 0.5, 1.0],
            [0.0, 1.0, 0.5, 1.0],
        ],
        w,
        h,
        |_| any = true,
    );
    assert!(!any);
}
