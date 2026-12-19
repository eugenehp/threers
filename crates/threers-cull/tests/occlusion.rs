//! Occlusion culling against ground truth.
//!
//! The truth is worked per pixel at full resolution, by casting a ray
//! through every pixel centre into the volume itself (see `common`): the
//! volume is visible if any pixel's ray meets it no farther than the depth
//! buffer holds there. The pyramid's test may call a hidden volume visible.
//! It must never call a visible one hidden.

mod common;

use common::{apply, m64, random_box, random_camera, to_ndc, truly_visible, Volume};
use threers_cull::{
    project_box, project_sphere, DepthBuffer, HzbPyramid, Projection, ScreenBounds,
};
use threers_math::{Box3, Matrix4, Rng, Sphere, Vector3};

fn test_visible(pyramid: &HzbPyramid, view_proj: &Matrix4, volume: &Volume) -> bool {
    match volume {
        Volume::Box(b) => pyramid.box_visible(view_proj, b),
        Volume::Sphere(s) => pyramid.sphere_visible(view_proj, s),
    }
}

/// A few occluders somewhere in front of a camera at the origin's
/// neighbourhood: boxes, and loose triangles.
fn draw_occluders(rng: &mut Rng, depth: &mut DepthBuffer, view_proj: &Matrix4, reach: f32) {
    for _ in 0..1 + rng.below(4) {
        if rng.chance(0.7) {
            // Mostly slabs: large in two directions.
            let mut b = random_box(rng, reach, reach);
            if rng.chance(0.5) {
                b.max.z = b.min.z + 0.2;
            }
            depth.rasterize_box(view_proj, &b);
        } else {
            let p = |rng: &mut Rng| {
                Vector3::new(
                    rng.range(-reach, reach),
                    rng.range(-reach, reach),
                    rng.range(-reach, reach),
                )
            };
            let (a, b, c) = (p(rng), p(rng), p(rng));
            depth.rasterize_triangle(view_proj, a, b, c);
        }
    }
}

fn random_volume(rng: &mut Rng, reach: f32) -> Volume {
    // Small things are the ones that can be hidden; a few large ones too.
    let largest = if rng.chance(0.8) { 0.15 * reach } else { reach };
    if rng.chance(0.5) {
        Volume::Box(random_box(rng, reach, largest))
    } else {
        let b = random_box(rng, reach, 0.0);
        Volume::Sphere(Sphere::new(b.min, rng.range(0.0, 0.5 * largest)))
    }
}

#[test]
fn never_hides_what_has_a_visible_pixel() {
    let mut rng = Rng::new(31);
    let sizes = [(64u32, 48u32), (96, 54), (61, 47), (33, 70)];
    let (mut volumes, mut hidden_in_truth, mut culled) = (0, 0, 0);
    for scene in 0..110 {
        let (w, h) = sizes[scene % sizes.len()];
        let reach = 10.0;
        let (_, view_proj) = random_camera(&mut rng, reach, w as f32 / h as f32);
        let mut depth = DepthBuffer::new(w, h).unwrap();
        draw_occluders(&mut rng, &mut depth, &view_proj, reach);
        // The pyramid from the full buffer, and from reduced ones.
        let pyramids: Vec<HzbPyramid> =
            (0..3).map(|base| HzbPyramid::build(&depth, base)).collect();

        for _ in 0..40 {
            let volume = random_volume(&mut rng, reach);
            let truth = truly_visible(&depth, &view_proj, &volume);
            volumes += 1;
            hidden_in_truth += usize::from(!truth);
            for (base, pyramid) in pyramids.iter().enumerate() {
                let test = test_visible(pyramid, &view_proj, &volume);
                assert!(
                    test || !truth,
                    "scene {scene}, base level {base}: {volume:?} has a visible pixel and was culled"
                );
                if base == 0 {
                    culled += usize::from(!test);
                }
            }
        }
    }
    // Thousands of volumes, a good share of them truly hidden, and the
    // test finds most of those: it is not conservative by never culling.
    assert!(volumes >= 4000, "{volumes} volumes");
    assert!(
        hidden_in_truth > volumes / 4,
        "{hidden_in_truth} of {volumes} hidden"
    );
    assert!(
        culled * 10 > hidden_in_truth * 8,
        "culled {culled} of {hidden_in_truth} hidden"
    );
}

#[test]
fn culls_what_is_behind_a_wall_and_keeps_what_is_not() {
    // The eye at the origin looking down -z; a wall 8 wide and 4 high, ten
    // units away. At distance d its shadow is d/10 times as large, so
    // positions are worked in "wall units": divided by d/10. The screen is
    // 9.7 of those to either side and 5.5 up and down, 13 pixels to a unit.
    let (w, h) = (256u32, 144u32);
    let projection = Matrix4::perspective(1.0, w as f32 / h as f32, 0.1, 200.0);
    let view = Matrix4::look_at(Vector3::ZERO, Vector3::new(0.0, 0.0, -1.0), Vector3::UP);
    let view_proj = projection.multiply(&view);
    let (half_x, half_y) = (4.0f32, 2.0f32);
    let wall = Box3::new(
        Vector3::new(-half_x, -half_y, -10.5),
        Vector3::new(half_x, half_y, -10.0),
    );
    let mut depth = DepthBuffer::new(w, h).unwrap();
    depth.rasterize_box(&view_proj, &wall);

    let mut rng = Rng::new(32);
    for base in 0..4 {
        let pyramid = HzbPyramid::build(&depth, base);
        assert_eq!(pyramid.base_level(), base);
        assert_eq!(pyramid.screen_size(), (w, h));
        let (mut behind, mut beside, mut before) = (0, 0, 0);
        for _ in 0..600 {
            let z = -rng.range(12.0, 60.0);
            let spread = -z / 10.0;
            // The radius in wall units: over a pixel, so it covers a
            // pixel's centre wherever it is.
            let r = rng.range(0.08, 0.3);
            // Half of them aimed at the wall, half anywhere.
            let (x, y) = if rng.chance(0.5) {
                (rng.range(-half_x, half_x), rng.range(-half_y, half_y))
            } else {
                (rng.range(-12.0, 12.0f32), rng.range(-7.0, 7.0f32))
            };
            let centre = Vector3::new(x * spread, y * spread, z);
            let sphere = Sphere::new(centre, r * spread);
            let cube = Box3::from_center_and_size(centre, Vector3::ONE * (2.0 * r * spread));
            // The test reads up to four texels that cover the volume's
            // rectangle, each as large as the rectangle or as a base texel
            // (2^base pixels of 0.076 units), whichever is more: the wall
            // must reach past the volume by that much to hide it.
            let margin = 1.2 * r + (0.08 * (1 << base) as f32).max(2.5 * r) + 0.1;
            if x.abs() < half_x - margin && y.abs() < half_y - margin {
                behind += 1;
                assert!(
                    !pyramid.sphere_visible(&view_proj, &sphere),
                    "{sphere:?} behind the wall"
                );
                assert!(
                    !pyramid.box_visible(&view_proj, &cube),
                    "{cube:?} behind the wall"
                );
            }
            // Clear of the wall's shadow and with its centre on the screen.
            let clear = x.abs() > half_x + 1.5 * r + 0.1 || y.abs() > half_y + 1.5 * r + 0.1;
            if clear && x.abs() < 9.0 && y.abs() < 5.0 {
                beside += 1;
                assert!(
                    pyramid.sphere_visible(&view_proj, &sphere),
                    "{sphere:?} beside the wall"
                );
                assert!(
                    pyramid.box_visible(&view_proj, &cube),
                    "{cube:?} beside the wall"
                );
            }
            // The same things between the eye and the wall are in plain view.
            if x.abs() < 9.0 && y.abs() < 5.0 {
                before += 1;
                let near = Sphere::new(Vector3::new(x * 0.5, y * 0.5, -5.0), r * 0.5);
                assert!(pyramid.sphere_visible(&view_proj, &near));
                assert!(pyramid.box_visible(&view_proj, &near.bounding_box()));
            }
        }
        assert!(
            behind > 40 && beside > 60 && before > 100,
            "{behind} {beside} {before}"
        );
    }

    // Behind the eye, through the near plane, off to the side, empty.
    let pyramid = HzbPyramid::build(&depth, 0);
    let unit = |at: Vector3| Box3::from_center_and_size(at, Vector3::ONE);
    assert!(!pyramid.box_visible(&view_proj, &unit(Vector3::new(0.0, 0.0, 5.0))));
    assert!(!pyramid.sphere_visible(&view_proj, &Sphere::new(Vector3::new(0.0, 0.0, 5.0), 0.5)));
    assert!(pyramid.box_visible(&view_proj, &unit(Vector3::ZERO)));
    assert!(pyramid.sphere_visible(&view_proj, &Sphere::new(Vector3::ZERO, 0.5)));
    assert!(!pyramid.box_visible(&view_proj, &unit(Vector3::new(500.0, 0.0, -20.0))));
    assert!(!pyramid.sphere_visible(
        &view_proj,
        &Sphere::new(Vector3::new(0.0, -500.0, -20.0), 0.5)
    ));
    assert!(!pyramid.box_visible(&view_proj, &Box3::empty()));
    assert!(!pyramid.sphere_visible(&view_proj, &Sphere::empty()));
    // Bounds that are not numbers are never culled.
    let nan = Box3::new(
        Vector3::new(f32::NAN, -1.0, -30.0),
        Vector3::new(1.0, 1.0, -29.0),
    );
    assert!(pyramid.box_visible(&view_proj, &nan));
    assert!(pyramid.sphere_visible(
        &view_proj,
        &Sphere::new(Vector3::new(0.0, f32::NAN, -30.0), 1.0)
    ));
    assert!(pyramid.sphere_visible(
        &view_proj,
        &Sphere::new(Vector3::new(0.0, 0.0, -30.0), f32::NAN)
    ));
}

#[test]
fn sees_through_a_slit_in_a_wall() {
    // Two slabs side by side with a gap a pixel or two wide between them,
    // and things behind the gap. Whatever lies across it is visible through
    // it, in the one column of pixels the gap leaves open — which the test
    // can only know if it reads every texel under the rectangle, the ones
    // in the middle included.
    let (w, h) = (128u32, 72u32);
    let projection = Matrix4::perspective(1.0, w as f32 / h as f32, 0.1, 200.0);
    let view = Matrix4::look_at(Vector3::ZERO, Vector3::new(0.0, 0.0, -1.0), Vector3::UP);
    let view_proj = projection.multiply(&view);
    // At the wall, ten units off, a pixel is 0.152 units wide.
    let pixel = 2.0 * 10.0 * 0.5f32.tan() * (w as f32 / h as f32) / w as f32;
    let mut rng = Rng::new(35);
    let (mut seen_through, mut hidden, mut culled) = (0, 0, 0);
    for _ in 0..60 {
        let gap_at = rng.range(-6.0, 6.0);
        // Over a pixel, so that a column of pixel centres falls in it.
        let gap = pixel * rng.range(1.2, 2.5);
        let mut depth = DepthBuffer::new(w, h).unwrap();
        for (from, to) in [(-30.0, gap_at), (gap_at + gap, 30.0)] {
            let slab = Box3::new(
                Vector3::new(from, -20.0, -10.01),
                Vector3::new(to, 20.0, -10.0),
            );
            depth.rasterize_box(&view_proj, &slab);
        }
        let open = depth.as_slice().iter().filter(|&&d| d == 1.0).count();
        assert!(open >= h as usize, "the gap left no column open");
        let pyramids: Vec<HzbPyramid> =
            (0..3).map(|base| HzbPyramid::build(&depth, base)).collect();

        for _ in 0..30 {
            // Twice as far as the wall, so the gap's line of sight is at
            // twice its x; wide enough to span several texels.
            let half = pixel * rng.range(1.0, 12.0);
            let x = 2.0 * (gap_at + 0.5 * gap) + rng.range(-1.5, 1.5) * half;
            let centre = Vector3::new(x, rng.range(-3.0, 3.0), -20.0);
            let volume = if rng.chance(0.5) {
                Volume::Box(Box3::from_center_and_size(
                    centre,
                    Vector3::new(2.0 * half, 1.0, 1.0),
                ))
            } else {
                Volume::Sphere(Sphere::new(centre, half))
            };
            let truth = truly_visible(&depth, &view_proj, &volume);
            seen_through += usize::from(truth);
            hidden += usize::from(!truth);
            for (base, pyramid) in pyramids.iter().enumerate() {
                let test = test_visible(pyramid, &view_proj, &volume);
                assert!(
                    test || !truth,
                    "base level {base}: {volume:?} shows through the gap and was culled"
                );
                culled += usize::from(!test && base == 0);
            }
        }
    }
    assert!(
        seen_through > 600 && hidden > 200,
        "{seen_through} seen, {hidden} hidden"
    );
    // Few of the hidden ones can be culled here — a rectangle that reaches
    // the gap reads the gap's depth — but the ones well to a side still are.
    assert!(culled > 10, "culled {culled} of {hidden} hidden");
}

#[test]
fn each_texel_is_the_farthest_depth_of_its_block_of_pixels() {
    let mut rng = Rng::new(33);
    for (w, h) in [(1u32, 1u32), (2, 1), (5, 3), (64, 64), (37, 91), (100, 7)] {
        let mut depth = DepthBuffer::new(w, h).unwrap();
        let (_, view_proj) = random_camera(&mut rng, 10.0, w as f32 / h as f32);
        for _ in 0..12 {
            depth.rasterize_box(&view_proj, &random_box(&mut rng, 10.0, 6.0));
        }
        for base in [0u32, 1, 2, 3, 40] {
            let pyramid = HzbPyramid::build(&depth, base);
            let base = pyramid.base_level();
            let count = pyramid.level_count();
            assert_eq!(pyramid.level(count), None);
            for index in 0..count {
                let shift = base + index;
                let (lw, lh, texels) = pyramid.level(index).unwrap();
                assert_eq!((lw, lh), (w.div_ceil(1 << shift), h.div_ceil(1 << shift)));
                assert_eq!(texels.len(), (lw * lh) as usize);
                for ty in 0..lh {
                    for tx in 0..lw {
                        let mut farthest = f32::NEG_INFINITY;
                        for y in (ty << shift)..((ty + 1) << shift).min(h) {
                            for x in (tx << shift)..((tx + 1) << shift).min(w) {
                                farthest = farthest.max(depth.get(x, y).unwrap());
                            }
                        }
                        assert_eq!(texels[(ty * lw + tx) as usize], farthest);
                    }
                }
            }
            // The last level is always the whole screen in one texel.
            assert_eq!(pyramid.level(count - 1).map(|l| (l.0, l.1)), Some((1, 1)));
        }
    }
}

fn bounded(p: Projection) -> Option<ScreenBounds> {
    match p {
        Projection::Bounded(b) => Some(b),
        _ => None,
    }
}

/// Asserts the bounds contain a point given in normalised device
/// coordinates, and returns it in pixels.
fn assert_contains(b: &ScreenBounds, ndc: [f64; 3], screen: (f32, f32)) -> [f64; 2] {
    let px = (ndc[0] * 0.5 + 0.5) * screen.0 as f64;
    let py = (0.5 - ndc[1] * 0.5) * screen.1 as f64;
    assert!(
        b.min[0] as f64 <= px
            && px <= b.max[0] as f64
            && b.min[1] as f64 <= py
            && py <= b.max[1] as f64,
        "({px}, {py}) outside {b:?}"
    );
    assert!(
        b.min_depth as f64 <= ndc[2],
        "depth {} nearer than {}",
        ndc[2],
        b.min_depth
    );
    [px, py]
}

#[test]
fn projected_bounds_contain_the_volume_and_are_tight() {
    let mut rng = Rng::new(34);
    let screen = (640.0f32, 360.0f32);
    let (mut boxes, mut spheres) = (0, 0);
    for _ in 0..3000 {
        let reach = 50.0;
        let (_, view_proj) = random_camera(&mut rng, reach, screen.0 / screen.1);
        let m = m64(&view_proj);

        // A box: its projection is the hull of its corners, so the exact
        // bounds are the extremes over the eight corners in doubles.
        let b = random_box(&mut rng, reach, 8.0);
        if let Some(bounds) = bounded(project_box(&view_proj, &b, screen)) {
            boxes += 1;
            let (mut lo, mut hi, mut nearest) =
                ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2], f64::INFINITY);
            for i in 0..8 {
                let p = [
                    if i & 1 != 0 { b.max.x } else { b.min.x } as f64,
                    if i & 2 != 0 { b.max.y } else { b.min.y } as f64,
                    if i & 4 != 0 { b.max.z } else { b.min.z } as f64,
                ];
                let ndc = to_ndc(&m, p);
                let px = assert_contains(&bounds, ndc, screen);
                for k in 0..2 {
                    lo[k] = lo[k].min(px[k]);
                    hi[k] = hi[k].max(px[k]);
                }
                nearest = nearest.min(ndc[2]);
            }
            // Tight: within a hundredth of a pixel, or a 10000th part of
            // a far-off coordinate; and depth to a few parts in a million.
            for k in 0..2 {
                let slack = 0.01 + 1e-4 * lo[k].abs().max(hi[k].abs());
                assert!(
                    lo[k] - bounds.min[k] as f64 <= slack && bounds.max[k] as f64 - hi[k] <= slack
                );
            }
            // The depth is nearer than the truth by no more than the
            // rounding it allows for: a millionth of the magnitudes summed.
            let magnitude = (0..8)
                .map(|i| {
                    let p = [
                        if i & 1 != 0 { b.max.x } else { b.min.x } as f64,
                        if i & 2 != 0 { b.max.y } else { b.min.y } as f64,
                        if i & 4 != 0 { b.max.z } else { b.min.z } as f64,
                    ];
                    let sum = |r: usize| {
                        (0..3).map(|k| (m[r + 4 * k] * p[k]).abs()).sum::<f64>() + m[r + 12].abs()
                    };
                    (sum(2) + sum(3)) / apply(&m, [p[0], p[1], p[2], 1.0])[3] + 1.0
                })
                .fold(0.0, f64::max);
            assert!(
                nearest - bounds.min_depth as f64 <= 1e-6 * magnitude,
                "{nearest} vs {} with magnitude {magnitude}",
                bounds.min_depth
            );
        }

        // A sphere: sampled densely over its surface.
        let centre = random_box(&mut rng, reach, 0.0).min;
        let sphere = Sphere::new(centre, rng.range(0.01, 6.0));
        if let Some(bounds) = bounded(project_sphere(&view_proj, &sphere, screen)) {
            spheres += 1;
            let (mut lo, mut hi, mut nearest) =
                ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2], f64::INFINITY);
            let mut farthest = f64::NEG_INFINITY;
            let n = 4000;
            for i in 0..n {
                // A Fibonacci spiral: even coverage of the sphere.
                let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
                let (ring, turn) = ((1.0 - z * z).sqrt(), i as f64 * 2.399963229728653);
                let p = [
                    centre.x as f64 + sphere.radius as f64 * ring * turn.cos(),
                    centre.y as f64 + sphere.radius as f64 * ring * turn.sin(),
                    centre.z as f64 + sphere.radius as f64 * z,
                ];
                let c = apply(&m, [p[0], p[1], p[2], 1.0]);
                assert!(
                    c[3] > 0.0 && c[2] >= -1e-9,
                    "a bounded sphere crosses the near plane"
                );
                let ndc = to_ndc(&m, p);
                let px = assert_contains(&bounds, ndc, screen);
                for k in 0..2 {
                    lo[k] = lo[k].min(px[k]);
                    hi[k] = hi[k].max(px[k]);
                }
                nearest = nearest.min(ndc[2]);
                farthest = farthest.max(ndc[2]);
            }
            assert!(
                nearest - bounds.min_depth as f64 <= 0.03 * (farthest - nearest) + 1e-4,
                "nearest depth {nearest} of {nearest}..{farthest} bounded by {}",
                bounds.min_depth
            );
            // The samples stop short of the true extremes by about 1/n of
            // the size, so tightness is judged to 3% of it.
            for k in 0..2 {
                let size = hi[k] - lo[k];
                let slack = 0.03 * size + 0.01 + 1e-4 * lo[k].abs().max(hi[k].abs());
                assert!(
                    lo[k] - bounds.min[k] as f64 <= slack && bounds.max[k] as f64 - hi[k] <= slack,
                    "axis {k}: sampled {}..{} bounded {}..{}",
                    lo[k],
                    hi[k],
                    bounds.min[k],
                    bounds.max[k]
                );
            }
        }
        // Whatever the answer, a volume with a corner or a point before
        // the near plane is never called bounded.
        let near_crossing = Box3::new(b.min, b.max);
        if (0..8).any(|i| {
            let p = [
                if i & 1 != 0 {
                    near_crossing.max.x
                } else {
                    near_crossing.min.x
                } as f64,
                if i & 2 != 0 {
                    near_crossing.max.y
                } else {
                    near_crossing.min.y
                } as f64,
                if i & 4 != 0 {
                    near_crossing.max.z
                } else {
                    near_crossing.min.z
                } as f64,
            ];
            apply(&m, [p[0], p[1], p[2], 1.0])[2] < -1e-3
        }) {
            assert!(bounded(project_box(&view_proj, &b, screen)).is_none());
        }
    }
    assert!(
        boxes > 300 && spheres > 300,
        "{boxes} boxes, {spheres} spheres"
    );
}
