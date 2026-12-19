//! A second opinion: the crate's hard claims attacked with inputs its own
//! tests do not use — awkward rates, ragged frame times, tilted and
//! unnormalised planes, every force at once — each against a closed form or
//! a brute-force count worked out here in f64.

mod interp;

use threers_math::{Box3, Plane, Rng, Sphere, Vector3};
use threers_vfx::*;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn d3(a: Vector3) -> [f64; 3] {
    [a.x as f64, a.y as f64, a.z as f64]
}

/// Frame times that sum to roughly total: fixed rates and ragged ones.
fn schedules(rng: &mut Rng, total: f64) -> Vec<Vec<f32>> {
    let mut all = Vec::new();
    for fps in [30.0f32, 60.0, 144.0, 7.3, 240.0] {
        let dt = 1.0 / fps;
        all.push(vec![dt; (total / dt as f64).ceil() as usize]);
    }
    for _ in 0..3 {
        let mut frames = Vec::new();
        let mut t = 0.0f64;
        while t < total {
            // From a 500 fps frame to a 0.3 s hitch, with the odd zero.
            let dt = if rng.chance(0.05) {
                0.0
            } else if rng.chance(0.1) {
                rng.range(0.1, 0.3)
            } else {
                rng.range(0.002, 0.05)
            };
            frames.push(dt);
            t += dt as f64;
        }
        all.push(frames);
    }
    all
}

/// Births of one spawn module by time t, counted one at a time.
fn births_by(spawn: &Spawn, t: f64) -> (u64, u64) {
    // Returns the count just inside and just outside a hair's breadth of
    // rounding, so a birth falling exactly on t may go either way.
    let eps = 1e-6;
    let count = |t: f64| -> u64 {
        match *spawn {
            Spawn::Rate {
                rate,
                start,
                duration,
            } => {
                let (rate, start) = (rate as f64, start as f64);
                let mut n = 0u64;
                loop {
                    let after = (n + 1) as f64 / rate;
                    if start + after > t || duration.is_some_and(|d| after > d as f64) {
                        return n;
                    }
                    n += 1;
                }
            }
            Spawn::Burst {
                time,
                count,
                interval,
                cycles,
            } => {
                let mut n = 0u64;
                let mut cycle = 0u32;
                loop {
                    if time as f64 + cycle as f64 * interval as f64 > t
                        || (cycles != 0 && cycle >= cycles)
                    {
                        return n;
                    }
                    n += count as u64;
                    cycle += 1;
                    if cycles == 1 {
                        return n;
                    }
                }
            }
        }
    };
    (count(t - eps), count(t + eps))
}

#[test]
fn emission_matches_a_birth_by_birth_count_for_awkward_modules_and_ragged_frames() {
    let mut rng = Rng::new(0xA11D17);
    let modules = [
        Spawn::Rate {
            rate: 37.3,
            start: 0.0,
            duration: None,
        },
        Spawn::Rate {
            rate: 0.7,
            start: 0.0,
            duration: None,
        },
        Spawn::Rate {
            rate: 999.9,
            start: 0.4321,
            duration: Some(1.2345),
        },
        Spawn::Rate {
            rate: 143.9,
            start: -0.75,
            duration: Some(2.0),
        },
        Spawn::Rate {
            rate: 5000.0,
            start: 1.0,
            duration: Some(0.0101),
        },
        Spawn::Burst {
            time: 0.333,
            count: 17,
            interval: 0.21,
            cycles: 0,
        },
        Spawn::Burst {
            time: 1.0,
            count: 9,
            interval: 0.05,
            cycles: 7,
        },
        Spawn::Burst {
            time: 0.0,
            count: 3,
            interval: 0.0,
            cycles: 1,
        },
    ];
    let effect = Effect {
        capacity: 20_000,
        spawn: modules.to_vec(),
        init: vec![Init::Lifetime {
            min: 100.0,
            max: 100.0,
        }],
        ..Effect::default()
    };
    for frames in schedules(&mut rng, 3.5) {
        let mut sim = Simulation::new(effect.clone(), 5).unwrap();
        let mut clock = SpawnClock::new(&effect.spawn);
        for &dt in &frames {
            sim.step(dt).unwrap();
            clock.advance(dt);
            let t = sim.time();
            let mut lo_sum = 0;
            let mut hi_sum = 0;
            for (k, m) in modules.iter().enumerate() {
                let (lo, hi) = births_by(m, t);
                let got = clock.emitted(k);
                assert!(
                    (lo..=hi).contains(&got),
                    "module {k} at {t}: {got} births, counted {lo}..={hi}"
                );
                // The specification's bound, for the plain streams.
                if let Spawn::Rate {
                    rate,
                    start: 0.0,
                    duration: None,
                } = *m
                {
                    assert!((got as f64 - rate as f64 * t).abs() <= 1.0);
                }
                lo_sum += lo;
                hi_sum += hi;
            }
            assert!((lo_sum..=hi_sum).contains(&sim.emitted()));
            // Nothing dies and nothing is dropped, so all of them are there.
            assert_eq!(sim.particles().alive() as u64, sim.emitted());
            // Each stream's particles are numbered without gaps or repeats.
            let mut seen: Vec<Vec<u32>> = vec![Vec::new(); modules.len()];
            for (_, p) in sim.particles().iter() {
                seen[p.spawner().unwrap() as usize].push(p.index);
            }
            for (k, list) in seen.iter_mut().enumerate() {
                list.sort_unstable();
                assert_eq!(list.len() as u64, clock.emitted(k));
                assert!(list.iter().enumerate().all(|(i, &n)| n == i as u32));
            }
        }
    }
}

#[test]
fn every_particle_has_the_age_its_birth_time_says() {
    // A particle's age must be now minus its scheduled birth, whatever the
    // frames were: that is what frame-rate independent emission means.
    let mut rng = Rng::new(77);
    let effect = Effect {
        capacity: 4000,
        spawn: vec![
            Spawn::Rate {
                rate: 211.7,
                start: 0.123,
                duration: None,
            },
            Spawn::Burst {
                time: 0.5,
                count: 40,
                interval: 0.37,
                cycles: 0,
            },
        ],
        init: vec![Init::Lifetime {
            min: 50.0,
            max: 50.0,
        }],
        ..Effect::default()
    };
    for frames in schedules(&mut rng, 3.0) {
        let mut sim = Simulation::new(effect.clone(), 1).unwrap();
        for &dt in &frames {
            sim.step(dt).unwrap();
        }
        let now = sim.time();
        assert!(sim.particles().alive() > 600);
        for (_, p) in sim.particles().iter() {
            let born = match p.spawner().unwrap() {
                0 => 0.123f32 as f64 + (p.index + 1) as f64 / 211.7f32 as f64,
                _ => 0.5 + (p.index / 40) as f64 * 0.37f32 as f64,
            };
            // Ages are sums of f32 frame times: a few ulps per frame.
            assert!(
                (p.age as f64 - (now - born)).abs() < 2e-5,
                "particle {} of {:?}: age {} against {}",
                p.index,
                p.spawner(),
                p.age,
                now - born
            );
        }
    }
}

#[test]
fn gravity_and_drag_follow_their_closed_forms_from_birth_over_ragged_frames() {
    // Streamed particles, so each one's first step is its own partial frame;
    // tilted gravity; then the same with linear drag. Truth in f64 from the
    // particle's state at birth and its age.
    let mut rng = Rng::new(31337);
    let g = v(1.7, -9.81, -3.3);
    for k in [0.0f32, 0.9, 4.0] {
        let effect = Effect {
            capacity: 3000,
            spawn: vec![Spawn::Rate {
                rate: 173.0,
                start: 0.0,
                duration: None,
            }],
            init: vec![
                Init::Position(Shape::Box(Box3::new(v(-1.0, 0.0, -1.0), v(1.0, 2.0, 1.0)))),
                Init::Velocity(Velocity::Cone {
                    axis: v(0.3, 1.0, -0.2),
                    angle: 0.8,
                    speed_min: 2.0,
                    speed_max: 9.0,
                }),
                Init::Lifetime { min: 1.0, max: 4.0 },
            ],
            update: vec![
                Update::Gravity(g),
                Update::Drag {
                    linear: k,
                    quadratic: 0.0,
                },
            ],
            render: Render::default(),
        };
        for frames in schedules(&mut rng, 3.0) {
            let mut sim = Simulation::new(effect.clone(), 99).unwrap();
            let mut checked = 0;
            let mut worst = 0.0f64;
            for &dt in &frames {
                sim.step(dt).unwrap();
                for (_, p) in sim.particles().iter() {
                    let born = spawn_particle(&effect, 99, p.spawner().unwrap(), p.index);
                    let t = p.age as f64;
                    let (x0, v0, a) = (d3(born.position), d3(born.velocity), d3(g));
                    let (x, vel) = (d3(p.position), d3(p.velocity));
                    for i in 0..3 {
                        let (xt, vt) = if k == 0.0 {
                            (x0[i] + v0[i] * t + 0.5 * a[i] * t * t, v0[i] + a[i] * t)
                        } else {
                            let k = k as f64;
                            let term = a[i] / k;
                            let e = (-k * t).exp();
                            (
                                x0[i] + term * t + (v0[i] - term) * (1.0 - e) / k,
                                term + (v0[i] - term) * e,
                            )
                        };
                        let scale = 1.0 + xt.abs().max(vt.abs());
                        worst = worst.max((x[i] - xt).abs() / scale);
                        worst = worst.max((vel[i] - vt).abs() / scale);
                    }
                    checked += 1;
                }
            }
            assert!(checked > 5_000);
            assert!(worst < 2e-5, "drag {k}: worst relative error {worst}");
        }
    }
}

#[test]
fn drag_settles_on_the_terminal_velocity_and_stays() {
    // Linear: g / k. Quadratic: sqrt(g / c). Mixed: the positive root of
    // c s^2 + k s = g. Reached, and then held to the last digits.
    for (k, c) in [(2.5f32, 0.0f32), (0.0, 0.35), (1.1, 0.6)] {
        let gy = 7.0f32;
        let terminal = if c == 0.0 {
            gy as f64 / k as f64
        } else {
            let (k, c, g) = (k as f64, c as f64, gy as f64);
            (-k + (k * k + 4.0 * c * g).sqrt()) / (2.0 * c)
        };
        let effect = Effect {
            capacity: 64,
            spawn: vec![Spawn::Burst {
                time: 0.0,
                count: 64,
                interval: 0.0,
                cycles: 1,
            }],
            init: vec![
                Init::Velocity(Velocity::Cone {
                    axis: Vector3::UP,
                    angle: 3.1,
                    speed_min: 0.0,
                    speed_max: 30.0,
                }),
                Init::Lifetime {
                    min: 1000.0,
                    max: 1000.0,
                },
            ],
            update: vec![
                Update::Gravity(v(0.0, -gy, 0.0)),
                Update::Drag {
                    linear: k,
                    quadratic: c,
                },
            ],
            render: Render::default(),
        };
        for fps in [9.0f32, 30.0, 60.0, 144.0] {
            let mut sim = Simulation::new(effect.clone(), 3).unwrap();
            for _ in 0..(40.0 * fps) as usize {
                sim.step(1.0 / fps).unwrap();
            }
            for (_, p) in sim.particles().iter() {
                let vel = d3(p.velocity);
                assert!(
                    (vel[1] + terminal).abs() < 1e-4 * terminal
                        && vel[0].abs() < 1e-4
                        && vel[2].abs() < 1e-4,
                    "k {k} c {c} at {fps} fps: {:?}, terminal {terminal}",
                    p.velocity
                );
            }
        }
    }
}

fn storm() -> Vec<Update> {
    vec![
        Update::Gravity(v(0.5, -20.0, 0.3)),
        Update::Drag {
            linear: 0.1,
            quadratic: 0.01,
        },
        Update::Turbulence {
            strength: 30.0,
            frequency: 0.7,
            octaves: 3,
            scroll: v(1.0, 0.0, 2.0),
        },
        Update::Vortex {
            center: v(0.0, 0.0, 0.0),
            axis: v(0.2, 1.0, 0.1),
            strength: 3.0,
            pull: 1.0,
        },
        Update::Attractor {
            position: v(0.0, -30.0, 0.0),
            strength: 400.0,
            falloff: Falloff::InverseSquare,
            softening: 1.0,
        },
    ]
}

#[test]
fn no_particle_is_ever_behind_a_tilted_unnormalised_plane_in_a_storm() {
    // The plane 3x + 4y - 2z + 6 = 0 scaled by 7.5, so the normal has
    // length about 40: the signed distance must be worked out by the reader.
    // Every force pushes at once, the attractor sits behind the plane, the
    // particles are balls, and the frames are ragged.
    let mut rng = Rng::new(4242);
    let normal = v(3.0, 4.0, -2.0) * 7.5;
    let constant = 6.0 * 7.5;
    let n_len = (d3(normal).iter().map(|c| c * c).sum::<f64>()).sqrt();
    let distance = |x: Vector3| {
        let (n, x) = (d3(normal), d3(x));
        (n[0] * x[0] + n[1] * x[1] + n[2] * x[2] + constant as f64) / n_len
    };
    for (restitution, radius_scale) in [(0.0f32, 0.0f32), (0.6, 0.5), (1.0, 2.0)] {
        let mut update = storm();
        update.push(Update::Collide(Collision {
            collider: Collider::Plane(Plane::new(normal, constant)),
            restitution,
            friction: 0.1,
            radius_scale,
            kill: false,
        }));
        let size = 0.2f32;
        let effect = Effect {
            capacity: 4000,
            spawn: vec![Spawn::Rate {
                rate: 200.0,
                start: 0.0,
                duration: None,
            }],
            init: vec![
                Init::Position(Shape::Sphere {
                    center: v(0.0, 6.0, 0.0),
                    radius: 2.0,
                    inner_radius: 0.0,
                }),
                Init::Velocity(Velocity::Cone {
                    axis: v(0.0, -1.0, 0.0),
                    angle: 1.0,
                    speed_min: 5.0,
                    speed_max: 60.0,
                }),
                Init::Lifetime { min: 2.0, max: 5.0 },
                Init::Size {
                    min: size,
                    max: size,
                },
            ],
            update,
            render: Render::default(),
        };
        let mut without = effect.clone();
        without.update.pop();
        for frames in schedules(&mut rng, 2.5) {
            let mut sim = Simulation::new(effect.clone(), 8).unwrap();
            let mut free = Simulation::new(without.clone(), 8).unwrap();
            let (mut checked, mut touching, mut escaped) = (0u32, 0u32, 0u32);
            for &dt in &frames {
                sim.step(dt).unwrap();
                free.step(dt).unwrap();
                for (_, p) in sim.particles().iter() {
                    let gap = distance(p.position) - (size * radius_scale) as f64;
                    let scale = 1.0 + p.position.length() as f64;
                    assert!(
                        gap > -4e-6 * scale,
                        "restitution {restitution}: {gap} behind the plane at {:?}",
                        p.position
                    );
                    assert!(p.position.length().is_finite() && p.velocity.length().is_finite());
                    touching += (gap < 1e-4 * scale) as u32;
                    checked += 1;
                }
                escaped += free
                    .particles()
                    .iter()
                    .filter(|(_, p)| distance(p.position) < -1.0)
                    .count() as u32;
            }
            assert!(checked > 4_000);
            // The test has teeth: many contacts, and without the collider
            // the same particles go far through.
            assert!(touching > 100, "{touching} contacts");
            assert!(escaped > 1_000, "{escaped} escapes without the plane");
        }
    }
}

#[test]
fn a_wedge_of_two_planes_holds_particles_in_both() {
    // Two floors meeting in a V. Resolving one contact can push into the
    // other; the particle must still end every step in front of both.
    let mut rng = Rng::new(606);
    let planes = [
        Plane::new(v(1.0, 1.0, 0.0), 0.0),
        Plane::new(v(-1.0, 1.0, 0.0), 0.0),
    ];
    for obtuse in [false, true] {
        // The second wedge is sharper than a right angle: normals (1, 0.3)
        // and (-1, 0.3), where one correction really does undo the other.
        let planes = if obtuse {
            [
                Plane::new(v(1.0, 0.3, 0.0), 0.0),
                Plane::new(v(-1.0, 0.3, 0.0), 0.0),
            ]
        } else {
            planes
        };
        let mut update = vec![Update::Gravity(v(0.0, -30.0, 0.0))];
        for plane in planes {
            update.push(Update::Collide(Collision {
                collider: Collider::Plane(plane),
                restitution: 0.3,
                friction: 0.0,
                radius_scale: 0.0,
                kill: false,
            }));
        }
        let effect = Effect {
            capacity: 2000,
            spawn: vec![Spawn::Rate {
                rate: 300.0,
                start: 0.0,
                duration: None,
            }],
            init: vec![
                Init::Position(Shape::Box(Box3::new(v(-0.5, 3.0, -1.0), v(0.5, 4.0, 1.0)))),
                Init::Velocity(Velocity::Box {
                    min: v(-8.0, -20.0, -1.0),
                    max: v(8.0, 0.0, 1.0),
                }),
                Init::Lifetime { min: 3.0, max: 3.0 },
            ],
            update,
            render: Render::default(),
        };
        for frames in schedules(&mut rng, 3.0) {
            let mut sim = Simulation::new(effect.clone(), 2).unwrap();
            let mut checked = 0;
            for &dt in &frames {
                sim.step(dt).unwrap();
                for (_, p) in sim.particles().iter() {
                    for plane in &planes {
                        let len = plane.normal.length();
                        let gap = (plane.normal.dot(p.position) + plane.constant) / len;
                        assert!(
                            gap > -1e-4 * (1.0 + p.position.length()),
                            "sharp {obtuse}: {gap} behind {:?} at {:?}",
                            plane.normal,
                            p.position
                        );
                    }
                    checked += 1;
                }
            }
            assert!(checked > 5_000);
        }
    }
}

#[test]
fn the_wedge_rule_is_the_same_in_the_shader() {
    // Particles driven into the corner of a sharp V, one step each, through
    // the generated vfx_update and through update_particle. Some of them
    // must have taken the way back to where the step began, or the rule
    // was never exercised.
    use interp::{Interp, Value};
    let mut update = vec![Update::Gravity(v(0.0, -30.0, 0.0))];
    for normal in [v(1.0, 0.3, 0.0), v(-1.0, 0.3, 0.0)] {
        update.push(Update::Collide(Collision {
            collider: Collider::Plane(Plane::new(normal, 0.0)),
            restitution: 0.3,
            friction: 0.0,
            radius_scale: 0.5,
            kill: false,
        }));
    }
    update.push(Update::Collide(Collision {
        collider: Collider::Sphere {
            sphere: Sphere::new(v(0.0, 3.0, 0.0), 1.0),
            inside: false,
        },
        restitution: 0.5,
        friction: 0.0,
        radius_scale: 0.5,
        kill: false,
    }));
    let effect = Effect {
        update,
        ..Effect::default()
    };
    let shader = Interp::new(&gpu::compile(&effect).unwrap().source);
    assert!(shader.has("vfx_breach"));
    let mut rng = Rng::new(12);
    let mut returned = 0;
    for _ in 0..3000 {
        // Start inside the V, above both planes.
        let y = rng.range(0.2, 4.0);
        let half = 0.3 * y * 0.9;
        let position = v(rng.range(-half, half), y, rng.range(-1.0, 1.0));
        let p = Particle {
            position,
            velocity: v(rng.range(-30.0, 30.0), rng.range(-60.0, 5.0), 0.0),
            lifetime: 10.0,
            size: 0.01,
            base_size: 0.01,
            tag: 1,
            ..Particle::DEAD
        };
        let dt = rng.range(0.001, 0.1);
        let cpu = update_particle(&effect, p, dt, 0.0);
        let gpu = shader
            .call(
                "vfx_update",
                &[Value::particle(&p), Value::F32(dt), Value::F32(0.0)],
            )
            .to_particle();
        assert!(
            (cpu.position - gpu.position).length() < 1e-4 * (1.0 + cpu.position.length())
                && (cpu.velocity - gpu.velocity).length() < 1e-4 * (1.0 + cpu.velocity.length()),
            "{cpu:?}\n{gpu:?}"
        );
        returned += (cpu.position == position) as u32;
    }
    assert!(returned > 30, "only {returned} particles were sent back");
}

#[test]
fn a_long_frame_keeps_exactly_the_births_still_young_enough() {
    // Ten seconds in one step at 1000 a second with half a second to live:
    // 10000 births, of which only those born in the last half second are
    // alive, and there is room for exactly those.
    let effect = Effect {
        capacity: 600,
        spawn: vec![Spawn::Rate {
            rate: 1000.0,
            start: 0.0,
            duration: None,
        }],
        init: vec![Init::Lifetime { min: 0.5, max: 0.5 }],
        ..Effect::default()
    };
    let mut sim = Simulation::new(effect, 1).unwrap();
    let report = sim.step(10.0).unwrap();
    assert_eq!(sim.emitted(), 10_000);
    assert_eq!(report.dropped, 0);
    let mut alive: Vec<u32> = sim.particles().iter().map(|(_, p)| p.index).collect();
    alive.sort_unstable();
    // Particle j is born at (j + 1) / 1000 and alive while 10 - that < 0.5:
    // j from 9500 to 9999, give or take the one on the boundary.
    assert!((499..=501).contains(&alive.len()), "{} alive", alive.len());
    assert_eq!(*alive.last().unwrap(), 9999);
    assert!(alive.windows(2).all(|w| w[1] == w[0] + 1));
    assert_eq!(report.spawned as usize, alive.len());
    assert_eq!(report.died as usize, 10_000 - alive.len());
    for (_, p) in sim.particles().iter() {
        let age = 10.0 - (p.index + 1) as f64 / 1000.0;
        assert!((p.age as f64 - age).abs() < 1e-5);
    }
}

#[test]
fn a_burst_of_billions_that_all_die_at_birth_costs_a_frame_not_an_hour() {
    // Every newborn is inside the kill volume, so none ever fills a slot
    // and the store never says "full". The frame must still end.
    let effect = Effect {
        capacity: 100,
        spawn: vec![Spawn::Burst {
            time: 0.0,
            count: u32::MAX,
            interval: 0.0,
            cycles: 1,
        }],
        init: vec![],
        update: vec![Update::Kill {
            volume: Volume::Sphere(Sphere::new(Vector3::ZERO, 1.0)),
            invert: false,
        }],
        render: Render::default(),
    };
    let mut sim = Simulation::new(effect, 1).unwrap();
    let report = sim.step(0.5).unwrap();
    assert_eq!(sim.emitted(), u32::MAX as u64);
    assert_eq!((report.spawned, report.alive), (0, 0));
    assert_eq!(report.died as u64 + report.dropped as u64, u32::MAX as u64);
    assert!(report.died <= 100);
}

#[test]
fn extreme_but_valid_effects_never_produce_a_nan() {
    // Fields at the edge of what validation accepts: whatever else happens,
    // a particle must not turn into NaN, which would poison every later
    // step and every mesh built from it.
    let cases: Vec<Vec<Update>> = vec![
        vec![
            Update::Gravity(v(0.0, -10.0, 0.0)),
            Update::Drag {
                linear: f32::MAX,
                quadratic: 0.0,
            },
        ],
        vec![
            Update::Gravity(v(0.0, -10.0, 0.0)),
            Update::Drag {
                linear: f32::MAX,
                quadratic: 0.0,
            },
            Update::Drag {
                linear: f32::MAX,
                quadratic: 0.0,
            },
        ],
        vec![
            Update::Gravity(v(0.0, -10.0, 0.0)),
            Update::Drag {
                linear: 0.0,
                quadratic: f32::MAX,
            },
        ],
        vec![
            Update::Gravity(v(0.0, -10.0, 0.0)),
            Update::Drag {
                linear: 1e30,
                quadratic: 1e30,
            },
        ],
    ];
    for update in cases {
        let effect = Effect {
            capacity: 16,
            spawn: vec![Spawn::Burst {
                time: 0.0,
                count: 16,
                interval: 0.0,
                cycles: 1,
            }],
            init: vec![
                Init::Velocity(Velocity::Box {
                    min: v(-1e20, -5.0, -5.0),
                    max: v(1e20, 5.0, 5.0),
                }),
                Init::Lifetime { min: 1e9, max: 1e9 },
            ],
            update: update.clone(),
            render: Render::default(),
        };
        let mut sim = Simulation::new(effect, 1).unwrap();
        for dt in [0.0f32, 1e-3, 0.0, 1.0 / 60.0, 5.0, 1e6, 0.0] {
            sim.step(dt).unwrap();
            for (_, p) in sim.particles().iter() {
                let all = [d3(p.position), d3(p.velocity)].concat();
                assert!(
                    all.iter().all(|c| !c.is_nan()),
                    "{update:?} after dt {dt}: {p:?}"
                );
            }
        }
        assert_eq!(sim.particles().alive(), 16);
    }
}

#[test]
fn the_per_particle_functions_survive_a_description_that_was_never_validated() {
    // spawn_particle and update_particle are public and take any Effect.
    // Garbage in may give garbage out, but not a hang or a panic.
    let effect = Effect {
        capacity: 0,
        spawn: vec![],
        init: vec![
            Init::Position(Shape::Cone {
                apex: Vector3::ZERO,
                axis: Vector3::ZERO,
                angle: f32::NAN,
                near: 5.0,
                far: -1.0,
            }),
            Init::Velocity(Velocity::Radial {
                origin: Vector3::ZERO,
                speed_min: f32::INFINITY,
                speed_max: 0.0,
            }),
            Init::Lifetime { min: 5.0, max: 5.0 },
        ],
        update: vec![
            Update::Turbulence {
                strength: 1.0,
                frequency: 1.0,
                octaves: u32::MAX,
                scroll: Vector3::ZERO,
            },
            Update::SizeOverLife(Curve { keys: vec![] }),
            Update::ColorOverLife(Gradient {
                keys: vec![(f32::NAN, [0.0; 4]), (0.5, [1.0; 4]), (0.5, [2.0; 4])],
            }),
            Update::Collide(Collision {
                collider: Collider::Plane(Plane::new(Vector3::ZERO, f32::NAN)),
                restitution: -1.0,
                friction: 9.0,
                radius_scale: -3.0,
                kill: false,
            }),
            Update::Kill {
                volume: Volume::Sphere(Sphere::new(Vector3::ZERO, -1.0)),
                invert: false,
            },
        ],
        render: Render::default(),
    };
    assert!(effect.validate().is_err());
    let p = spawn_particle(&effect, 1, 0, 0);
    let _ = update_particle(&effect, p, 0.1, 0.0);
    // The octave count is the part that could have hung: 2^32 noise lookups.
    let a = kernel::turbulence(v(0.1, 0.2, 0.3), 0.0, 1.0, 1.0, u32::MAX, Vector3::ZERO);
    let b = kernel::turbulence(v(0.1, 0.2, 0.3), 0.0, 1.0, 1.0, 4, Vector3::ZERO);
    assert_eq!(a, b);
}

#[test]
fn buffer_sizes_do_not_follow_a_wild_batch_count() {
    // params_bytes is public and takes the batch count from the caller; a
    // wild one must not turn into a 128 GB allocation.
    let plan = SpawnClock::new(&[]).advance(0.1);
    let bytes = gpu::params_bytes(&plan, 1, u32::MAX);
    assert_eq!(bytes.len(), gpu::params_size(MAX_SPAWNERS as u32));
    assert_eq!(
        gpu::params_size(u32::MAX),
        gpu::params_size(MAX_SPAWNERS as u32)
    );
    assert_eq!(gpu::params_size(3), 16 + 32 * 3);
}

/// A random effect from every kind of module with random fields.
fn random_effect(rng: &mut Rng) -> Effect {
    let s = |rng: &mut Rng| {
        // Magnitudes from tiny to huge, either sign, the odd exact zero.
        if rng.chance(0.1) {
            0.0
        } else {
            let mag = 10.0f32.powf(rng.range(-6.0, 6.0));
            if rng.chance(0.5) {
                mag
            } else {
                -mag
            }
        }
    };
    let pos = |rng: &mut Rng| s(rng).abs();
    let vec = |rng: &mut Rng| Vector3::new(s(rng), s(rng), s(rng));
    let axis = |rng: &mut Rng| rng.on_sphere() * 10.0f32.powf(rng.range(-3.0, 3.0));
    let range = |rng: &mut Rng| {
        let (a, b) = (pos(rng), pos(rng));
        (a.min(b), a.max(b))
    };
    let boxed = |rng: &mut Rng| {
        let (a, b) = (vec(rng), vec(rng));
        Box3::new(
            v(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            v(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        )
    };
    let mut e = Effect {
        capacity: 1 + rng.below(5000) as u32,
        ..Effect::default()
    };
    for _ in 0..rng.below(4) {
        e.spawn.push(if rng.chance(0.5) {
            Spawn::Rate {
                rate: pos(rng),
                start: s(rng),
                duration: rng.chance(0.5).then(|| pos(rng)),
            }
        } else {
            Spawn::Burst {
                time: s(rng),
                count: rng.next_u32(),
                interval: pos(rng) + 1e-6,
                cycles: rng.below(4) as u32,
            }
        });
    }
    for _ in 0..rng.below(7) {
        let m = match rng.below(13) {
            0 => Init::Position(Shape::Point(vec(rng))),
            1 => {
                let (inner_radius, radius) = range(rng);
                Init::Position(Shape::Sphere {
                    center: vec(rng),
                    radius,
                    inner_radius,
                })
            }
            2 => Init::Position(Shape::Box(boxed(rng))),
            3 => {
                let (near, far) = range(rng);
                Init::Position(Shape::Cone {
                    apex: vec(rng),
                    axis: axis(rng),
                    angle: rng.range(0.0, std::f32::consts::PI),
                    near,
                    far,
                })
            }
            4 => {
                let (inner_radius, radius) = range(rng);
                Init::Position(Shape::Disc {
                    center: vec(rng),
                    normal: axis(rng),
                    radius,
                    inner_radius,
                })
            }
            5 => Init::Position(Shape::Line {
                start: vec(rng),
                end: vec(rng),
            }),
            6 => Init::Velocity(Velocity::Box {
                min: vec(rng),
                max: vec(rng),
            }),
            7 => Init::Velocity(Velocity::Cone {
                axis: axis(rng),
                angle: rng.range(0.0, std::f32::consts::PI),
                speed_min: s(rng),
                speed_max: s(rng),
            }),
            8 => Init::Velocity(Velocity::Radial {
                origin: vec(rng),
                speed_min: s(rng),
                speed_max: s(rng),
            }),
            9 => {
                let (min, max) = range(rng);
                Init::Lifetime { min, max }
            }
            10 => Init::Color {
                min: [s(rng), s(rng), s(rng), s(rng)],
                max: [s(rng), s(rng), s(rng), s(rng)],
            },
            _ => {
                let (min, max) = range(rng);
                Init::Size { min, max }
            }
        };
        e.init.push(m);
    }
    for _ in 0..rng.below(9) {
        let collision = |rng: &mut Rng, collider| {
            Update::Collide(Collision {
                collider,
                restitution: pos(rng),
                friction: rng.f32(),
                radius_scale: pos(rng),
                kill: rng.chance(0.3),
            })
        };
        let m = match rng.below(14) {
            0 => Update::Gravity(vec(rng)),
            1 => Update::Drag {
                linear: pos(rng),
                quadratic: pos(rng),
            },
            2 => Update::Turbulence {
                strength: s(rng),
                frequency: s(rng),
                octaves: 1 + rng.below(4) as u32,
                scroll: vec(rng),
            },
            3 => Update::Vortex {
                center: vec(rng),
                axis: axis(rng),
                strength: s(rng),
                pull: s(rng),
            },
            4 => Update::Attractor {
                position: vec(rng),
                strength: s(rng),
                falloff: if rng.chance(0.5) {
                    Falloff::Constant
                } else {
                    Falloff::InverseSquare
                },
                softening: pos(rng),
            },
            5 => {
                let plane = Plane::new(axis(rng), s(rng));
                collision(rng, Collider::Plane(plane))
            }
            6 => {
                let sphere = Sphere::new(vec(rng), pos(rng));
                let inside = rng.chance(0.5);
                collision(rng, Collider::Sphere { sphere, inside })
            }
            7 => Update::Kill {
                volume: Volume::Box(boxed(rng)),
                invert: rng.chance(0.5),
            },
            8 => Update::Kill {
                volume: Volume::Sphere(Sphere::new(vec(rng), pos(rng))),
                invert: rng.chance(0.5),
            },
            9 => Update::Kill {
                volume: Volume::HalfSpace(Plane::new(axis(rng), s(rng))),
                invert: rng.chance(0.5),
            },
            10 | 11 => {
                let mut t = 0.0f32;
                let keys = (0..1 + rng.below(6))
                    .map(|_| {
                        // Repeated times now and then: steps.
                        if rng.chance(0.7) {
                            t += rng.f32() * 0.4;
                        }
                        (t, [s(rng), s(rng), s(rng), s(rng)])
                    })
                    .collect();
                Update::ColorOverLife(Gradient { keys })
            }
            _ => {
                let mut t = -0.2f32;
                let keys = (0..1 + rng.below(6))
                    .map(|_| {
                        if rng.chance(0.7) {
                            t += rng.f32() * 0.4;
                        }
                        (t, s(rng))
                    })
                    .collect();
                Update::SizeOverLife(Curve { keys })
            }
        };
        e.update.push(m);
    }
    e.render = Render {
        mode: match rng.below(3) {
            0 => RenderMode::Billboard,
            1 => RenderMode::Stretched {
                velocity_scale: s(rng),
            },
            _ => RenderMode::Ribbon,
        },
        blend: if rng.chance(0.5) {
            Blend::Additive
        } else {
            Blend::Alpha
        },
        sorted: rng.chance(0.5),
    };
    e
}

#[test]
fn four_hundred_random_effects_compile_to_wgsl_that_naga_accepts() {
    // Not the tidy subsets of the crate's own list: random counts of random
    // modules in random order with fields from 1e-6 to 1e6 of either sign.
    // interp::parse panics with naga's message if a shader does not parse
    // or validate.
    let mut rng = Rng::new(0x5EED);
    let mut modules = 0;
    for i in 0..400u32 {
        let effect = random_effect(&mut rng);
        assert_eq!(effect.validate(), Ok(()), "effect {i}: {effect:?}");
        modules += effect.init.len() + effect.update.len();
        let kernel = gpu::compile(&effect).unwrap();
        interp::parse(&kernel.source);
        if let Some(shader) = gpu::compile_render(&effect).unwrap() {
            interp::parse(&shader.source);
        } else {
            assert_eq!(effect.render.mode, RenderMode::Ribbon);
        }
        // The CPU runs the same description without a panic or a NaN-born
        // hang, for a few ragged frames. Bursts of billions fill the store
        // and stop there.
        let mut sim = Simulation::new(effect, i).unwrap();
        for dt in [0.0f32, 0.016, 0.1, 0.004] {
            let report = sim.step(dt).unwrap();
            assert_eq!(report.alive, sim.particles().iter().count() as u32);
        }
    }
    assert!(modules > 2000);
}

#[test]
fn random_effects_run_the_same_in_the_shader_and_on_the_cpu() {
    // The crate's equivalence tests use its own list of modules; these are
    // random ones of moderate size, so a formula that only agrees for the
    // listed fields would show. vfx_spawn and one vfx_update per particle,
    // interpreted from the generated WGSL, against the CPU.
    use interp::{Interp, Value};
    let mut rng = Rng::new(0xE0);
    let near = |a: f32, b: f32, scale: f32| {
        (a - b).abs() <= 2e-4 * (scale + a.abs().max(b.abs())) || (a.is_nan() && b.is_nan())
    };
    let (mut compared, mut alive_after) = (0, 0);
    for i in 0..60u32 {
        let mut effect = random_effect(&mut rng);
        // Keep the numbers where f32 rounding differences stay small and
        // comparable: this test is about formulas, not overflow.
        let tame = |x: f32| x.clamp(-50.0, 50.0);
        let tame3 = |p: Vector3| v(tame(p.x), tame(p.y), tame(p.z));
        for m in &mut effect.init {
            match m {
                Init::Position(Shape::Point(p)) => *p = tame3(*p),
                Init::Position(Shape::Sphere {
                    center,
                    radius,
                    inner_radius,
                }) => {
                    *center = tame3(*center);
                    *radius = tame(*radius);
                    *inner_radius = tame(*inner_radius);
                }
                Init::Position(Shape::Box(b)) => *b = Box3::new(tame3(b.min), tame3(b.max)),
                Init::Position(Shape::Cone {
                    apex, near, far, ..
                }) => {
                    *apex = tame3(*apex);
                    *near = tame(*near);
                    *far = tame(*far);
                }
                Init::Position(Shape::Disc {
                    center,
                    radius,
                    inner_radius,
                    ..
                }) => {
                    *center = tame3(*center);
                    *radius = tame(*radius);
                    *inner_radius = tame(*inner_radius);
                }
                Init::Position(Shape::Line { start, end }) => {
                    *start = tame3(*start);
                    *end = tame3(*end);
                }
                Init::Velocity(Velocity::Box { min, max }) => {
                    *min = tame3(*min);
                    *max = tame3(*max);
                }
                Init::Velocity(Velocity::Cone {
                    speed_min,
                    speed_max,
                    ..
                }) => {
                    *speed_min = tame(*speed_min);
                    *speed_max = tame(*speed_max);
                }
                Init::Velocity(Velocity::Radial {
                    origin,
                    speed_min,
                    speed_max,
                }) => {
                    *origin = tame3(*origin);
                    *speed_min = tame(*speed_min);
                    *speed_max = tame(*speed_max);
                }
                Init::Lifetime { min, max } => {
                    *min = min.clamp(0.5, 50.0);
                    *max = max.clamp(0.5, 50.0).max(*min);
                }
                Init::Color { min, max } => {
                    *min = min.map(tame);
                    *max = max.map(tame);
                }
                Init::Size { min, max } => {
                    *min = tame(*min);
                    *max = tame(*max);
                }
            }
        }
        for m in &mut effect.update {
            match m {
                Update::Gravity(g) => *g = tame3(*g),
                Update::Drag { linear, quadratic } => {
                    *linear = tame(*linear);
                    *quadratic = tame(*quadratic);
                }
                Update::Turbulence {
                    strength,
                    frequency,
                    scroll,
                    ..
                } => {
                    *strength = tame(*strength);
                    // Noise is only smooth within a cell: a huge frequency
                    // turns a last-bit difference in x into another cell.
                    *frequency = frequency.clamp(-2.0, 2.0);
                    *scroll = tame3(*scroll);
                }
                Update::Vortex {
                    center,
                    strength,
                    pull,
                    ..
                } => {
                    *center = tame3(*center);
                    *strength = tame(*strength);
                    *pull = tame(*pull);
                }
                Update::Attractor {
                    position,
                    strength,
                    softening,
                    ..
                } => {
                    *position = tame3(*position);
                    *strength = tame(*strength);
                    *softening = softening.clamp(0.1, 50.0);
                }
                Update::Collide(c) => {
                    c.restitution = tame(c.restitution);
                    c.radius_scale = c.radius_scale.min(2.0);
                    match &mut c.collider {
                        Collider::Plane(p) => p.constant = tame(p.constant),
                        Collider::Sphere { sphere, .. } => {
                            *sphere = Sphere::new(tame3(sphere.center), tame(sphere.radius));
                        }
                    }
                }
                Update::Kill { volume, .. } => match volume {
                    Volume::Box(b) => *b = Box3::new(tame3(b.min), tame3(b.max)),
                    Volume::Sphere(s) => *s = Sphere::new(tame3(s.center), tame(s.radius)),
                    Volume::HalfSpace(p) => p.constant = tame(p.constant),
                },
                Update::ColorOverLife(g) => {
                    for k in &mut g.keys {
                        k.1 = k.1.map(tame);
                    }
                }
                Update::SizeOverLife(c) => {
                    for k in &mut c.keys {
                        k.1 = tame(k.1);
                    }
                }
            }
        }
        assert_eq!(effect.validate(), Ok(()));
        let kernel = gpu::compile(&effect).unwrap();
        let shader = Interp::new(&kernel.source);
        for index in 0..40u32 {
            let seed = i * 1000 + 7;
            let cpu_born = spawn_particle(&effect, seed, 2, index);
            let gpu_born = shader.call(
                "vfx_spawn",
                &[Value::U32(seed), Value::U32(2), Value::U32(index)],
            );
            let dt = rng.range(0.0, 0.08);
            let time = rng.range(0.0, 20.0);
            let cpu = update_particle(&effect, cpu_born, dt, time);
            let gpu = shader
                .call("vfx_update", &[gpu_born, Value::F32(dt), Value::F32(time)])
                .to_particle();
            assert_eq!(
                (gpu.tag, gpu.index),
                (cpu.tag, cpu.index),
                "effect {i} particle {index}: {effect:?}\n{gpu:?}\n{cpu:?}"
            );
            let scale = 1.0 + cpu.position.length() + cpu.velocity.length();
            let pairs = [
                (gpu.position.x, cpu.position.x),
                (gpu.position.y, cpu.position.y),
                (gpu.position.z, cpu.position.z),
                (gpu.velocity.x, cpu.velocity.x),
                (gpu.velocity.y, cpu.velocity.y),
                (gpu.velocity.z, cpu.velocity.z),
                (gpu.age, cpu.age),
                (gpu.lifetime, cpu.lifetime),
                (gpu.size, cpu.size),
                (gpu.base_size, cpu.base_size),
                (gpu.color[0], cpu.color[0]),
                (gpu.color[1], cpu.color[1]),
                (gpu.color[2], cpu.color[2]),
                (gpu.color[3], cpu.color[3]),
            ];
            for (k, (g, c)) in pairs.into_iter().enumerate() {
                assert!(
                    near(g, c, scale),
                    "effect {i} particle {index} field {k}: gpu {g} cpu {c}\n{effect:?}"
                );
            }
            compared += 1;
            alive_after += cpu.is_alive() as u32;
        }
    }
    assert_eq!(compared, 2400);
    assert!(alive_after > 600, "only {alive_after} lived to be compared");
}
