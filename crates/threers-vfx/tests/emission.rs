//! Emission does not depend on the frame rate: how many particles there
//! are, which ones, and where along their path each one is.

use threers_math::Vector3;
use threers_vfx::*;

const FRAME_RATES: [f32; 3] = [30.0, 60.0, 144.0];

/// A stream of long-lived particles and room for all of them.
fn stream(rate: f32, capacity: u32) -> Effect {
    Effect {
        capacity,
        spawn: vec![Spawn::Rate {
            rate,
            start: 0.0,
            duration: None,
        }],
        init: vec![Init::Lifetime {
            min: 1.0e6,
            max: 1.0e6,
        }],
        ..Effect::default()
    }
}

#[test]
fn emission_is_rate_times_time_at_every_frame_rate() {
    for rate in [1.0f32, 7.3, 60.0, 100.0, 999.5, 1200.0] {
        let mut finals = Vec::new();
        for fps in FRAME_RATES {
            let mut sim = Simulation::new(stream(rate, 8_000), 1).unwrap();
            let dt = 1.0 / fps;
            for frame in 0..(fps as u32 * 5) {
                sim.step(dt).unwrap();
                let expected = rate as f64 * sim.time();
                let emitted = sim.emitted() as f64;
                assert!(
                    (emitted - expected).abs() <= 1.0,
                    "{rate}/s at {fps} fps, frame {frame}: {emitted} vs {expected}"
                );
                // More exactly: every particle whose birth time has passed, and no other.
                assert_eq!(sim.emitted(), expected.floor() as u64);
                assert_eq!(sim.particles().alive() as u64, sim.emitted());
            }
            assert_eq!(sim.dropped(), 0);
            finals.push(sim.emitted() as i64);
        }
        // Five seconds at each frame rate: 5 * rate, give or take the one
        // particle whose birth falls within the clocks' rounding of "5".
        for n in &finals {
            assert!(
                (*n as f64 - 5.0 * rate as f64).abs() <= 1.0,
                "{rate}/s: {finals:?}"
            );
        }
    }
}

#[test]
fn a_stream_is_evenly_spaced_along_its_path_at_any_frame_rate() {
    // Particles leave the origin at 3 units a second, 40 a second, and
    // nothing acts on them. Particle j was born at (j + 1) / 40, so after T
    // seconds it is at 3 * (T - (j + 1) / 40): a comb with teeth 0.075
    // apart, whether the frames were long or short. An emitter that spawns
    // at frame ends would stack 8 particles on each tooth at 5 fps.
    let (rate, speed) = (40.0f32, 3.0f32);
    for fps in [5.0f32, 30.0, 60.0, 144.0] {
        let mut effect = stream(rate, 4096);
        effect.init.push(Init::Velocity(Velocity::Box {
            min: Vector3::new(speed, 0.0, 0.0),
            max: Vector3::new(speed, 0.0, 0.0),
        }));
        let mut sim = Simulation::new(effect, 3).unwrap();
        for _ in 0..(fps as u32 * 2) {
            sim.step(1.0 / fps).unwrap();
        }
        let time = sim.time();
        let mut seen = 0;
        for (_, p) in sim.particles().iter() {
            let born = (p.index as f64 + 1.0) / rate as f64;
            let expected = speed as f64 * (time - born);
            assert!(
                (p.position.x as f64 - expected).abs() < 2e-4,
                "particle {} at {fps} fps",
                p.index
            );
            assert!((p.age as f64 - (time - born)).abs() < 1e-4);
            seen += 1;
        }
        assert!(seen >= 79, "{seen} particles after two seconds");
    }
}

#[test]
fn a_full_effect_drops_births_and_never_exceeds_its_capacity() {
    // 100 a second living 0.5 s wants 50 slots; there are 20.
    let mut effect = stream(100.0, 20);
    effect.init = vec![Init::Lifetime { min: 0.5, max: 0.5 }];
    let mut sim = Simulation::new(effect, 1).unwrap();
    let (mut spawned, mut dropped, mut died) = (0u64, 0u64, 0u64);
    for _ in 0..240 {
        let r = sim.step(1.0 / 60.0).unwrap();
        assert!(r.alive <= 20);
        assert_eq!(r.alive, sim.particles().alive());
        spawned += r.spawned as u64;
        dropped += r.dropped as u64;
        died += r.died as u64;
    }
    assert!(dropped > 100, "only {dropped} dropped");
    // Every birth is accounted for, and so is every particle.
    assert_eq!(sim.emitted(), spawned + dropped);
    assert_eq!(sim.dropped(), dropped);
    assert_eq!(spawned - died, sim.particles().alive() as u64);
}

#[test]
fn the_population_settles_at_rate_times_lifetime() {
    for fps in FRAME_RATES {
        let mut effect = stream(200.0, 1000);
        effect.init = vec![Init::Lifetime {
            min: 0.75,
            max: 0.75,
        }];
        let mut sim = Simulation::new(effect, 1).unwrap();
        for frame in 0..(fps as u32 * 3) {
            let r = sim.step(1.0 / fps).unwrap();
            if sim.time() > 1.0 {
                // 200 * 0.75 = 150 alive, give or take the one on each edge.
                assert!(
                    (r.alive as i32 - 150).abs() <= 1,
                    "{} alive at {fps} fps, frame {frame}",
                    r.alive
                );
            }
            for (_, p) in sim.particles().iter() {
                assert!(p.age < p.lifetime);
            }
        }
    }
}

#[test]
fn bursts_arrive_whole_and_on_time() {
    let effect = Effect {
        capacity: 1000,
        spawn: vec![Spawn::Burst {
            time: 0.25,
            count: 30,
            interval: 0.5,
            cycles: 3,
        }],
        init: vec![Init::Lifetime {
            min: 100.0,
            max: 100.0,
        }],
        ..Effect::default()
    };
    for fps in FRAME_RATES {
        let mut sim = Simulation::new(effect.clone(), 1).unwrap();
        for _ in 0..(fps as u32 * 2) {
            sim.step(1.0 / fps).unwrap();
            let t = sim.time();
            // Cycles at 0.25, 0.75 and 1.25.
            let fired = [0.25, 0.75, 1.25].iter().filter(|&&at| at <= t).count() as u64;
            assert_eq!(sim.emitted(), fired * 30, "at {t} s, {fps} fps");
        }
        // Each particle's age is the time since its own cycle.
        for (_, p) in sim.particles().iter() {
            let at = 0.25 + (p.index / 30) as f64 * 0.5;
            assert!((p.age as f64 - (sim.time() - at)).abs() < 1e-4);
        }
    }
}

#[test]
fn a_bad_time_step_is_refused_and_changes_nothing() {
    let mut sim = Simulation::new(stream(50.0, 100), 1).unwrap();
    sim.step(0.5).unwrap();
    let before = sim.clone();
    for dt in [f32::NAN, f32::INFINITY, -0.01] {
        assert!(matches!(sim.step(dt), Err(StepError::BadTimeStep(_))));
        assert_eq!(sim, before);
    }
    // A step of nothing is allowed and is nothing.
    assert_eq!(sim.step(0.0).unwrap().spawned, 0);
    assert_eq!(sim.particles(), before.particles());
    assert!(Simulation::new(
        Effect {
            capacity: 0,
            ..Effect::default()
        },
        1
    )
    .is_err());
}

#[test]
fn reset_starts_the_same_run_again() {
    let mut sim = Simulation::new(stream(50.0, 100), 9).unwrap();
    let fresh = sim.clone();
    for _ in 0..30 {
        sim.step(1.0 / 60.0).unwrap();
    }
    let first = sim.clone();
    sim.reset();
    assert_eq!(sim, fresh);
    for _ in 0..30 {
        sim.step(1.0 / 60.0).unwrap();
    }
    assert_eq!(sim, first);
}
