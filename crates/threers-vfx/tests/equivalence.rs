//! The WGSL the GPU back end writes computes what the CPU back end computes.
//!
//! Each test runs functions of a generated shader in the interpreter of
//! `tests/interp` and the CPU's function on the same inputs. Integer results
//! must be equal; floating-point ones must agree to a few parts in a
//! million, which is what is left when the same operations run in the same
//! order and only `exp`, `sin`, `pow` and constant folding may round
//! differently. A formula that differed — a missing factor, a swapped
//! argument, Euler in place of the exact step — is off by parts in ten.

mod common;
mod interp;

use common::*;
use interp::{Interp, Value};
use threers_math::{Rng, Vector3};
use threers_vfx::collide::{self, Response};
use threers_vfx::*;

/// Relative to the size of the numbers, with an absolute floor.
fn close(a: f32, b: f32) -> bool {
    a == b || (a - b).abs() <= 2e-5 * (1.0 + a.abs().max(b.abs()))
}

fn close3(a: Vector3, b: Vector3) -> bool {
    close(a.x, b.x) && close(a.y, b.y) && close(a.z, b.z)
}

fn same_particle(gpu: &Particle, cpu: &Particle) -> bool {
    gpu.tag == cpu.tag
        && gpu.index == cpu.index
        && close3(gpu.position, cpu.position)
        && close3(gpu.velocity, cpu.velocity)
        && close(gpu.age, cpu.age)
        && close(gpu.lifetime, cpu.lifetime)
        && close(gpu.size, cpu.size)
        && close(gpu.base_size, cpu.base_size)
        && (0..4).all(|k| {
            close(gpu.color[k], cpu.color[k]) && close(gpu.base_color[k], cpu.base_color[k])
        })
}

fn shader(effect: &Effect) -> Interp {
    Interp::new(
        &gpu::compile(effect)
            .expect("a valid effect compiles")
            .source,
    )
}

/// A shader with every helper in it, noise included.
fn full_shader() -> Interp {
    shader(&kitchen_sink())
}

fn vec(rng: &mut Rng, scale: f32) -> Vector3 {
    Vector3::new(
        rng.range(-scale, scale),
        rng.range(-scale, scale),
        rng.range(-scale, scale),
    )
}

fn f(x: f32) -> Value {
    Value::F32(x)
}

fn random_particle(rng: &mut Rng) -> Particle {
    let base_size = rng.range(0.01, 1.0);
    let base_color = [rng.f32(), rng.f32(), rng.f32(), rng.f32()];
    Particle {
        position: vec(rng, 6.0),
        velocity: vec(rng, 12.0),
        age: rng.range(0.0, 1.0),
        lifetime: rng.range(0.5, 3.0),
        color: base_color,
        base_color,
        size: base_size * rng.range(0.2, 1.5),
        base_size,
        index: rng.next_u32(),
        tag: 1 + rng.below(3) as u32,
    }
}

#[test]
fn the_hash_is_bit_for_bit_the_same() {
    let s = full_shader();
    let mut rng = Rng::new(1);
    for i in 0..3000u32 {
        let x = if i < 1000 { i } else { rng.next_u32() };
        assert_eq!(s.call("vfx_pcg", &[Value::U32(x)]).u32(), hash::pcg(x));
        let (seed, spawner, channel) =
            (rng.next_u32(), rng.below(64) as u32, rng.below(256) as u32);
        let key = s
            .call(
                "vfx_key",
                &[Value::U32(seed), Value::U32(spawner), Value::U32(x)],
            )
            .u32();
        assert_eq!(key, hash::particle_key(seed, spawner, x));
        let r = s
            .call("vfx_rand", &[Value::U32(key), Value::U32(channel)])
            .f32();
        assert_eq!(r.to_bits(), hash::rand(key, channel).to_bits());
    }
}

#[test]
fn the_integrator_helpers_agree() {
    let s = full_shader();
    let mut z = 0.0f32;
    while z < 60.0 {
        assert!(
            close(s.call("vfx_phi1", &[f(z)]).f32(), kernel::phi1(z)),
            "phi1({z})"
        );
        assert!(
            close(s.call("vfx_phi2", &[f(z)]).f32(), kernel::phi2(z)),
            "phi2({z})"
        );
        z = z * 1.13 + 1e-4;
    }
    let mut rng = Rng::new(2);
    for _ in 0..500 {
        let v = vec(&mut rng, 3.0);
        assert!(close3(
            s.call("vfx_unit", &[Value::vec3(v)]).to_vec3(),
            kernel::unit(v)
        ));
    }
    assert_eq!(
        s.call("vfx_unit", &[Value::vec3(Vector3::ZERO)]).to_vec3(),
        Vector3::ZERO
    );
}

#[test]
fn the_shapes_agree() {
    let s = full_shader();
    let mut rng = Rng::new(3);
    for _ in 0..500 {
        let n = rng.on_sphere();
        let (t, b) = kernel::basis(n);
        let (cos_angle, u0, u1, u2) = (rng.range(-1.0, 1.0), rng.f32(), rng.f32(), rng.f32());
        let args = [
            Value::vec3(t),
            Value::vec3(b),
            Value::vec3(n),
            f(cos_angle),
            f(u0),
            f(u1),
        ];
        assert!(close3(
            s.call("vfx_cap", &args).to_vec3(),
            shapes::cap(t, b, n, cos_angle, u0, u1)
        ));

        let (inner, outer) = (rng.range(0.0, 2.0), rng.range(2.0, 5.0));
        let shell = s
            .call("vfx_shell_radius", &[f(inner), f(outer), f(u0)])
            .f32();
        assert!(close(shell, shapes::shell_radius(inner, outer, u0)));
        let ring = s
            .call("vfx_ring_radius", &[f(inner), f(outer), f(u0)])
            .f32();
        assert!(close(ring, shapes::ring_radius(inner, outer, u0)));

        let (lo, hi, c) = (vec(&mut rng, 4.0), vec(&mut rng, 4.0), vec(&mut rng, 4.0));
        let boxed = s
            .call(
                "vfx_in_box",
                &[Value::vec3(lo), Value::vec3(hi), f(u0), f(u1), f(u2)],
            )
            .to_vec3();
        assert!(close3(boxed, shapes::in_box(lo, hi, u0, u1, u2)));
        let args = [
            Value::vec3(c),
            Value::vec3(t),
            Value::vec3(b),
            f(inner),
            f(outer),
            f(u0),
            f(u1),
        ];
        assert!(close3(
            s.call("vfx_in_disc", &args).to_vec3(),
            shapes::in_disc(c, t, b, inner, outer, u0, u1)
        ));
        assert!(close(
            s.call("vfx_mix", &[f(inner), f(outer), f(u2)]).f32(),
            shapes::mix(inner, outer, u2)
        ));
    }
}

#[test]
fn the_forces_agree() {
    let s = full_shader();
    let mut rng = Rng::new(4);
    for _ in 0..500 {
        let (x, at, axis) = (vec(&mut rng, 5.0), vec(&mut rng, 5.0), rng.on_sphere());
        let (strength, pull, soft2) = (
            rng.range(-4.0, 4.0),
            rng.range(-2.0, 2.0),
            rng.range(0.0, 1.0),
        );
        let args = [
            Value::vec3(x),
            Value::vec3(at),
            Value::vec3(axis),
            f(strength),
            f(pull),
        ];
        assert!(close3(
            s.call("vfx_vortex", &args).to_vec3(),
            kernel::vortex(x, at, axis, strength, pull)
        ));
        let args = [Value::vec3(x), Value::vec3(at), f(strength), f(soft2)];
        let constant = s.call("vfx_attract_constant", &args).to_vec3();
        assert!(close3(
            constant,
            kernel::attract_constant(x, at, strength, soft2)
        ));
        let inverse = s.call("vfx_attract_inverse_square", &args).to_vec3();
        assert!(close3(
            inverse,
            kernel::attract_inverse_square(x, at, strength, soft2)
        ));
    }
}

#[test]
fn the_noise_agrees() {
    let s = full_shader();
    let mut rng = Rng::new(5);
    for i in 0..400 {
        // Mostly ordinary points; some on lattice planes and far out, where
        // floor and the integer wrap matter.
        let mut p = vec(&mut rng, 30.0);
        if i % 7 == 0 {
            p.y = p.y.round();
        }
        if i % 11 == 0 {
            p = p * 1.0e5;
        }
        let salt = rng.next_u32();
        let gpu = s
            .call("vfx_noise", &[Value::vec3(p), Value::U32(salt)])
            .to_vec4();
        let cpu = noise::noise(p, salt);
        assert!(
            (0..4).all(|k| close(gpu[k], cpu[k])),
            "noise at {p:?}: {gpu:?} vs {cpu:?}"
        );
        assert!(
            close3(
                s.call("vfx_curl", &[Value::vec3(p)]).to_vec3(),
                noise::curl(p)
            ),
            "curl at {p:?}"
        );
    }
}

#[test]
fn the_collisions_agree() {
    let s = full_shader();
    let mut rng = Rng::new(6);
    let (mut plane_hits, mut sphere_hits, mut wall_hits) = (0, 0, 0);
    for i in 0..1500 {
        let p = random_particle(&mut rng);
        let r = Response {
            restitution: rng.range(0.0, 1.0),
            friction: rng.range(0.0, 1.0),
            radius_scale: rng.range(0.0, 0.5),
            kill: i % 5 == 0,
        };
        let tail = [
            f(r.restitution),
            f(r.friction),
            f(r.radius_scale),
            Value::Bool(r.kill),
        ];
        let with = |head: Vec<Value>| -> Vec<Value> {
            head.into_iter().chain(tail.iter().cloned()).collect()
        };

        let (n, c) = (rng.on_sphere(), rng.range(-3.0, 3.0));
        let bounced = s.call(
            "vfx_bounce",
            &[
                Value::vec3(p.velocity),
                Value::vec3(n),
                tail[0].clone(),
                tail[1].clone(),
            ],
        );
        assert!(close3(
            bounced.to_vec3(),
            collide::bounce(p.velocity, n, r.restitution, r.friction)
        ));

        let cpu = collide::collide_plane(p, n, c, r);
        let gpu = s
            .call(
                "vfx_collide_plane",
                &with(vec![Value::particle(&p), Value::vec3(n), f(c)]),
            )
            .to_particle();
        assert!(same_particle(&gpu, &cpu), "plane: {gpu:?} vs {cpu:?}");
        plane_hits += (cpu != p) as u32;

        let (x0, center, radius) = (vec(&mut rng, 6.0), vec(&mut rng, 2.0), rng.range(0.5, 4.0));
        let cpu = collide::collide_sphere(p, x0, center, radius, r);
        let args = with(vec![
            Value::particle(&p),
            Value::vec3(x0),
            Value::vec3(center),
            f(radius),
        ]);
        let gpu = s.call("vfx_collide_sphere", &args).to_particle();
        assert!(same_particle(&gpu, &cpu), "sphere: {gpu:?} vs {cpu:?}");
        sphere_hits += (cpu != p) as u32;

        let wall = rng.range(3.0, 12.0);
        let cpu = collide::contain_sphere(p, center, wall, r);
        let args = with(vec![Value::particle(&p), Value::vec3(center), f(wall)]);
        let gpu = s.call("vfx_contain_sphere", &args).to_particle();
        assert!(same_particle(&gpu, &cpu), "container: {gpu:?} vs {cpu:?}");
        wall_hits += (cpu != p) as u32;
    }
    // Both outcomes of every test were exercised.
    for hits in [plane_hits, sphere_hits, wall_hits] {
        assert!(hits > 150 && hits < 1350, "{hits} of 1500 collided");
    }
}

#[test]
fn a_batch_ages_its_particles_the_same() {
    let s = full_shader();
    let batch = |b: &Batch| {
        Value::Composite(vec![
            Value::U32(b.first),
            Value::U32(b.count),
            Value::U32(b.group),
            Value::U32(0),
            f(b.age0),
            f(b.age_step),
            f(0.0),
            f(0.0),
        ])
    };
    for b in [
        Batch {
            first: 0,
            count: 50,
            group: 1,
            age0: 0.016,
            age_step: -0.001,
        },
        Batch {
            first: 9,
            count: 40,
            group: 8,
            age0: 0.3,
            age_step: -0.11,
        },
        Batch::EMPTY,
    ] {
        for i in 0..50 {
            let gpu = s.call("vfx_batch_age", &[batch(&b), Value::U32(i)]).f32();
            assert_eq!(gpu.to_bits(), b.age(i).to_bits());
        }
    }
}

/// Runs `vfx_spawn` against `spawn_particle` for a few hundred identities.
fn check_spawn(effect: &Effect) {
    let s = shader(effect);
    let mut rng = Rng::new(7);
    for i in 0..150u32 {
        let (seed, spawner) = (rng.next_u32(), rng.below(4) as u32);
        let index = if i < 100 { i } else { rng.next_u32() };
        let gpu = s
            .call(
                "vfx_spawn",
                &[Value::U32(seed), Value::U32(spawner), Value::U32(index)],
            )
            .to_particle();
        let cpu = spawn_particle(effect, seed, spawner, index);
        assert!(
            same_particle(&gpu, &cpu),
            "spawn {index} of {:?}:\n gpu {gpu:?}\n cpu {cpu:?}",
            effect.init
        );
    }
}

#[test]
fn spawning_agrees_for_every_init_module() {
    check_spawn(&Effect::default());
    for module in all_inits() {
        // Radial velocity reads the position, so give it one to read.
        let mut init = vec![Init::Position(shapes()[1])];
        init.push(module);
        check_spawn(&Effect {
            init,
            ..Effect::default()
        });
    }
    check_spawn(&Effect {
        init: all_inits(),
        ..Effect::default()
    });
    let mut reversed = all_inits();
    reversed.reverse();
    check_spawn(&Effect {
        init: reversed,
        ..Effect::default()
    });
    check_spawn(&kitchen_sink());
}

/// Runs `vfx_update` against `update_particle` on random particles and steps.
/// Returns how many of them the step killed.
fn check_update(effect: &Effect, seed: u64, samples: u32) -> u32 {
    let s = shader(effect);
    let mut rng = Rng::new(seed);
    let mut deaths = 0;
    for i in 0..samples {
        let p = random_particle(&mut rng);
        // Frame-sized steps mostly; now and then none, or a long one.
        let dt = match i % 10 {
            0 => 0.0,
            1 => rng.range(0.1, 0.7),
            _ => rng.range(0.001, 0.04),
        };
        let time = rng.range(0.0, 30.0);
        let gpu = s
            .call("vfx_update", &[Value::particle(&p), f(dt), f(time)])
            .to_particle();
        let cpu = update_particle(effect, p, dt, time);
        assert!(
            same_particle(&gpu, &cpu),
            "update of {:?} by {dt}:\n gpu {gpu:?}\n cpu {cpu:?}",
            effect.update
        );
        deaths += !cpu.is_alive() as u32;
    }
    deaths
}

#[test]
fn updating_agrees_for_every_update_module() {
    check_update(&Effect::default(), 8, 100);
    for (k, module) in all_updates().into_iter().enumerate() {
        check_update(
            &Effect {
                update: vec![module],
                ..Effect::default()
            },
            100 + k as u64,
            120,
        );
    }
}

#[test]
fn updating_agrees_for_modules_together() {
    let deaths = check_update(&kitchen_sink(), 9, 400);
    assert!(
        deaths > 20 && deaths < 380,
        "{deaths} of 400 died: both fates should be common"
    );
    // Every variant at once, in both orders.
    let mut e = Effect {
        update: all_updates(),
        ..Effect::default()
    };
    check_update(&e, 10, 150);
    e.update.reverse();
    check_update(&e, 11, 150);
}

/// The compute entry point as the shader has it, with the shader's own
/// `vfx_spawn`, `vfx_update` and `vfx_batch_age` doing the work: slots in
/// order stand in for the race for tickets.
fn gpu_frame(s: &Interp, slots: &mut [Particle], plan: &FramePlan, seed: u32) {
    let total = plan.total();
    let mut tickets = 0u32;
    for slot in slots.iter_mut() {
        if slot.is_alive() {
            *slot = s
                .call(
                    "vfx_update",
                    &[Value::particle(slot), f(plan.dt), f(plan.time)],
                )
                .to_particle();
        } else if total != 0 {
            let ticket = tickets;
            tickets += 1;
            if ticket < total {
                let mut rest = ticket;
                for (k, b) in plan.batches.iter().enumerate() {
                    if rest < b.count {
                        let age = b.age(rest);
                        let args = [
                            Value::U32(seed),
                            Value::U32(k as u32),
                            Value::U32(b.first.wrapping_add(rest)),
                        ];
                        let born = s.call("vfx_spawn", &args);
                        *slot = s
                            .call("vfx_update", &[born, f(age), f(plan.time + plan.dt - age)])
                            .to_particle();
                        break;
                    }
                    rest -= b.count;
                }
            }
        }
    }
}

#[test]
fn a_whole_run_agrees_particle_for_particle() {
    // Forty frames of an effect with a stream, a repeating burst and every
    // kind of update module, on both back ends from the same plans. Roomy
    // enough that neither runs out of slots, where they are allowed to
    // differ (the CPU reuses a slot in the frame its particle died).
    let effect = kitchen_sink();
    let seed = 0xC0FFEE;
    let s = shader(&effect);
    let mut cpu = Simulation::new(effect.clone(), seed).unwrap();
    let mut clock = SpawnClock::new(&effect.spawn);
    let mut slots = vec![Particle::DEAD; effect.capacity as usize];
    let mut compared = 0;
    for frame in 0..40 {
        let dt = [1.0 / 60.0, 1.0 / 30.0, 1.0 / 144.0][frame % 3];
        let report = cpu.step(dt).unwrap();
        assert_eq!(report.dropped, 0);
        gpu_frame(&s, &mut slots, &clock.advance(dt), seed);

        let mut gpu_alive: Vec<Particle> =
            slots.iter().copied().filter(Particle::is_alive).collect();
        let mut cpu_alive: Vec<Particle> = cpu.particles().iter().map(|(_, p)| p).collect();
        gpu_alive.sort_by_key(|p| (p.tag, p.index));
        cpu_alive.sort_by_key(|p| (p.tag, p.index));
        assert_eq!(
            gpu_alive.len(),
            cpu_alive.len(),
            "alive count in frame {frame}"
        );
        for (g, c) in gpu_alive.iter().zip(&cpu_alive) {
            // Looser than one step's tolerance: forty steps of turbulence
            // stretch a last-bit difference.
            let near = |a: Vector3, b: Vector3| (a - b).length() < 1e-3 * (1.0 + a.length());
            assert!(
                (g.tag, g.index) == (c.tag, c.index),
                "frame {frame}: different particles alive"
            );
            assert!(
                near(g.position, c.position) && near(g.velocity, c.velocity),
                "frame {frame}:\n {g:?}\n {c:?}"
            );
            assert!(close(g.age, c.age) && close(g.size, c.size) && close(g.color[3], c.color[3]));
            compared += 1;
        }
    }
    assert!(
        compared > 2000,
        "only {compared} comparisons: the effect barely ran"
    );
}
