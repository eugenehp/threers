//! The image solvers against what their equations say must hold.

use super::image_solvers::*;
use super::NodeTree;
use crate::compositing::Plate;

fn grid(n: usize, f: impl Fn(usize, usize) -> [f32; 4]) -> Plate {
    let mut p = Plate::new(n as u32, n as u32);
    for (i, px) in p.rgba.chunks_mut(4).enumerate() {
        px.copy_from_slice(&f(i % n, i / n));
    }
    p
}

fn ch(p: &Plate, c: usize) -> Vec<f32> {
    p.rgba.chunks(4).map(|px| px[c]).collect()
}

/// The plate moved `dx` right and `dy` down, wrapping.
fn shifted(p: &Plate, dx: usize, dy: usize) -> Plate {
    let n = p.width as usize;
    let src = p.clone();
    grid(n, |x, y| {
        let k = (((y + n - dy) % n) * n + (x + n - dx) % n) * 4;
        [
            src.rgba[k],
            src.rgba[k + 1],
            src.rgba[k + 2],
            src.rgba[k + 3],
        ]
    })
}

fn worst(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

#[test]
fn turing_patterns_grow_from_seeds_and_only_from_seeds() {
    let (feed, kill) = turing_preset("Coral").unwrap();
    // Nothing of the second chemical: nothing ever happens.
    let bare = grid(32, |_, _| [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(reaction_diffusion(&bare, feed, kill, 1.0, 200), bare);
    // A seed grows into a pattern: some of the image taken, not all.
    let seed = turing_seed(64, 12, 3);
    assert!(ch(&seed, 1).iter().filter(|b| **b == 1.0).count() >= 12 * 4);
    let grown = reaction_diffusion(&seed, feed, kill, 1.0, 3000);
    let b = ch(&grown, 1);
    assert!(grown.rgba.iter().all(|x| (0.0..=1.0).contains(x)));
    let taken = b.iter().filter(|x| **x > 0.15).count() as f32 / b.len() as f32;
    assert!(taken > 0.1 && taken < 0.8, "{taken}");
    // It spread well beyond where it was sown.
    let sown = ch(&seed, 1).iter().filter(|x| **x > 0.15).count() as f32 / b.len() as f32;
    assert!(taken > 3.0 * sown, "{sown} -> {taken}");
    // Steps add up.
    let half = reaction_diffusion(&seed, feed, kill, 1.0, 100);
    assert_eq!(
        reaction_diffusion(&half, feed, kill, 1.0, 100),
        reaction_diffusion(&seed, feed, kill, 1.0, 200)
    );
    // The image is a tile: the seed moved round the edge grows the same
    // pattern, moved.
    let moved = reaction_diffusion(&shifted(&seed, 50, 17), feed, kill, 1.0, 300);
    assert_eq!(
        moved,
        shifted(&reaction_diffusion(&seed, feed, kill, 1.0, 300), 50, 17)
    );
    // Other rates, other patterns.
    let (f2, k2) = turing_preset("Maze").unwrap();
    assert!(worst(&ch(&reaction_diffusion(&seed, f2, k2, 1.0, 3000), 1), &b) > 0.1);
    assert!(turing_preset("Plaid").is_none());
    for name in ["Coral", "Spots", "Maze", "Mitosis", "Stripes", "Waves"] {
        assert!(turing_preset(name).is_some());
    }
}

#[test]
fn ripples_spread_at_their_speed_and_keep_their_water() {
    let n = 96;
    let still = grid(n, |_, _| [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(ripple(&still, None, 0.5, 0.0, 50), still);
    let drop = grid(n, |x, y| [((x, y) == (48, 48)) as u8 as f32, 0.0, 0.0, 1.0]);
    let after = ripple(&drop, None, 0.5, 0.0, 40);
    let h = ch(&after, 0);
    // No water made or lost.
    assert!(
        (h.iter().sum::<f32>() - 1.0).abs() < 1e-3,
        "{}",
        h.iter().sum::<f32>()
    );
    // Nothing further than a cell a step, by the stencil; the front itself
    // at half a cell a step.
    let mut reach = 0.0f32;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = ((x as i32 - 48).abs(), (y as i32 - 48).abs());
            let v = h[y * n + x];
            if dx + dy > 40 {
                assert_eq!(v, 0.0, "at {x},{y}");
            }
            if v.abs() > 1e-3 {
                reach = reach.max(((dx * dx + dy * dy) as f32).sqrt());
            }
        }
    }
    assert!(
        reach > 16.0 && reach < 26.0,
        "front at {reach}, expected near 20"
    );
    // The same in every direction the grid has.
    for (x, y) in [(10, 3), (7, 7), (0, 15)] {
        let at = |dx: i32, dy: i32| h[((48 + dy) as usize) * n + (48 + dx) as usize];
        let v = at(x, y);
        for w in [at(-x, y), at(x, -y), at(y, x), at(-y, -x)] {
            assert!((v - w).abs() < 1e-6);
        }
    }
    // Damped, it dies away; steps add up; drops keep falling.
    let energy = |p: &Plate| {
        p.rgba
            .chunks(4)
            .map(|px| px[0] * px[0] + px[1] * px[1])
            .sum::<f32>()
    };
    let damped = ripple(&drop, None, 0.5, 0.05, 40);
    assert!(
        energy(&damped) < 0.25 * energy(&after),
        "{} vs {}",
        energy(&damped),
        energy(&after)
    );
    assert_eq!(
        ripple(&ripple(&drop, None, 0.5, 0.0, 15), None, 0.5, 0.0, 25),
        after
    );
    let rain = ripple(&still, Some(&drop), 0.5, 0.0, 10);
    assert!((ch(&rain, 0).iter().sum::<f32>() - 10.0).abs() < 1e-3);
    // Too fast a wave would blow up: it is held to what is stable.
    let fast = ripple(&drop, None, 50.0, 0.0, 400);
    assert!(fast.rgba.iter().all(|x| x.abs() < 10.0));
}

fn blob(n: usize) -> Plate {
    grid(n, |x, y| {
        let d = ((x as f32 - 10.0).powi(2) + (y as f32 - 20.0).powi(2)).sqrt();
        let v = (1.0 - d / 6.0).max(0.0);
        [v, v * 0.5, 0.0, v]
    })
}

#[test]
fn a_fluid_carries_its_dye() {
    let n = 32;
    let dt = 0.1;
    let s = FluidSettings {
        dt,
        ..Default::default()
    };
    let dye = blob(n);
    // Still water keeps its ink where it is.
    let rest = grid(n, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let (same, still) = fluid(&dye, &rest, None, &s, 5);
    assert_eq!(same, dye);
    assert_eq!(ch(&still, 0), vec![0.0; n * n]);
    // A steady flow of four cells a step to the right moves it just that.
    let px = 1.0 / (dt * n as f32);
    let right = grid(n, |_, _| [4.0 * px, 0.0, 0.0, 1.0]);
    let (moved, flow) = fluid(&dye, &right, None, &s, 3);
    assert!(worst(&moved.rgba, &shifted(&dye, 12, 0).rgba) < 1e-5);
    assert!(worst(&ch(&flow, 0), &vec![4.0 * px; n * n]) < 1e-5);
    // Green is up: the image's rows run down.
    let up = grid(n, |_, _| [0.0, 2.0 * px, 0.0, 1.0]);
    let (risen, _) = fluid(&dye, &up, None, &s, 1);
    assert!(worst(&risen.rgba, &shifted(&dye, 0, n - 2).rgba) < 1e-5);
    // Half a cell is between two.
    let slow = grid(n, |_, _| [0.5 * px, 0.0, 0.0, 1.0]);
    let (between, _) = fluid(&dye, &slow, None, &s, 1);
    let mean: Vec<f32> = (dye.rgba.iter().zip(&shifted(&dye, 1, 0).rgba))
        .map(|(a, b)| (a + b) * 0.5)
        .collect();
    assert!(worst(&between.rgba, &mean) < 1e-5);
    // Carried, not made: the ink there is stays as much.
    let total = |p: &Plate| ch(p, 0).iter().sum::<f32>();
    assert!((total(&moved) - total(&dye)).abs() < 1e-3);
    // Unless it is told to fade.
    let fading = FluidSettings {
        dt,
        fade: 0.5,
        ..Default::default()
    };
    let (faded, _) = fluid(&dye, &rest, None, &fading, 10);
    assert!((total(&faded) / total(&dye) - 0.5).abs() < 1e-4);
    // A push speeds it up; drag slows it down.
    let push = grid(n, |_, _| [2.0, 0.0, 0.0, 1.0]);
    let (_, pushed) = fluid(&dye, &rest, Some(&push), &s, 5);
    assert!(worst(&ch(&pushed, 0), &vec![1.0; n * n]) < 1e-4);
    let dragging = FluidSettings {
        dt,
        drag: 0.75,
        ..Default::default()
    };
    let (_, slowed) = fluid(&dye, &right, None, &dragging, 10);
    assert!(worst(&ch(&slowed, 0), &vec![px; n * n]) < 1e-4);
    // Sizes that do not match change nothing.
    let small = grid(8, |_, _| [0.0; 4]);
    assert_eq!(fluid(&dye, &small, None, &s, 3).0, dye);
}

#[test]
fn a_fluid_neither_gathers_nor_spreads() {
    let n = 32;
    let tau = std::f32::consts::TAU;
    // So short a step that nothing is carried: only the pressure acts.
    let s = FluidSettings {
        dt: 1e-6,
        iterations: 400,
        ..Default::default()
    };
    let dye = blob(n);
    // A flow that pours out of one line and into another.
    let pouring = grid(n, |x, y| {
        let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
        [
            (tau * u).sin() + 0.3 * (tau * 2.0 * v).cos(),
            0.5 * (tau * v).sin(),
            0.0,
            1.0,
        ]
    });
    let before = max_divergence(&pouring);
    let (_, held) = fluid(&dye, &pouring, None, &s, 1);
    let after = max_divergence(&held);
    assert!(before > 1.0 && after < 1e-3 * before, "{before} -> {after}");
    // What was left of it is the part that went round: the shear in x.
    let want: Vec<f32> = (0..n * n)
        .map(|i| 0.3 * (tau * 2.0 * (i / n) as f32 / n as f32).cos())
        .collect();
    assert!(
        worst(&ch(&held, 0), &want) < 1e-3,
        "{}",
        worst(&ch(&held, 0), &want)
    );
    assert!(ch(&held, 1).iter().all(|v| v.abs() < 1e-3));
    // A flow that already keeps its volume is left as it is — at any step:
    // a shear carries itself along itself.
    let shear = grid(n, |_, y| {
        [0.2 * (tau * y as f32 / n as f32).sin(), 0.0, 0.0, 1.0]
    });
    assert_eq!(max_divergence(&shear), 0.0);
    let (_, kept) = fluid(
        &dye,
        &shear,
        None,
        &FluidSettings {
            dt: 0.1,
            ..Default::default()
        },
        8,
    );
    assert!(worst(&kept.rgba, &shear.rgba) < 1e-5);
    // Fewer rounds of the solve hold it less well.
    let rough = FluidSettings {
        dt: 1e-6,
        iterations: 4,
        ..Default::default()
    };
    assert!(max_divergence(&fluid(&dye, &pouring, None, &rough, 1).1) > 10.0 * after);
}

#[test]
fn swirl_is_kept_when_asked_for() {
    // Two rows of eddies turning against each other, left to run: with
    // vorticity put back they turn faster at the end than without.
    let n = 48;
    let tau = std::f32::consts::TAU;
    let eddies = grid(n, |x, y| {
        // v up, as the velocity's green is.
        let (u, v) = (x as f32 / n as f32, 1.0 - y as f32 / n as f32);
        [
            0.3 * (tau * 2.0 * u).sin() * (tau * 2.0 * v).cos(),
            -0.3 * (tau * 2.0 * u).cos() * (tau * 2.0 * v).sin(),
            0.0,
            1.0,
        ]
    });
    assert!(max_divergence(&eddies) < 0.05);
    let dye = blob(n);
    let energy = |p: &Plate| {
        p.rgba
            .chunks(4)
            .map(|px| px[0] * px[0] + px[1] * px[1])
            .sum::<f32>()
    };
    let run = |vorticity: f32| {
        let s = FluidSettings {
            dt: 0.02,
            vorticity,
            ..Default::default()
        };
        fluid(&dye, &eddies, None, &s, 60).1
    };
    let (plain, kept) = (run(0.0), run(0.5));
    assert!(kept.rgba.iter().all(|x| x.is_finite()));
    // The solver alone only ever loses motion.
    assert!(energy(&plain) < energy(&eddies));
    assert!(
        energy(&kept) > 1.02 * energy(&plain),
        "{} vs {}",
        energy(&kept),
        energy(&plain)
    );
    assert!(max_divergence(&kept) < 0.5);
}

#[test]
fn strata_and_clip_reshape_heights_in_order() {
    let n = 64;
    let ramp = grid(n, |x, y| {
        let v = (y * n + x) as f32 / (n * n - 1) as f32;
        [v, v, v, 1.0]
    });
    assert!(worst(&strata(&ramp, 4, 0.0).rgba, &ramp.rgba) < 1e-6);
    let beds = strata(&ramp, 4, 0.8);
    let (h, was) = (ch(&beds, 0), ch(&ramp, 0));
    // Higher stays higher; nothing leaves its bed; the beds' own floors
    // stay put.
    assert!(h.windows(2).all(|w| w[1] >= w[0] - 1e-6));
    for (a, b) in h.iter().zip(&was) {
        assert!(
            (a * 4.0).floor() == (b * 4.0).floor()
                || (a - b).abs() < 1e-5
                || *a == (b * 4.0).ceil() / 4.0,
            "{b} -> {a}"
        );
        assert!(a >= b);
    }
    // A cliff at the foot of each bed and a shelf at its top.
    let at = |v: f32| strata(&grid(1, |_, _| [v, v, v, 1.0]), 4, 0.8).rgba[0];
    assert!(
        (at(0.26) - at(0.25)) > 3.0 * 0.01,
        "{}",
        at(0.26) - at(0.25)
    );
    assert!(
        (at(0.49) - at(0.48)) < 0.3 * 0.01,
        "{}",
        at(0.49) - at(0.48)
    );
    assert!((at(0.5) - 0.5).abs() < 1e-6 && (at(0.75) - 0.75).abs() < 1e-6);

    let cut = ch(&clip(&ramp, 0.25, 0.75, 0.0), 0);
    for (a, b) in cut.iter().zip(&was) {
        assert_eq!(*a, b.clamp(0.25, 0.75));
    }
    // Softened, it still keeps between the two, in order, and is untouched
    // well inside them.
    let soft = ch(&clip(&ramp, 0.25, 0.75, 0.1), 0);
    assert!(soft.iter().all(|x| (0.25..=0.75).contains(x)));
    assert!(soft.windows(2).all(|w| w[1] >= w[0] - 1e-6));
    for (a, b) in soft.iter().zip(&was) {
        if (0.36..=0.64).contains(b) {
            assert!((a - b).abs() < 1e-6);
        }
    }
    // Rounded, not creased: just inside an end it has already left the
    // straight line.
    let k = was.iter().position(|b| *b > 0.28).unwrap();
    assert!(soft[k] > was[k] + 1e-3);
    // The ends the other way round are the same ends.
    assert_eq!(clip(&ramp, 0.75, 0.25, 0.0), clip(&ramp, 0.25, 0.75, 0.0));
}

fn ids(p: &Plate) -> Vec<i32> {
    let mut v: Vec<i32> = ch(p, 0)
        .iter()
        .map(|x| (x * 10_000.0).round() as i32)
        .filter(|x| *x != 0)
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[test]
fn a_weave_goes_over_and_under() {
    let (n, warp, weft) = (120usize, 6u32, 4u32);
    let c = weave(n as u32, warp, weft, 0.2);
    assert_eq!(ids(&c.id).len(), (warp + weft) as usize);
    let (h, id) = (ch(&c.height, 0), ch(&c.id, 0));
    assert!(h.iter().all(|x| (0.0..=1.0).contains(x)));
    // At each crossing the thread on top is the warp, then the weft, turn
    // about — and it stands high there.
    for j in 0..weft as usize {
        for i in 0..warp as usize {
            let (x, y) = (i * 20 + 10, n - 1 - (j * 30 + 15));
            let is_warp = id[y * n + x] <= warp as f32 / (warp + weft) as f32 + 1e-6;
            assert_eq!(is_warp, (i + j) % 2 == 0, "crossing {i},{j}");
            assert!(h[y * n + x] > 0.9);
        }
    }
    // Gaps between threads, where four corners meet.
    assert_eq!((h[0], id[0]), (0.0, 0.0));
    let open = h.iter().filter(|x| **x == 0.0).count();
    assert!(open > 0 && open < n * n / 10, "{open}");
    assert_eq!(
        ch(&weave(n as u32, warp, weft, 0.0).height, 0)
            .iter()
            .filter(|x| **x == 0.0)
            .count(),
        0
    );
    // It repeats every two threads each way, so it tiles.
    assert!(worst(&c.height.rgba, &shifted(&c.height, 40, 0).rgba) < 1e-5);
    assert!(worst(&c.height.rgba, &shifted(&c.height, 0, 60).rgba) < 1e-5);
    // Along a warp thread the first UV runs up the image; across it the
    // second runs from one side to the other.
    let uv = |x: usize, y: usize| (c.uv.rgba[(y * n + x) * 4], c.uv.rgba[(y * n + x) * 4 + 1]);
    let (low, high) = (uv(10, n - 1 - 15), uv(10, n - 1 - 75));
    assert!(
        high.0 > low.0 + 0.4 && (low.1 - 0.5).abs() < 0.03,
        "{low:?} {high:?}"
    );
    assert!(uv(6, n - 1 - 15).1 < 0.35 && uv(14, n - 1 - 15).1 > 0.65);
}

#[test]
fn a_knit_is_rows_of_stitches() {
    let (n, columns, rows) = (120usize, 6u32, 5u32);
    let c = knit(n as u32, columns, rows, 0.22);
    assert_eq!(ids(&c.id).len(), (columns * rows) as usize);
    let h = ch(&c.height, 0);
    assert!(h.iter().all(|x| (0.0..=1.0).contains(x)));
    let covered = h.iter().filter(|x| **x > 0.0).count() as f32 / h.len() as f32;
    assert!(covered > 0.5 && covered < 1.0, "{covered}");
    // One stitch after another, each way.
    assert!(worst(&c.height.rgba, &shifted(&c.height, 20, 0).rgba) < 1e-5);
    assert!(worst(&c.height.rgba, &shifted(&c.height, 0, 24).rgba) < 1e-5);
    // A stitch is a V: the same left and right.
    for y in 0..n {
        for x in 0..20 {
            assert!((h[y * n + x] - h[y * n + 19 - x]).abs() < 1e-5);
        }
    }
    // The two strands meet at the middle of its foot and part at its top.
    let at = |h: &[f32], u: f32, v: f32| h[(n - 1 - (v * 24.0) as usize) * n + (u * 20.0) as usize];
    assert!(at(&h, 0.5, 0.05) > 0.5);
    // Thinner strands cover less, and show the gap inside the V.
    let thin = ch(&knit(n as u32, columns, rows, 0.1).height, 0);
    assert!(at(&thin, 0.5, 0.5) == 0.0 && at(&thin, 0.25, 0.5) > 0.5);
    assert!((thin.iter().filter(|x| **x > 0.0).count() as f32) < 0.8 * covered * h.len() as f32);
}

/// The red of an image output of a tree at five places across it: the
/// nodes given, with `image` (a link) sampled on a row of points.
fn probe(nodes: &str, image: &str) -> Result<Vec<f32>, String> {
    let src = format!(
        r#"{{"nodes": [{nodes},
        {{"id": "row", "type": "MeshLine", "inputs": {{"Count": 5, "Start Location": [0.1, 0.3, 0], "Offset": [0.2, 0.1, 0]}}}},
        {{"id": "at", "type": "Position"}},
        {{"id": "read", "type": "ImageTexture", "inputs": {{"Image": {image}, "Vector": {{"node": "at"}}}}}},
        {{"id": "keep", "type": "StoreNamedAttribute", "inputs": {{"Geometry": {{"node": "row"}}, "Name": "c", "Value": {{"node": "read"}}}}}}
        ], "output": {{"node": "keep"}}}}"#
    );
    let g = NodeTree::from_json(&src)?.evaluate()?;
    let m = g.mesh.ok_or("no mesh")?;
    let c = m.point_attributes.get("c").ok_or("no attribute")?;
    Ok((0..5).map(|k| c.get(k).as_color()[0]).collect())
}

fn read(p: &Plate) -> Vec<f32> {
    (0..5)
        .map(|k| super::image::sample(p, 0.1 + 0.2 * k as f32, 0.3 + 0.1 * k as f32)[0])
        .collect()
}

#[test]
fn the_solvers_are_nodes() {
    // A pattern grown in one node is the one the function grows.
    let node = r#"{"id": "t", "type": "TuringPattern", "inputs": {"Resolution": 48, "Seeds": 6, "Seed": 2, "Pattern": "Maze", "Steps": 400}}"#;
    let (feed, kill) = turing_preset("Maze").unwrap();
    let want = reaction_diffusion(&turing_seed(48, 6, 2), feed, kill, 1.0, 400);
    assert_eq!(
        probe(node, r#"{"node": "t", "socket": "Image"}"#).unwrap(),
        read(&want)
    );
    let b = probe(node, r#"{"node": "t", "socket": "Pattern"}"#).unwrap();
    let mut green = want.clone();
    green.rgba.chunks_mut(4).for_each(|px| px[0] = px[1]);
    assert_eq!(b, read(&green));
    // Cloth feeds the filters, by any of its three images; a fluid runs on
    // what other nodes make.
    let nodes = r#"{"id": "cloth", "type": "Weave", "inputs": {"Resolution": 64, "Warp": 4, "Weft": 4}},
        {"id": "beds", "type": "Strata", "inputs": {"Height": {"node": "cloth", "socket": "Height"}, "Layers": 3, "Sharpness": 1}},
        {"id": "cut", "type": "ClipHeight", "inputs": {"Height": {"node": "beds"}, "Low": 0.2, "High": 0.6}},
        {"id": "flow", "type": "FluidSolver", "inputs": {"Dye": {"node": "cut"}, "Velocity": {"node": "cloth", "socket": "UV"}, "Steps": 3, "Delta Time": 0.05}}"#;
    let cloth = weave(64, 4, 4, 0.1);
    let cut = clip(&strata(&cloth.height, 3, 1.0), 0.2, 0.6, 0.0);
    assert_eq!(probe(nodes, r#"{"node": "cut"}"#).unwrap(), read(&cut));
    let s = FluidSettings {
        dt: 0.05,
        ..Default::default()
    };
    let (dye, velocity) = fluid(&cut, &cloth.uv, None, &s, 3);
    assert_eq!(
        probe(nodes, r#"{"node": "flow", "socket": "Dye"}"#).unwrap(),
        read(&dye)
    );
    assert_eq!(
        probe(nodes, r#"{"node": "flow", "socket": "Velocity"}"#).unwrap(),
        read(&velocity)
    );
    assert_ne!(read(&dye), read(&cut));
    assert_eq!(
        probe(
            r#"{"id": "k", "type": "Knit", "inputs": {"Resolution": 60, "Columns": 3, "Rows": 3}}"#,
            r#"{"node": "k", "socket": "ID"}"#
        )
        .unwrap(),
        read(&knit(60, 3, 3, 0.2).id)
    );
    // A wrong name is an error; a solver with nothing to solve says so.
    for bad in [
        r#"{"id": "n", "type": "TuringPattern", "inputs": {"Pattern": "Plaid"}}"#,
        r#"{"id": "n", "type": "FluidSolver", "inputs": {}}"#,
        r#"{"id": "n", "type": "ClipHeight", "inputs": {}}"#,
    ] {
        assert!(probe(bad, r#"{"node": "n"}"#).is_err(), "{bad}");
    }
}

#[test]
fn a_simulation_zone_runs_a_solver_over_time() {
    // Rain on a pond, a step a frame: the zone keeps the water.
    let src = r#"{
  "groups": {"Pond": {"nodes": [
    {"id": "drop", "type": "ImageShape", "inputs": {"Resolution": 32, "Shape": "Disc", "Size": 0.1}},
    {"id": "wave", "type": "RippleSolver", "inputs": {"Image": {"group": "Water"}, "Drops": {"node": "drop"}, "Resolution": 32, "Speed": 0.5, "Damping": 0.0}},
    {"id": "at", "type": "Position"},
    {"id": "read", "type": "ImageTexture", "inputs": {"Image": {"node": "wave", "socket": "Height"}, "Vector": {"node": "at"}}},
    {"id": "keep", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"group": "Geometry"}, "Name": "h", "Value": {"node": "read"}}}
  ], "outputs": [{"name": "Geometry", "node": "keep"}, {"name": "Water", "node": "wave"}]}},
  "nodes": [
    {"id": "row", "type": "MeshLine", "inputs": {"Count": 5, "Start Location": [0.1, 0.3, 0], "Offset": [0.2, 0.1, 0]}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Pond", "Geometry": {"node": "row"}}}
  ],
  "output": {"node": "sim"}
}"#;
    let mut sim = NodeTree::from_json(src).unwrap().simulator();
    let mut last = Default::default();
    for _ in 0..6 {
        last = sim.step(1.0 / 24.0).unwrap();
    }
    let frames = sim.frame() as u32;
    let m = last.mesh.unwrap();
    let got: Vec<f32> = (0..5)
        .map(|k| m.point_attributes.get("h").unwrap().get(k).as_color()[0])
        .collect();
    let drop = super::image::shape(32, "Disc", 0.1, 0.2);
    let mut pond = Plate::new(32, 32);
    pond.rgba.chunks_mut(4).for_each(|px| px[3] = 1.0);
    let want = ripple(&pond, Some(&drop), 0.5, 0.0, frames);
    assert!(frames >= 5);
    assert_eq!(got, read(&want));
    assert!(got.iter().any(|x| x.abs() > 1e-3), "{got:?}");
}
