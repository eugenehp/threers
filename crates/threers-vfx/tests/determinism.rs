//! The same seed gives the same run; and the same span of time gives the
//! same particles however it is cut into frames.

use std::collections::BTreeMap;
use threers_math::{Box3, Rng, Vector3};
use threers_vfx::*;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

/// A stream and a repeating burst, every init attribute random, and enough
/// going on in the update to make any nondeterminism show.
fn busy() -> Effect {
    Effect {
        capacity: 4096,
        spawn: vec![
            Spawn::Rate {
                rate: 333.0,
                start: 0.0,
                duration: None,
            },
            Spawn::Burst {
                time: 0.1,
                count: 25,
                interval: 0.2,
                cycles: 0,
            },
        ],
        init: vec![
            Init::Position(Shape::Box(Box3::new(v(-1.0, 0.0, -1.0), v(1.0, 0.2, 1.0)))),
            Init::Velocity(Velocity::Cone {
                axis: v(0.0, 1.0, 0.0),
                angle: 0.6,
                speed_min: 1.0,
                speed_max: 5.0,
            }),
            Init::Lifetime { min: 0.4, max: 1.2 },
            Init::Color {
                min: [1.0, 0.0, 0.0, 1.0],
                max: [0.0, 0.0, 1.0, 0.5],
            },
            Init::Size {
                min: 0.02,
                max: 0.2,
            },
        ],
        update: vec![
            Update::Gravity(v(0.0, -9.81, 0.0)),
            Update::Drag {
                linear: 0.5,
                quadratic: 0.1,
            },
            Update::Turbulence {
                strength: 3.0,
                frequency: 0.9,
                octaves: 2,
                scroll: v(0.2, 0.0, 0.0),
            },
            Update::Vortex {
                center: v(0.0, 0.0, 0.0),
                axis: v(0.0, 1.0, 0.0),
                strength: 2.0,
                pull: 0.3,
            },
            Update::SizeOverLife(Curve::linear(1.0, 0.0)),
        ],
        render: Render::default(),
    }
}

/// Frame lengths that are not all alike.
fn frames(seed: u64, count: usize) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    (0..count).map(|_| rng.range(0.002, 0.04)).collect()
}

#[test]
fn the_same_seed_gives_the_same_run() {
    let mut a = Simulation::new(busy(), 1234).unwrap();
    let mut b = Simulation::new(busy(), 1234).unwrap();
    for (i, dt) in frames(1, 150).into_iter().enumerate() {
        assert_eq!(a.step(dt), b.step(dt));
        // Bit for bit, every column, every slot.
        assert_eq!(a.particles(), b.particles(), "frame {i}");
    }
    assert!(a.particles().alive() > 200);
    // A copy taken mid-run carries on identically.
    let mut c = a.clone();
    for dt in frames(2, 50) {
        a.step(dt).unwrap();
        c.step(dt).unwrap();
    }
    assert_eq!(a, c);
}

#[test]
fn a_different_seed_gives_a_different_run() {
    let mut a = Simulation::new(busy(), 1).unwrap();
    let mut b = Simulation::new(busy(), 2).unwrap();
    for dt in frames(1, 30) {
        a.step(dt).unwrap();
        b.step(dt).unwrap();
    }
    // The same births at the same times...
    assert_eq!(a.emitted(), b.emitted());
    // ...of different particles: no pair of counterparts started alike.
    let (pa, pb) = (
        spawn_particle(&busy(), 1, 0, 5),
        spawn_particle(&busy(), 2, 0, 5),
    );
    assert!(pa.position != pb.position && pa.velocity != pb.velocity && pa.lifetime != pb.lifetime);
    assert_ne!(a.particles(), b.particles());
}

/// The living particles by identity.
fn by_identity(sim: &Simulation) -> BTreeMap<(u32, u32), Particle> {
    sim.particles()
        .iter()
        .map(|(_, p)| ((p.tag, p.index), p))
        .collect()
}

/// One second in frames of the given lengths, which must sum to 1.
fn one_second(effect: &Effect, split: &[f32]) -> Simulation {
    let mut sim = Simulation::new(effect.clone(), 77).unwrap();
    for &dt in split {
        sim.step(dt).unwrap();
    }
    assert_eq!(sim.time(), 1.0, "the split does not sum to one second");
    sim
}

/// Ways of cutting one second, all in binary fractions so each sums to
/// exactly 1 and the comparison is not blurred by the clock's own rounding.
fn splits() -> Vec<Vec<f32>> {
    let mut uneven = Vec::new();
    for k in 0..32 {
        // 1/64 + 1/128 + 3/128 + 1/64 = 1/16, thirty-two... sixteen times over two passes.
        uneven.extend(if k % 2 == 0 {
            [1.0 / 64.0, 1.0 / 128.0]
        } else {
            [3.0 / 128.0, 1.0 / 64.0]
        });
    }
    vec![
        vec![1.0 / 64.0; 64],
        vec![1.0 / 16.0; 16],
        vec![1.0 / 256.0; 256],
        uneven,
        vec![0.5, 0.25, 0.25],
        vec![1.0],
    ]
}

#[test]
fn different_frame_splits_emit_the_same_particles() {
    // Births only: nobody dies within the second, and nothing moves them but
    // their own velocity and gravity, which the integrator steps exactly.
    let mut effect = busy();
    effect.init[2] = Init::Lifetime { min: 5.0, max: 9.0 };
    effect.update = vec![Update::Gravity(v(0.0, -9.81, 0.0))];

    let reference = by_identity(&one_second(&effect, &splits()[0]));
    // 333 from the stream and five bursts of 25, at 0.1, 0.3, ..., 0.9.
    assert_eq!(reference.len(), 333 + 125);
    for split in &splits()[1..] {
        let run = by_identity(&one_second(&effect, split));
        assert_eq!(
            run.keys().collect::<Vec<_>>(),
            reference.keys().collect::<Vec<_>>(),
            "{} frames",
            split.len()
        );
        for (id, p) in &run {
            let q = &reference[id];
            // What a particle is born with is the same to the bit.
            assert_eq!(
                (p.lifetime, p.base_color, p.base_size),
                (q.lifetime, q.base_color, q.base_size)
            );
            // Where it has got to agrees to rounding: each was born at the
            // same instant and has fallen for the same time.
            assert!(
                (p.age - q.age).abs() < 1e-5,
                "{id:?} in {} frames: age {} vs {}",
                split.len(),
                p.age,
                q.age
            );
            assert!(
                (p.position - q.position).length() < 1e-4,
                "{id:?}: {:?} vs {:?}",
                p.position,
                q.position
            );
            assert!((p.velocity - q.velocity).length() < 1e-4);
        }
    }
}

#[test]
fn different_frame_splits_emit_the_same_particles_under_every_force() {
    // With forces that are only first-order accurate the positions differ
    // with the step, as they must; the births do not.
    let mut effect = busy();
    effect.init[2] = Init::Lifetime { min: 5.0, max: 9.0 };
    let reference = by_identity(&one_second(&effect, &splits()[0]));
    for split in &splits()[1..] {
        let run = by_identity(&one_second(&effect, split));
        assert_eq!(run.len(), reference.len());
        for (id, p) in &run {
            let q = &reference[id];
            assert_eq!(
                (p.lifetime, p.base_color, p.base_size),
                (q.lifetime, q.base_color, q.base_size)
            );
            assert!((p.age - q.age).abs() < 1e-5);
        }
    }
}

#[test]
fn a_birth_is_a_function_of_its_identity_alone() {
    // What the simulation spawned is what spawn_particle says for that seed,
    // spawner and index, asked in any order, any number of times.
    let mut effect = busy();
    effect.init[2] = Init::Lifetime { min: 5.0, max: 9.0 };
    effect.update.clear();
    let sim = one_second(&effect, &splits()[3]);
    let mut ids: Vec<(u32, u32)> = by_identity(&sim).into_keys().collect();
    Rng::new(5).shuffle(&mut ids);
    let alive = by_identity(&sim);
    for (tag, index) in ids {
        let born = spawn_particle(&effect, 77, tag - 1, index);
        let now = alive[&(tag, index)];
        assert_eq!(
            (
                born.lifetime,
                born.base_color,
                born.base_size,
                born.velocity
            ),
            (now.lifetime, now.base_color, now.base_size, now.velocity)
        );
        // With no forces it has simply coasted from where it was born.
        assert!((now.position - (born.position + born.velocity * now.age)).length() < 1e-4);
    }
}
