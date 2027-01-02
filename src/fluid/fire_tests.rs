//! A fire on the GPU does what `src/fire.rs` says a fire does: each of its
//! laws here against the number it should give.

use super::*;
use crate::fire::{Feed, FireOptions};
use crate::{PerspectiveCamera, Vector3};

const N: u32 = 32;
const DT: f32 = 1.0 / 60.0;

fn config() -> FluidConfig3d {
    FluidConfig3d {
        resolution: N,
        dye_resolution: N,
        density_dissipation: 0.0,
        velocity_dissipation: 0.0,
        curl: 0.0,
        ..FluidConfig3d::default()
    }
}

fn fire(config: FluidConfig3d, options: FireOptions) -> Option<FluidSim3d> {
    let gpu = crate::gpu::testing::context("fluid3d fire")?;
    FluidSim3d::fire(
        gpu.device.clone(),
        gpu.queue.clone(),
        config,
        options.into(),
    )
    .ok()
}

/// Gas that stays where it is: nothing lifts it or pushes it apart.
fn still() -> FireOptions {
    FireOptions {
        lift: 0.0,
        weight: 0.0,
        expansion: 0.0,
        fade: 0.0,
        ..FireOptions::default()
    }
}

/// One channel of a field by voxel: `[x, y, z]` and the value.
fn voxels(sim: &FluidSim3d, fbo: &Fbo, atlas: Atlas, channel: usize) -> Vec<([u32; 3], f32)> {
    let all = crate::renderer::readback::texture_channel_f32(
        &sim.device,
        &sim.queue,
        &fbo.texture,
        channel,
    );
    let (w, _) = atlas.size();
    let g = atlas.grid;
    let mut out = Vec::new();
    for (i, v) in all.iter().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let z = y / g * atlas.tiles.0 + x / g;
        if z < g {
            out.push(([x % g, y % g, z], *v));
        }
    }
    out
}

fn gas(sim: &FluidSim3d, channel: usize) -> Vec<([u32; 3], f32)> {
    voxels(sim, &sim.dye.read, sim.dye_atlas, channel)
}

fn speed(sim: &FluidSim3d, axis: usize) -> Vec<([u32; 3], f32)> {
    voxels(sim, &sim.velocity.read, sim.sim, axis)
}

fn sum(of: &[([u32; 3], f32)]) -> f32 {
    of.iter().map(|v| v.1).sum()
}

fn most(of: &[([u32; 3], f32)]) -> f32 {
    of.iter().fold(0.0, |m, v| m.max(v.1.abs()))
}

#[test]
fn cold_fuel_does_not_burn_and_hot_fuel_does() {
    let Some(mut sim) = fire(config(), still()) else {
        return;
    };
    let ambient = sim.combustion().unwrap().fire.ambient;
    // Fuel no hotter than the air.
    let cold = Feed {
        fuel: 60.0,
        temperature: ambient,
        ..Feed::default()
    };
    sim.feed([0.5, 0.5, 0.5], 0.2, &cold, DT);
    let before = sum(&gas(&sim, 0));
    assert!(before > 100.0, "{before}");
    for _ in 0..5 {
        sim.step(DT);
    }
    assert!((sum(&gas(&sim, 0)) - before).abs() < before * 1e-3);
    assert_eq!(most(&gas(&sim, 1)), 0.0);
    assert_eq!(most(&gas(&sim, 2)), 0.0);
    assert_eq!(most(&speed(&sim, 1)), 0.0);
    // The same fuel, lit: each step the share of it burns that should,
    // leaving soot by the fuel burnt.
    let o = still();
    sim.feed([0.5, 0.5, 0.5], 0.2, &Feed::flame(0.0), DT);
    sim.step(DT);
    let left = sum(&gas(&sim, 0));
    let lit = gas(&sim, 1).iter().filter(|v| v.1 > 0.2).count();
    assert!(lit > 100, "{lit}");
    // All of the ball is lit but the rim of it, where the heat thins out.
    let share = (-o.burn * DT).exp();
    assert!(
        left < before * (share + 0.06) && left > before * share * 0.98,
        "{left} of {before}"
    );
    let soot = sum(&gas(&sim, 2));
    let burnt = before - left;
    assert!(
        (soot - o.soot * burnt).abs() < 0.02 * soot,
        "{soot} from {burnt}"
    );
    // Where there was a whole unit of fuel, the gas is hotter by what
    // burnt of it, less one step's cooling.
    let top = o.hottest - o.ambient;
    let lit = (1200.0 - o.ambient) / top + o.heat / top * (1.0 - share);
    let want = (lit.powi(-3) + 3.0 * o.cooling * DT / top).powf(-1.0 / 3.0);
    let hot = most(&gas(&sim, 1));
    assert!((hot - want).abs() < 2e-3, "{hot} for {want}");
}

#[test]
fn hot_gas_cools_as_the_fourth_power() {
    let Some(mut sim) = fire(config(), still()) else {
        return;
    };
    let o = still();
    let top = o.hottest - o.ambient;
    sim.feed([0.5, 0.5, 0.5], 0.2, &Feed::smoke(0.0, 1500.0), DT);
    let start = most(&gas(&sim, 1));
    assert!((start - (1500.0 - o.ambient) / top).abs() < 2e-3, "{start}");
    let steps = 30;
    for _ in 0..steps {
        sim.step(DT);
    }
    // dT/dt = −cooling (T/top)⁴, so T⁻³ grows by the time.
    let want = (start.powi(-3) + 3.0 * o.cooling * DT * steps as f32 / top).powf(-1.0 / 3.0);
    // The gas is kept in half floats and thirty steps round thirty times,
    // each by chance up or down: over the voxels that started as hot as
    // any, what is lost comes out even.
    let heat = gas(&sim, 1);
    let core: Vec<f32> = heat
        .iter()
        .map(|v| v.1)
        .filter(|h| *h > want - 0.01)
        .collect();
    assert!(core.len() > 200, "{}", core.len());
    let got = core.iter().sum::<f32>() / core.len() as f32;
    assert!((got - want).abs() < 1e-3, "{got} for {want}");
    assert!(got < start - 0.03);
}

/// Cooling and fading too slow for a half float's last bit still happen.
#[test]
fn what_is_smaller_than_a_bit_is_not_lost() {
    let slow = FireOptions {
        fade: 0.004,
        cooling: 0.0,
        ..still()
    };
    let Some(mut sim) = fire(config(), slow) else {
        return;
    };
    sim.feed([0.5, 0.5, 0.5], 0.25, &Feed::smoke(1.0, 400.0), 1.0);
    let before = sum(&gas(&sim, 2));
    let steps = 120;
    for _ in 0..steps {
        sim.step(DT);
    }
    // A step takes 0.004/60 of the smoke: a seventh of what a half float
    // can tell apart, which rounded to nearest is none at all.
    let want = (-slow.fade * DT * steps as f32).exp();
    let got = sum(&gas(&sim, 2)) / before;
    assert!(
        want < 0.9925 && (got - want).abs() < 6e-4,
        "{got} for {want}"
    );
}

#[test]
fn an_open_box_lets_the_gas_out_and_a_shut_one_keeps_it() {
    let rising = FireOptions {
        cooling: 0.0,
        fade: 0.0,
        weight: 0.0,
        expansion: 0.0,
        ..FireOptions::default()
    };
    let run = |shut: bool| -> Option<(f32, f32)> {
        let gpu = crate::gpu::testing::context("fluid3d fire")?;
        let combustion = Combustion {
            shut,
            ..rising.into()
        };
        let mut sim =
            FluidSim3d::fire(gpu.device.clone(), gpu.queue.clone(), config(), combustion).ok()?;
        sim.feed([0.5, 0.7, 0.5], 0.12, &Feed::smoke(1.0, 1800.0), 1.0);
        let before = sum(&gas(&sim, 2));
        for _ in 0..240 {
            sim.step(DT);
        }
        Some((before, sum(&gas(&sim, 2))))
    };
    let (Some(shut), Some(open)) = (run(true), run(false)) else {
        return;
    };
    // Nothing fades: shut in, the smoke is there still (the carrying of
    // it is not exact, so about as much).
    assert!(shut.1 > 0.8 * shut.0, "{shut:?}");
    // Out of the top, most of it is gone.
    assert!(open.1 < 0.4 * shut.1, "{open:?} against {shut:?}");
}

#[test]
fn the_wind_carries_the_smoke_with_it() {
    let blown = FireOptions {
        wind: Vector3::new(1.5, 0.0, 0.0),
        lift: 0.0,
        cooling: 0.0,
        ..still()
    };
    let Some(mut sim) = fire(config(), blown) else {
        return;
    };
    let across = |sim: &FluidSim3d| {
        let g = gas(sim, 2);
        g.iter().map(|v| v.0[0] as f32 * v.1).sum::<f32>() / sum(&g)
    };
    sim.feed([0.3, 0.5, 0.5], 0.1, &Feed::smoke(1.0, 300.0), 1.0);
    let from = across(&sim);
    let steps = 20;
    for _ in 0..steps {
        sim.step(DT);
    }
    // So many voxels a metre across the box.
    let c = config();
    let per = N as f32 / (c.bounds_max[0] - c.bounds_min[0]);
    let want = 1.5 * per * DT * steps as f32;
    let moved = across(&sim) - from;
    assert!((moved - want).abs() < 0.2 * want, "{moved} for {want}");
    // And the air that comes in brings none.
    let upwind: f32 = gas(&sim, 2)
        .iter()
        .filter(|v| v.0[0] < 2)
        .map(|v| v.1)
        .sum();
    assert!(upwind < 1e-3, "{upwind}");
}

#[test]
fn hot_gas_rises_and_soot_sinks() {
    let centre = |sim: &FluidSim3d, channel: usize| {
        let g = gas(sim, channel);
        g.iter().map(|v| v.0[1] as f32 * v.1).sum::<f32>() / sum(&g)
    };
    let lifted = FireOptions {
        expansion: 0.0,
        cooling: 0.0,
        fade: 0.0,
        weight: 0.0,
        ..FireOptions::default()
    };
    let Some(mut sim) = fire(config(), lifted) else {
        return;
    };
    sim.feed([0.5, 0.4, 0.5], 0.12, &Feed::smoke(1.0, 1500.0), 1.0);
    let from = centre(&sim, 1);
    for _ in 0..40 {
        sim.step(DT);
    }
    let up = speed(&sim, 1);
    assert!(up.iter().map(|v| v.1).fold(0.0, f32::max) > 1.0);
    assert!(
        centre(&sim, 1) > from + 1.0,
        "{} from {from}",
        centre(&sim, 1)
    );
    // Cold soot that weighs something goes the other way.
    let heavy = FireOptions {
        weight: 4.0,
        ..lifted
    };
    let Some(mut sim) = fire(config(), heavy) else {
        return;
    };
    sim.feed([0.5, 0.6, 0.5], 0.12, &Feed::smoke(1.0, heavy.ambient), 1.0);
    let from = centre(&sim, 2);
    for _ in 0..40 {
        sim.step(DT);
    }
    assert!(
        centre(&sim, 2) < from - 0.5,
        "{} from {from}",
        centre(&sim, 2)
    );
}

#[test]
fn burning_pushes_the_gas_apart() {
    // How fast the gas goes outwards from the middle, summed.
    let outward = |expansion: f32| -> Option<f32> {
        let options = FireOptions {
            expansion,
            ..still()
        };
        let mut sim = fire(config(), options)?;
        let feed = Feed {
            fuel: 30.0,
            temperature: 1200.0,
            ..Feed::default()
        };
        sim.feed([0.5, 0.5, 0.5], 0.15, &feed, DT);
        sim.step(DT);
        let mid = (N as f32 - 1.0) * 0.5;
        let mut out = 0.0;
        for axis in 0..3 {
            for (at, v) in speed(&sim, axis) {
                let r = Vector3::new(at[0] as f32 - mid, at[1] as f32 - mid, at[2] as f32 - mid);
                let l = r.length();
                if l > 1.0 && l < mid {
                    out += v * r.to_array()[axis] / l;
                }
            }
        }
        Some(out)
    };
    let (Some(none), Some(some), Some(more)) = (outward(0.0), outward(1.0), outward(2.0)) else {
        return;
    };
    assert!(none.abs() < 1e-3, "{none}");
    assert!(some > 10.0, "{some}");
    // Twice the gas, twice as fast.
    assert!((more / some - 2.0).abs() < 0.05, "{more} to {some}");
}

#[test]
fn a_fire_glows_and_its_smoke_hides() {
    let mut camera = PerspectiveCamera::new(45.0, 1.0, 0.05, 20.0);
    camera.position = Vector3::new(0.0, 0.0, 1.9);
    camera.look_at(Vector3::ZERO);
    let lit = FluidConfig3d {
        background: [0.5, 0.5, 0.5],
        emission: 1.5,
        ..config()
    };
    let Some(mut sim) = fire(lit, still()) else {
        return;
    };
    let middle = |rgba: &[u8]| {
        let at = (32 * 64 + 32) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    };
    let corner = |rgba: &[u8]| [rgba[0], rgba[1], rgba[2]];
    let empty = sim.capture_rgba(&camera, 64, 64);
    assert_eq!(middle(&empty), corner(&empty));
    // Hot gas with no soot in it: brighter than what is behind, and more
    // red than green than blue.
    sim.feed([0.5, 0.5, 0.5], 0.2, &Feed::smoke(0.0, 2000.0), DT);
    let glowing = sim.capture_rgba(&camera, 64, 64);
    let [r, g, b] = middle(&glowing);
    assert!(r > middle(&empty)[0] + 40, "{r}");
    assert!(r > g && g > b, "{r} {g} {b}");
    assert_eq!(corner(&glowing), corner(&empty));
    // Cooler gas glows much less.
    let Some(mut cool) = fire(lit, still()) else {
        return;
    };
    cool.feed([0.5, 0.5, 0.5], 0.2, &Feed::smoke(0.0, 1200.0), DT);
    let dim = cool.capture_rgba(&camera, 64, 64);
    assert!(middle(&dim)[0] < r - 30, "{:?}", middle(&dim));
    // Cold soot glows not at all and hides the light behind it.
    let Some(mut smoke) = fire(lit, still()) else {
        return;
    };
    let air = still().ambient;
    smoke.feed([0.5, 0.5, 0.5], 0.2, &Feed::smoke(1.0, air), 1.0);
    let dark = smoke.capture_rgba(&camera, 64, 64);
    assert!(
        middle(&dark)[0] < middle(&empty)[0] / 2,
        "{:?}",
        middle(&dark)
    );
}

#[test]
fn only_a_fire_burns() {
    let Some(gpu) = crate::gpu::testing::context("fluid3d fire") else {
        return;
    };
    let plain = FluidSim3d::new(gpu.device.clone(), gpu.queue.clone(), config());
    let Ok(mut plain) = plain else { return };
    assert!(plain.combustion().is_none());
    assert!(plain.set_combustion(Combustion::default()).is_err());
    plain.feed([0.5, 0.5, 0.5], 0.2, &Feed::flame(4.0), 1.0);
    assert_eq!(most(&gas(&plain, 0)), 0.0);
    // A fire keeps the format its gas needs whatever it is asked for.
    let Some(mut sim) = fire(config(), FireOptions::default()) else {
        return;
    };
    let format = sim.formats().volume_dye;
    sim.set_config(FluidConfig3d {
        compact_dye: true,
        ..config()
    });
    assert_eq!(sim.formats().volume_dye, format);
    let mut other = Combustion::default();
    other.fire.burn = 1.0;
    sim.set_combustion(other).unwrap();
    assert_eq!(sim.combustion().unwrap().fire.burn, 1.0);
}
