//! Level-of-detail selection: the size measure against a projection worked
//! point by point, and the hysteresis against a state machine that steps
//! one level at a time.

mod common;

use common::{m64, to_ndc};
use threers_cull::{LodCamera, LodChoice, LodError, LodTable};
use threers_math::{Matrix4, Rng, Sphere, Vector3};

/// The height in pixels of the sphere's outline: points all over its
/// surface pushed through the matrices, highest minus lowest.
fn measured_height(view_proj: &Matrix4, sphere: &Sphere, viewport_height: f32) -> f64 {
    let m = m64(view_proj);
    let n = 20_000;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..n {
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
        let (ring, turn) = ((1.0 - z * z).sqrt(), i as f64 * 2.399963229728653);
        let r = sphere.radius as f64;
        let p = [
            sphere.center.x as f64 + r * ring * turn.cos(),
            sphere.center.y as f64 + r * ring * turn.sin(),
            sphere.center.z as f64 + r * z,
        ];
        let y = to_ndc(&m, p)[1] * 0.5 * viewport_height as f64;
        lo = lo.min(y);
        hi = hi.max(y);
    }
    hi - lo
}

#[test]
fn screen_diameter_is_the_projected_outline() {
    let mut rng = Rng::new(41);
    let height = 1080.0;
    for i in 0..60 {
        let eye = Vector3::new(
            rng.range(-9.0, 9.0),
            rng.range(-9.0, 9.0),
            rng.range(-9.0, 9.0),
        );
        let centre = Vector3::new(
            rng.range(-9.0, 9.0),
            rng.range(-9.0, 9.0),
            rng.range(-9.0, 9.0),
        );
        let distance = eye.distance_to(centre);
        // Up to a sphere that nearly swallows the eye, where the shortcut
        // r/d is furthest off.
        let sphere = Sphere::new(centre, distance * rng.range(0.01, 0.6));
        // Looking straight at the sphere: the size is defined at the
        // centre of the view.
        let view = Matrix4::look_at(eye, centre, Vector3::UP);
        let projection = if i % 3 == 0 {
            let half = rng.range(1.0, 30.0);
            Matrix4::orthographic(-half * 1.5, half * 1.5, half, -half, 0.01, 100.0)
        } else {
            Matrix4::perspective(rng.range(0.3, 1.2), 1.5, 0.001, 100.0)
        };
        let camera = LodCamera::from_projection(&projection, eye, height);
        assert_eq!(camera.perspective, i % 3 != 0);
        let expected = measured_height(&projection.multiply(&view), &sphere, height);
        let got = camera.screen_diameter(&sphere) as f64;
        assert!(
            (got - expected).abs() <= 2e-3 * expected,
            "{got} for {expected}"
        );
    }

    let projection = Matrix4::perspective(1.0, 1.0, 0.1, 100.0);
    let camera = LodCamera::from_projection(&projection, Vector3::ZERO, 1000.0);
    // The eye inside the sphere, and on its surface.
    assert_eq!(
        camera.screen_diameter(&Sphere::new(Vector3::new(0.5, 0.0, 0.0), 1.0)),
        f32::INFINITY
    );
    assert_eq!(
        camera.screen_diameter(&Sphere::new(Vector3::new(1.0, 0.0, 0.0), 1.0)),
        f32::INFINITY
    );
    assert_eq!(camera.screen_diameter(&Sphere::empty()), 0.0);
    // Twice as far, half the size, once the sphere is small.
    let near = camera.screen_diameter(&Sphere::new(Vector3::new(0.0, 0.0, -50.0), 0.01));
    let far = camera.screen_diameter(&Sphere::new(Vector3::new(0.0, 0.0, -100.0), 0.01));
    assert!((near / far - 2.0).abs() < 1e-4);
}

/// The level by the definition, read off one threshold at a time.
fn plain_level(sizes: &[f32], size: f32) -> usize {
    let mut level = 0;
    for &s in sizes {
        if size < s {
            level += 1;
        }
    }
    level
}

/// Hysteresis as a machine that moves one level at a time: coarser while
/// the size is below the current level's lower threshold shrunk by h, finer
/// while it is at or above the upper one grown by h.
fn step_machine(sizes: &[f32], h: f32, mut level: usize, size: f32) -> usize {
    loop {
        if level < sizes.len() && size < sizes[level] * (1.0 - h) {
            level += 1;
        } else if level > 0 && size >= sizes[level - 1] * (1.0 + h) {
            level -= 1;
        } else {
            return level;
        }
    }
}

fn as_choice(band: usize, sizes: usize, culls: bool) -> LodChoice {
    if culls && band == sizes {
        LodChoice::Culled
    } else {
        LodChoice::Level(band as u32)
    }
}

#[test]
fn selection_follows_the_thresholds_and_the_hysteresis_machine() {
    let mut rng = Rng::new(42);
    for case in 0..200 {
        // Thresholds a factor apart, sometimes closer than the bands are
        // wide, so that bands overlap.
        let count = rng.below(6);
        let mut sizes = Vec::new();
        let mut s = rng.range(200.0, 800.0);
        for _ in 0..count {
            sizes.push(s);
            s *= rng.range(0.3, 0.95);
        }
        let h = if case % 4 == 0 {
            0.0
        } else {
            rng.range(0.0, 0.4)
        };
        let culls = count > 0 && case % 2 == 0;
        let mut table = LodTable::new(&sizes[..count - usize::from(culls)], h).unwrap();
        if culls {
            table = table.with_cull_below(sizes[count - 1]).unwrap();
        }
        assert_eq!(table.level_count() as usize, count - usize::from(culls) + 1);

        let mut level = plain_level(&sizes, 500.0);
        let mut size = 500.0f32;
        for _ in 0..400 {
            // A random walk in log size, with the odd jump.
            size *= if rng.chance(0.05) {
                rng.range(0.05, 20.0)
            } else {
                rng.range(0.85, 1.18)
            };
            size = size.clamp(0.01, 5000.0);
            assert_eq!(
                table.select(size, None),
                as_choice(plain_level(&sizes, size), count, culls),
                "plain selection of {size} from {sizes:?}"
            );
            let expected = step_machine(&sizes, h, level, size);
            let got = table.select(size, Some(as_choice(level, count, culls)));
            assert_eq!(
                got,
                as_choice(expected, count, culls),
                "{size} from level {level}, h {h}, {sizes:?}"
            );
            if h == 0.0 {
                assert_eq!(got, table.select(size, None), "no hysteresis, no memory");
            }
            level = expected;
        }
    }
}

#[test]
fn a_size_wobbling_inside_the_band_changes_nothing() {
    let table = LodTable::new(&[400.0, 100.0], 0.1)
        .unwrap()
        .with_cull_below(10.0)
        .unwrap();
    let mut rng = Rng::new(43);
    for (threshold, finer, coarser) in [
        (400.0, LodChoice::Level(0), LodChoice::Level(1)),
        (100.0, LodChoice::Level(1), LodChoice::Level(2)),
        (10.0, LodChoice::Level(2), LodChoice::Culled),
    ] {
        for start in [finer, coarser] {
            let mut choice = start;
            for _ in 0..500 {
                // Anywhere within 9.9% of the threshold.
                let size = threshold * rng.range(0.901, 1.099);
                choice = table.select(size, Some(choice));
                assert_eq!(choice, start, "flipped at {size}");
            }
        }
        // Without hysteresis the same wobble flips it constantly.
        let plain = LodTable::new(&[400.0, 100.0], 0.0)
            .unwrap()
            .with_cull_below(10.0)
            .unwrap();
        let mut flips = 0;
        let mut choice = finer;
        for _ in 0..500 {
            let next = plain.select(threshold * rng.range(0.901, 1.099), Some(choice));
            flips += usize::from(next != choice);
            choice = next;
        }
        assert!(flips > 100, "{flips} flips");

        // Shrinking, the switch comes at 90% of the threshold; growing
        // back, at 110%.
        assert_eq!(table.select(threshold * 0.9001, Some(finer)), finer);
        assert_eq!(table.select(threshold * 0.8999, Some(finer)), coarser);
        assert_eq!(table.select(threshold * 1.0999, Some(coarser)), coarser);
        assert_eq!(table.select(threshold * 1.1001, Some(coarser)), finer);
    }
    // Far past several thresholds at once, it goes all the way.
    assert_eq!(
        table.select(1.0, Some(LodChoice::Level(0))),
        LodChoice::Culled
    );
    assert_eq!(
        table.select(1e6, Some(LodChoice::Culled)),
        LodChoice::Level(0)
    );
    // A size that is not a number draws the finest level; a level the
    // table does not have counts as its coarsest.
    assert_eq!(table.select(f32::NAN, None), LodChoice::Level(0));
    assert_eq!(
        table.select(50.0, Some(LodChoice::Level(99))),
        LodChoice::Level(2)
    );
    assert_eq!(
        LodTable::new(&[], 0.5).unwrap().select(3.0, None),
        LodChoice::Level(0)
    );
}

#[test]
fn bad_tables_are_refused() {
    assert_eq!(
        LodTable::new(&[100.0, 100.0], 0.1),
        Err(LodError::NotDescending { index: 1 })
    );
    assert_eq!(
        LodTable::new(&[100.0, 200.0], 0.1),
        Err(LodError::NotDescending { index: 1 })
    );
    assert_eq!(
        LodTable::new(&[100.0, 0.0], 0.1),
        Err(LodError::BadSize {
            index: 1,
            size: 0.0
        })
    );
    assert!(matches!(
        LodTable::new(&[f32::NAN], 0.1),
        Err(LodError::BadSize { index: 0, .. })
    ));
    assert!(matches!(
        LodTable::new(&[f32::INFINITY], 0.1),
        Err(LodError::BadSize { index: 0, .. })
    ));
    assert_eq!(
        LodTable::new(&[100.0], 1.0),
        Err(LodError::BadHysteresis(1.0))
    );
    assert_eq!(
        LodTable::new(&[100.0], -0.1),
        Err(LodError::BadHysteresis(-0.1))
    );
    assert!(matches!(
        LodTable::new(&[100.0], f32::NAN),
        Err(LodError::BadHysteresis(_))
    ));
    let table = LodTable::new(&[100.0, 50.0], 0.1).unwrap();
    assert_eq!(
        table.clone().with_cull_below(50.0),
        Err(LodError::NotDescending { index: 2 })
    );
    assert_eq!(
        table.clone().with_cull_below(-1.0),
        Err(LodError::BadSize {
            index: 2,
            size: -1.0
        })
    );
    // Setting the cull size again replaces it.
    let twice = table
        .with_cull_below(5.0)
        .unwrap()
        .with_cull_below(20.0)
        .unwrap();
    assert_eq!(twice.level_count(), 3);
    assert_eq!(twice.select(10.0, None), LodChoice::Culled);
    assert_eq!(twice.select(30.0, None), LodChoice::Level(2));
}
