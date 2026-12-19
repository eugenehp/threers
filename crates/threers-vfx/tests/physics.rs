//! What the update modules do, against closed forms and invariants.

use threers_math::{Box3, Plane, Sphere, Vector3};
use threers_vfx::*;

const FRAME_RATES: [f32; 3] = [30.0, 60.0, 144.0];

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

/// `count` particles at time zero, thrown from a box in a cone of directions,
/// living long enough to outlast any test.
fn thrown(count: u32, update: Vec<Update>) -> Effect {
    Effect {
        capacity: count,
        spawn: vec![Spawn::Burst {
            time: 0.0,
            count,
            interval: 0.0,
            cycles: 1,
        }],
        init: vec![
            Init::Position(Shape::Box(Box3::new(v(-2.0, 1.0, -2.0), v(2.0, 3.0, 2.0)))),
            Init::Velocity(Velocity::Cone {
                axis: v(0.3, 1.0, 0.1),
                angle: 1.2,
                speed_min: 2.0,
                speed_max: 15.0,
            }),
            Init::Lifetime {
                min: 1.0e6,
                max: 1.0e6,
            },
            Init::Size { min: 0.1, max: 0.4 },
        ],
        update,
        render: Render::default(),
    }
}

fn run(
    effect: &Effect,
    seed: u32,
    fps: f32,
    seconds: f32,
    mut each_frame: impl FnMut(&Simulation),
) -> Simulation {
    let mut sim = Simulation::new(effect.clone(), seed).unwrap();
    for _ in 0..(fps * seconds).round() as u32 {
        sim.step(1.0 / fps).unwrap();
        each_frame(&sim);
    }
    sim
}

#[test]
fn gravity_alone_follows_the_parabola() {
    let g = v(0.5, -9.81, -1.0);
    let effect = thrown(200, vec![Update::Gravity(g)]);
    for fps in FRAME_RATES {
        let mut checked = 0;
        run(&effect, 11, fps, 3.0, |sim| {
            for (_, p) in sim.particles().iter() {
                // Where it started is what its identity says; where it is
                // now is x0 + v0 t + g t^2 / 2.
                let born = spawn_particle(&effect, 11, 0, p.index);
                let t = p.age;
                let truth = born.position + born.velocity * t + g * (0.5 * t * t);
                // Positions reach about 60; an f32 there resolves 4e-6, and
                // hundreds of steps each round once. Explicit Euler would be
                // off by g t dt / 2: a quarter of a unit at 60 fps.
                assert!(
                    (p.position - truth).length() < 5e-4,
                    "{fps} fps, t = {t}: {:?} vs {truth:?}",
                    p.position
                );
                assert!((p.velocity - (born.velocity + g * t)).length() < 2e-4);
                checked += 1;
            }
        });
        assert_eq!(checked, 200 * (fps as u32 * 3));
    }
}

#[test]
fn linear_drag_follows_its_exponential_and_reaches_terminal_velocity() {
    let g = v(0.0, -9.81, 0.0);
    for k in [0.5f32, 2.0, 6.0] {
        let effect = thrown(
            50,
            vec![
                Update::Gravity(g),
                Update::Drag {
                    linear: k,
                    quadratic: 0.0,
                },
            ],
        );
        // 2 fps with k = 6 is a step of three time constants, where explicit
        // Euler multiplies the velocity by -2 each frame and explodes.
        for fps in [2.0f32, 30.0, 60.0, 144.0] {
            let terminal = g * (1.0 / k);
            let sim = run(&effect, 5, fps, 20.0 / k.min(2.0), |sim| {
                for (_, p) in sim.particles().iter() {
                    // v(t) = v_inf + (v0 - v_inf) e^(-k t)
                    let born = spawn_particle(&effect, 5, 0, p.index);
                    let truth = terminal + (born.velocity - terminal) * (-k * p.age).exp();
                    assert!(
                        (p.velocity - truth).length() < 1e-3,
                        "k = {k}, {fps} fps, t = {}",
                        p.age
                    );
                }
            });
            assert_eq!(sim.particles().alive(), 50);
            for (_, p) in sim.particles().iter() {
                assert!(
                    (p.velocity - terminal).length() < 1e-4 * terminal.length(),
                    "k = {k}: {:?}",
                    p.velocity
                );
            }
        }
    }
}

#[test]
fn quadratic_drag_reaches_its_terminal_speed() {
    // Falling at terminal speed s, drag (l + q s) s balances g:
    // s = (-l + sqrt(l^2 + 4 q g)) / (2 q).
    let (g, l, q) = (9.81f32, 0.3f32, 0.2f32);
    let s = (-l + (l * l + 4.0 * q * g).sqrt()) / (2.0 * q);
    let effect = thrown(
        50,
        vec![
            Update::Gravity(v(0.0, -g, 0.0)),
            Update::Drag {
                linear: l,
                quadratic: q,
            },
        ],
    );
    for fps in FRAME_RATES {
        let sim = run(&effect, 6, fps, 15.0, |_| {});
        for (_, p) in sim.particles().iter() {
            assert!(
                (p.velocity - v(0.0, -s, 0.0)).length() < 1e-3 * s,
                "{fps} fps: {:?} vs {s}",
                p.velocity
            );
        }
    }
}

fn floor(normal: Vector3, constant: f32, restitution: f32) -> Update {
    Update::Collide(Collision {
        collider: Collider::Plane(Plane::new(normal, constant)),
        restitution,
        friction: 0.1,
        radius_scale: 0.5,
        kill: false,
    })
}

#[test]
fn nothing_passes_through_a_plane() {
    // A floor at y = -1, and a tilted wall given with a normal of length 3.
    // Balls of radius size / 2 thrown at up to 15 units a second under
    // gravity; at 5 fps a ball moves several units a frame.
    let gravity = Update::Gravity(v(0.0, -9.81, 0.0));
    let wall = v(2.0, 1.0, -2.0);
    let effect = thrown(
        300,
        vec![
            gravity.clone(),
            floor(v(0.0, 1.0, 0.0), 1.0, 0.7),
            floor(wall, 9.0, 0.7),
        ],
    );
    let unit_wall = wall * (1.0 / 3.0);
    for fps in [5.0f32, 30.0, 60.0, 144.0] {
        let mut lowest = f32::INFINITY;
        run(&effect, 21, fps, 6.0, |sim| {
            for (_, p) in sim.particles().iter() {
                let radius = p.size * 0.5;
                let above_floor = p.position.y + 1.0 - radius;
                let before_wall = unit_wall.dot(p.position) + 3.0 - radius;
                // The wall is checked after the floor and may push a ball
                // back into it by a hair in the corner; allow for rounding only.
                assert!(
                    above_floor > -1e-4 || before_wall < 1e-4,
                    "{fps} fps: through the floor by {above_floor}"
                );
                assert!(
                    before_wall > -1e-4,
                    "{fps} fps: through the wall by {before_wall}"
                );
                lowest = lowest.min(above_floor);
            }
        });
        // The balls did reach the floor: the test is not passing by default.
        assert!(
            lowest < 1e-3,
            "{fps} fps: nothing came within {lowest} of the floor"
        );
    }
    // And without the colliders they would be far below it.
    let free = run(&thrown(300, vec![gravity]), 21, 60.0, 6.0, |_| {});
    assert!(free.particles().iter().all(|(_, p)| p.position.y < -50.0));
}

#[test]
fn a_floor_alone_is_never_crossed_at_all() {
    // One plane, so no second collider can push back: the invariant is
    // exact up to the rounding of one projection.
    let effect = thrown(
        300,
        vec![
            Update::Gravity(v(0.0, -30.0, 0.0)),
            floor(v(0.0, 4.0, 0.0), 2.0, 0.9),
        ],
    );
    for fps in [3.0f32, 30.0, 60.0, 144.0] {
        let mut bounces = 0;
        run(&effect, 22, fps, 8.0, |sim| {
            for (_, p) in sim.particles().iter() {
                // The plane is 4 y + 2 = 0: y = -0.5.
                let gap = p.position.y + 0.5 - p.size * 0.5;
                assert!(gap > -2e-6 * (1.0 + p.position.y.abs()), "{fps} fps: {gap}");
                bounces += (gap < 1e-5 && p.velocity.y > 0.0) as u32;
            }
        });
        assert!(bounces > 100, "{fps} fps: {bounces} bounces seen");
    }
}

#[test]
fn a_dead_floor_stops_the_fall_and_friction_stops_the_slide() {
    let effect = thrown(
        100,
        vec![
            Update::Gravity(v(0.0, -9.81, 0.0)),
            Update::Collide(Collision {
                collider: Collider::Plane(Plane::new(v(0.0, 1.0, 0.0), 0.0)),
                restitution: 0.0,
                friction: 1.0,
                radius_scale: 0.0,
                kill: false,
            }),
        ],
    );
    let sim = run(&effect, 23, 60.0, 8.0, |_| {});
    for (_, p) in sim.particles().iter() {
        assert!(p.position.y.abs() < 1e-5, "resting at y = {}", p.position.y);
        assert!(
            v(p.velocity.x, 0.0, p.velocity.z).length() < 1e-6,
            "still sliding at {:?}",
            p.velocity
        );
    }
}

#[test]
fn nothing_enters_a_solid_sphere_or_leaves_a_hollow_one() {
    // Pulled hard toward the centre of a ball they may not enter, then
    // pushed as hard away from it inside a shell they may not leave.
    let center = v(0.0, 2.0, 0.0);
    let collide = |sphere: Sphere, inside: bool| {
        Update::Collide(Collision {
            collider: Collider::Sphere { sphere, inside },
            restitution: 0.8,
            friction: 0.0,
            radius_scale: 0.5,
            kill: false,
        })
    };
    for (strength, fps) in [40.0f32, -40.0]
        .into_iter()
        .flat_map(|s| [8.0f32, 30.0, 60.0, 144.0].map(|fps| (s, fps)))
    {
        let mut effect = thrown(
            300,
            vec![
                Update::Attractor {
                    position: center,
                    strength,
                    falloff: Falloff::Constant,
                    softening: 0.1,
                },
                collide(Sphere::new(center, 1.0), false),
                collide(Sphere::new(center, 9.0), true),
            ],
        );
        // Start them between the two.
        effect.init[0] = Init::Position(Shape::Sphere {
            center,
            radius: 6.0,
            inner_radius: 3.0,
        });
        let (mut touched_ball, mut touched_shell) = (0, 0);
        run(&effect, 24, fps, 6.0, |sim| {
            for (_, p) in sim.particles().iter() {
                let d = (p.position - center).length();
                let radius = p.size * 0.5;
                assert!(d > 1.0 + radius - 1e-4, "{fps} fps: inside the ball at {d}");
                assert!(
                    d < 9.0 - radius + 1e-4,
                    "{fps} fps: outside the shell at {d}"
                );
                touched_ball += (d < 1.0 + radius + 1e-3) as u32;
                touched_shell += (d > 9.0 - radius - 1e-3) as u32;
            }
        });
        // The surface each run drives them at was reached, many times.
        let touched = if strength > 0.0 {
            touched_ball
        } else {
            touched_shell
        };
        assert!(
            touched > 50,
            "strength {strength}, {fps} fps: {touched} contacts"
        );
    }
}

#[test]
fn a_killing_collider_and_kill_volumes_remove_what_reaches_them() {
    // Everything moves in +x at one unit a second from x in [0, 1].
    let mut effect = thrown(400, vec![]);
    effect.init[0] = Init::Position(Shape::Box(Box3::new(v(0.0, -1.0, -1.0), v(1.0, 1.0, 1.0))));
    effect.init[1] = Init::Velocity(Velocity::Box {
        min: v(1.0, 0.0, 0.0),
        max: v(1.0, 0.0, 0.0),
    });

    // A box across the path at x in [3, 4].
    effect.update = vec![Update::Kill {
        volume: Volume::Box(Box3::new(v(3.0, -5.0, -5.0), v(4.0, 5.0, 5.0))),
        invert: false,
    }];
    let mut alive = Vec::new();
    run(&effect, 30, 60.0, 4.0, |sim| {
        assert!(sim.particles().iter().all(|(_, p)| p.position.x < 3.0));
        alive.push(sim.particles().alive());
    });
    // Nobody at 1 s (the leaders are at x = 2), everybody by 4 s.
    assert_eq!((alive[59], alive[239]), (400, 0));
    assert!(alive.windows(2).all(|w| w[1] <= w[0]));

    // Inverted sphere: alive only within 2.5 of the origin.
    effect.update = vec![Update::Kill {
        volume: Volume::Sphere(Sphere::new(Vector3::ZERO, 2.5)),
        invert: true,
    }];
    let sim = run(&effect, 30, 60.0, 2.0, |sim| {
        assert!(sim
            .particles()
            .iter()
            .all(|(_, p)| p.position.length() <= 2.5));
    });
    assert!(sim.particles().alive() > 0 && sim.particles().alive() < 400);

    // Half-space behind the plane x = 2.5 facing -x: everything beyond dies.
    effect.update = vec![Update::Kill {
        volume: Volume::HalfSpace(Plane::new(v(-2.0, 0.0, 0.0), 5.0)),
        invert: false,
    }];
    let sim = run(&effect, 30, 60.0, 2.0, |sim| {
        assert!(sim.particles().iter().all(|(_, p)| p.position.x <= 2.5));
    });
    // At 2 s a particle is at x0 + 2: alive if it started below 0.5.
    let survivors = (0..400)
        .filter(|&i| spawn_particle(&effect, 30, 0, i).position.x + 2.0 <= 2.5)
        .count() as u32;
    assert!((sim.particles().alive() as i32 - survivors as i32).abs() <= 2 && survivors > 100);

    // A killing wall at x = 3 does the same as a bounce would have, fatally.
    effect.update = vec![Update::Collide(Collision {
        collider: Collider::Plane(Plane::new(v(-1.0, 0.0, 0.0), 3.0)),
        restitution: 1.0,
        friction: 0.0,
        radius_scale: 0.0,
        kill: true,
    })];
    let sim = run(&effect, 30, 60.0, 4.0, |_| {});
    assert_eq!(sim.particles().alive(), 0);
}

#[test]
fn colour_and_size_follow_their_curves_over_each_life() {
    let effect = Effect {
        capacity: 2000,
        spawn: vec![Spawn::Rate {
            rate: 300.0,
            start: 0.0,
            duration: None,
        }],
        init: vec![
            Init::Lifetime { min: 0.5, max: 2.0 },
            Init::Color {
                min: [1.0, 0.5, 0.25, 1.0],
                max: [0.5, 1.0, 0.75, 0.8],
            },
            Init::Size { min: 0.1, max: 0.5 },
        ],
        update: vec![
            // Fade the alpha out linearly; red steps to half at mid-life.
            Update::ColorOverLife(Gradient {
                keys: vec![
                    (0.0, [1.0, 1.0, 1.0, 1.0]),
                    (0.5, [1.0, 1.0, 1.0, 0.5]),
                    (0.5, [0.5, 1.0, 1.0, 0.5]),
                    (1.0, [0.5, 1.0, 1.0, 0.0]),
                ],
            }),
            // Grow to triple size by a quarter of the life, then hold.
            Update::SizeOverLife(Curve {
                keys: vec![(0.0, 1.0), (0.25, 3.0)],
            }),
        ],
        render: Render::default(),
    };
    let mut checked = 0;
    run(&effect, 40, 60.0, 3.0, |sim| {
        for (_, p) in sim.particles().iter() {
            let born = spawn_particle(&effect, 40, 0, p.index);
            assert_eq!(
                (p.base_color, p.base_size, p.lifetime),
                (born.base_color, born.base_size, born.lifetime)
            );
            let t = p.age / p.lifetime;
            assert!((0.0..1.0).contains(&t));
            let red = if t < 0.5 { 1.0 } else { 0.5 };
            let grow = if t < 0.25 { 1.0 + 8.0 * t } else { 3.0 };
            assert!((p.color[0] - born.base_color[0] * red).abs() < 1e-6);
            assert!((p.color[1] - born.base_color[1]).abs() < 1e-6);
            assert!((p.color[3] - born.base_color[3] * (1.0 - t)).abs() < 1e-5);
            assert!((p.size - born.base_size * grow).abs() < 1e-5);
            checked += 1;
        }
    });
    assert!(checked > 10_000);
}

#[test]
fn a_vortex_carries_particles_round_its_axis() {
    // A particle on a circle of radius r about the axis, moving at speed
    // r * w tangentially, needs an inward acceleration of r * w^2 to stay on
    // it: a vortex with pull = w^2 and no swirl is exactly that spring, and
    // the orbit's period is 2 pi / w. Step-size error is first order, so
    // use a fine step and a loose bound.
    let w = 2.0f32;
    let mut effect = thrown(
        1,
        vec![Update::Vortex {
            center: Vector3::ZERO,
            axis: v(0.0, 5.0, 0.0),
            strength: 0.0,
            pull: w * w,
        }],
    );
    effect.init[0] = Init::Position(Shape::Point(v(1.5, 0.0, 0.0)));
    effect.init[1] = Init::Velocity(Velocity::Box {
        min: v(0.0, 0.25, -1.5 * w),
        max: v(0.0, 0.25, -1.5 * w),
    });
    let period = std::f32::consts::TAU / w;
    let sim = run(&effect, 1, 2000.0, period, |sim| {
        for (_, p) in sim.particles().iter() {
            let r = v(p.position.x, 0.0, p.position.z).length();
            assert!((r - 1.5).abs() < 0.02, "radius {r}");
        }
    });
    let p = sim.particles().iter().next().unwrap().1;
    // Back where it started after one period, having drifted up the axis.
    assert!(
        (v(p.position.x, 0.0, p.position.z) - v(1.5, 0.0, 0.0)).length() < 0.03,
        "{:?}",
        p.position
    );
    assert!((p.position.y - 0.25 * period).abs() < 1e-3);
}

#[test]
fn turbulence_stirs_without_gathering() {
    // A big ball of evenly scattered particles in a turbulent field, with
    // drag stiff enough (a time constant of a sixtieth of a second) that
    // each particle's velocity is the field's, times strength over drag.
    // Without that the test would measure something else: particles with
    // inertia are flung out of eddies and do bunch, in any field.
    //
    // Count them in the 216 unit cells of the cube [-3, 3]^3 at the ball's
    // heart. Scattered at random the counts are Poisson: their variance
    // equals their mean. A field with sinks sweeps particles into clumps —
    // with the plain gradient of the same noise in place of its curl this
    // measure comes out above 6 — and the curl of a potential has none, so
    // after the particles have been carried two cells from where they began
    // the counts are still about as even as chance.
    let n = 8000u32;
    let mut effect = thrown(
        n,
        vec![
            Update::Turbulence {
                strength: 45.0,
                frequency: 0.5,
                octaves: 1,
                scroll: Vector3::ZERO,
            },
            Update::Drag {
                linear: 60.0,
                quadratic: 0.0,
            },
        ],
    );
    effect.init[0] = Init::Position(Shape::Sphere {
        center: Vector3::ZERO,
        radius: 8.0,
        inner_radius: 0.0,
    });
    effect.init[1] = Init::Velocity(Velocity::Box {
        min: Vector3::ZERO,
        max: Vector3::ZERO,
    });

    // Variance over mean of the cell counts.
    let dispersion = |sim: &Simulation| {
        let mut cells = [0u32; 216];
        for (_, p) in sim.particles().iter() {
            let c = [p.position.x + 3.0, p.position.y + 3.0, p.position.z + 3.0].map(f32::floor);
            if c.iter().all(|&k| (0.0..6.0).contains(&k)) {
                cells[(c[0] + 6.0 * c[1] + 36.0 * c[2]) as usize] += 1;
            }
        }
        let mean = cells.iter().sum::<u32>() as f32 / 216.0;
        let variance = cells
            .iter()
            .map(|&c| (c as f32 - mean).powi(2))
            .sum::<f32>()
            / 215.0;
        (variance / mean, mean)
    };

    let mut sim = Simulation::new(effect.clone(), 50).unwrap();
    sim.step(0.0).unwrap();
    let (before, mean_before) = dispersion(&sim);
    for _ in 0..120 {
        sim.step(1.0 / 60.0).unwrap();
    }
    let (after, mean_after) = dispersion(&sim);
    let moved = sim
        .particles()
        .iter()
        .map(|(_, p)| (p.position - spawn_particle(&effect, 50, 0, p.index).position).length())
        .sum::<f32>()
        / n as f32;

    // 8000 in a ball of volume 2145: 3.7 to a cell.
    assert!(
        (mean_before - 3.73).abs() < 0.4 && (mean_after - 3.73).abs() < 0.5,
        "{mean_before} then {mean_after} per cell"
    );
    // The index of dispersion of 216 Poisson counts is 1 give or take 0.1.
    assert!(before < 1.35, "not even to begin with: {before}");
    assert!(moved > 1.0, "mean displacement {moved}: nothing stirred");
    assert!(
        after < 1.5,
        "clumped: variance over mean went from {before} to {after}"
    );
}
