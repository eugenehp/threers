//! Every shader the crate can write is WGSL that naga parses and validates,
//! and lays its buffers out the way the host-side byte functions assume.

mod common;
mod interp;

use common::*;
use naga::{ShaderStage, TypeInner};
use threers_vfx::gpu::{self, COUNTERS_SIZE, PARTICLE_SIZE, VIEW_SIZE};
use threers_vfx::*;

/// Compiles and validates; returns the module for further questions.
fn validated(effect: &Effect) -> naga::Module {
    let kernel = gpu::compile(effect).expect("a valid effect compiles");
    interp::parse(&kernel.source)
}

fn effect(spawn: Vec<Spawn>, init: Vec<Init>, update: Vec<Update>) -> Effect {
    Effect {
        capacity: 1000,
        spawn,
        init,
        update,
        render: Render::default(),
    }
}

#[test]
fn every_module_alone_validates() {
    validated(&Effect::default());
    for s in spawns() {
        validated(&effect(vec![s], vec![], vec![]));
    }
    for i in all_inits() {
        validated(&effect(vec![], vec![i], vec![]));
    }
    for u in all_updates() {
        validated(&effect(vec![], vec![], vec![u]));
    }
}

#[test]
fn every_combination_of_update_kinds_validates() {
    // Nine kinds of update module: all 512 ways of having or not having
    // each, the variant within a kind rotating so every variant meets every
    // other kind many times over.
    let kinds = updates_by_kind();
    assert_eq!(kinds.len(), 9);
    for mask in 0u32..1 << kinds.len() {
        let update: Vec<Update> = kinds
            .iter()
            .enumerate()
            .filter(|(k, _)| mask >> k & 1 == 1)
            .map(|(k, variants)| variants[(mask as usize / 3 + k) % variants.len()].clone())
            .collect();
        validated(&effect(
            vec![spawns()[0]],
            vec![Init::Lifetime { min: 1.0, max: 2.0 }],
            update,
        ));
    }
}

#[test]
fn every_combination_of_init_kinds_validates() {
    // Five kinds of init module, all 32 subsets, for every shape and every
    // velocity; and every subset of the spawn modules.
    let (shapes, velocities, attributes) = (shapes(), velocities(), attributes());
    for mask in 0u32..32 {
        for variant in 0..shapes.len().max(velocities.len()) {
            let mut init = Vec::new();
            if mask & 1 != 0 {
                init.push(Init::Position(shapes[variant % shapes.len()]));
            }
            if mask & 2 != 0 {
                init.push(Init::Velocity(velocities[variant % velocities.len()]));
            }
            for (bit, attribute) in attributes.iter().enumerate() {
                if mask & (4 << bit) != 0 {
                    init.push(*attribute);
                }
            }
            validated(&effect(vec![spawns()[2]], init, vec![]));
        }
    }
    let all = spawns();
    for mask in 0u32..1 << all.len() {
        let spawn = all
            .iter()
            .enumerate()
            .filter(|(k, _)| mask >> k & 1 == 1)
            .map(|(_, s)| *s)
            .collect();
        validated(&effect(spawn, vec![], vec![]));
    }
}

#[test]
fn everything_at_once_and_repeated_modules_validate() {
    // Every variant of every module in one effect, in order and reversed:
    // names made from module positions must not clash.
    let mut e = effect(spawns(), all_inits(), all_updates());
    validated(&e);
    e.init.reverse();
    e.update.reverse();
    validated(&e);
    // The same module many times over.
    let turbulence = updates_by_kind()[2][1].clone();
    let fade = updates_by_kind()[7][0].clone();
    validated(&effect(
        vec![],
        vec![],
        vec![turbulence.clone(), fade.clone(), turbulence, fade],
    ));
    validated(&effect(vec![spawns()[0]; MAX_SPAWNERS], vec![], vec![]));
}

#[test]
fn extreme_but_valid_fields_still_validate() {
    let big = f32::MAX;
    let e = effect(
        vec![Spawn::Rate {
            rate: big,
            start: -big,
            duration: Some(big),
        }],
        vec![
            Init::Position(Shape::Sphere {
                center: v(big, -big, 0.0),
                radius: big,
                inner_radius: 0.0,
            }),
            Init::Velocity(Velocity::Cone {
                axis: v(1e-10, 0.0, 0.0),
                angle: 0.0,
                speed_min: -big,
                speed_max: big,
            }),
            Init::Lifetime { min: 0.0, max: 0.0 },
            Init::Size {
                min: f32::MIN_POSITIVE,
                max: big,
            },
        ],
        vec![
            Update::Gravity(v(-0.0, 1e-45, big)),
            // Softening squared overflows: the literal is clamped.
            Update::Attractor {
                position: v(0.0, 0.0, 0.0),
                strength: big,
                falloff: Falloff::Constant,
                softening: big,
            },
            Update::Collide(Collision {
                collider: Collider::Plane(threers_math::Plane::new(v(0.0, 1e-9, 0.0), big)),
                restitution: big,
                friction: 1.0,
                radius_scale: 0.0,
                kill: false,
            }),
            Update::SizeOverLife(Curve {
                keys: vec![(-big, 0.0), (big, 1.0)],
            }),
        ],
    );
    validated(&e);
}

#[test]
fn an_invalid_effect_is_refused_not_compiled() {
    let e = effect(vec![], vec![], vec![Update::Gravity(v(f32::NAN, 0.0, 0.0))]);
    assert!(matches!(
        gpu::compile(&e),
        Err(EffectError::Field {
            stage: Stage::Update,
            index: 0,
            ..
        })
    ));
    assert!(gpu::compile_render(&e).is_err());
    assert_eq!(
        gpu::compile(&Effect {
            capacity: 0,
            ..Effect::default()
        }),
        Err(EffectError::ZeroCapacity)
    );
}

/// A struct's size and its members' (name, offset) as naga lays them out.
fn layout(module: &naga::Module, name: &str) -> (u32, Vec<(String, u32)>) {
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some(name))
        .expect("the struct exists");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("{name} is not a struct")
    };
    (
        *span,
        members
            .iter()
            .map(|m| (m.name.clone().unwrap_or_default(), m.offset))
            .collect(),
    )
}

#[test]
fn the_buffers_are_laid_out_as_the_byte_functions_write_them() {
    let e = kitchen_sink();
    let kernel = gpu::compile(&e).unwrap();
    let module = interp::parse(&kernel.source);

    let (size, members) = layout(&module, "VfxParticle");
    assert_eq!(size as usize, PARTICLE_SIZE);
    let expected = [
        ("position", 0),
        ("age", 12),
        ("velocity", 16),
        ("lifetime", 28),
        ("color", 32),
        ("base_color", 48),
        ("size", 64),
        ("base_size", 68),
        ("index", 72),
        ("tag", 76),
    ];
    assert_eq!(members, expected.map(|(n, o)| (n.to_string(), o)));

    // Write a particle with a different value in every field and find each
    // value at the offset naga gives its field.
    let p = Particle {
        position: v(1.0, 2.0, 3.0),
        age: 4.0,
        velocity: v(5.0, 6.0, 7.0),
        lifetime: 8.0,
        color: [9.0, 10.0, 11.0, 12.0],
        base_color: [13.0, 14.0, 15.0, 16.0],
        size: 17.0,
        base_size: 18.0,
        index: 19,
        tag: 20,
    };
    let bytes = gpu::particle_bytes(&p);
    let word = |offset: u32| [0, 1, 2, 3].map(|k| bytes[offset as usize + k]);
    let firsts = [1.0f32, 4.0, 5.0, 8.0, 9.0, 13.0, 17.0, 18.0];
    for ((_, offset), first) in members.iter().zip(firsts) {
        assert_eq!(f32::from_le_bytes(word(*offset)), first);
    }
    assert_eq!(
        (u32::from_le_bytes(word(72)), u32::from_le_bytes(word(76))),
        (19, 20)
    );

    let (size, members) = layout(&module, "VfxBatch");
    assert_eq!(size, 32);
    let offset = |name: &str| members.iter().find(|m| m.0 == name).unwrap().1;
    assert_eq!(
        (
            offset("first"),
            offset("count"),
            offset("group"),
            offset("age0"),
            offset("age_step")
        ),
        (0, 4, 8, 16, 20)
    );

    let (size, members) = layout(&module, "VfxParams");
    assert_eq!(size as usize, kernel.params_size());
    assert_eq!(kernel.batch_slots, 2);
    assert_eq!(
        members,
        [
            ("dt", 0),
            ("time", 4),
            ("seed", 8),
            ("spawn_total", 12),
            ("batches", 16)
        ]
        .map(|(n, o)| (n.to_string(), o))
    );
    let plan = SpawnClock::new(&e.spawn).advance(0.5);
    assert_eq!(kernel.params(&plan, 1).len(), kernel.params_size());

    let (size, members) = layout(&module, "VfxCounters");
    assert_eq!(size as usize, COUNTERS_SIZE);
    assert_eq!(
        members,
        [("spawned", 0), ("alive", 4)].map(|(n, o)| (n.to_string(), o))
    );
}

#[test]
fn the_kernel_has_one_compute_entry_point_over_three_bindings() {
    let e = kitchen_sink();
    let kernel = gpu::compile(&e).unwrap();
    let module = interp::parse(&kernel.source);
    assert_eq!(module.entry_points.len(), 1);
    let entry = &module.entry_points[0];
    assert_eq!(
        (entry.name.as_str(), entry.stage),
        (kernel.entry_point, ShaderStage::Compute)
    );
    assert_eq!(entry.workgroup_size, [gpu::WORKGROUP_SIZE, 1, 1]);
    let mut bindings: Vec<(u32, u32)> = module
        .global_variables
        .iter()
        .filter_map(|(_, g)| g.binding.as_ref().map(|b| (b.group, b.binding)))
        .collect();
    bindings.sort_unstable();
    assert_eq!(bindings, [(0, 0), (0, 1), (0, 2)]);
    // 512 slots in groups of 64.
    assert_eq!(
        (
            kernel.capacity,
            kernel.workgroups(),
            kernel.particle_buffer_size()
        ),
        (512, 8, 512 * 80)
    );
    let odd = gpu::compile(&Effect {
        capacity: 65,
        ..Effect::default()
    })
    .unwrap();
    assert_eq!((odd.workgroups(), odd.batch_slots), (2, 1));
}

#[test]
fn noise_is_only_in_shaders_that_use_it() {
    let with = gpu::compile(&effect(
        vec![],
        vec![],
        vec![updates_by_kind()[2][0].clone()],
    ))
    .unwrap();
    let without = gpu::compile(&effect(
        vec![],
        vec![],
        vec![updates_by_kind()[0][0].clone()],
    ))
    .unwrap();
    assert!(with.source.contains("fn vfx_curl"));
    assert!(!without.source.contains("vfx_curl") && !without.source.contains("vfx_noise"));
}

#[test]
fn render_shaders_validate_for_every_mode_and_blend() {
    let modes = [
        RenderMode::Billboard,
        RenderMode::Stretched {
            velocity_scale: 0.05,
        },
        RenderMode::Ribbon,
    ];
    for mode in modes {
        for blend in [Blend::Additive, Blend::Alpha] {
            let e = Effect {
                render: Render {
                    mode,
                    blend,
                    sorted: false,
                },
                ..Effect::default()
            };
            let shader = gpu::compile_render(&e).unwrap();
            if mode == RenderMode::Ribbon {
                assert!(shader.is_none(), "ribbons are CPU-built");
                continue;
            }
            let shader = shader.unwrap();
            let module = interp::parse(&shader.source);
            let stages: Vec<(&str, ShaderStage)> = module
                .entry_points
                .iter()
                .map(|e| (e.name.as_str(), e.stage))
                .collect();
            assert_eq!(
                stages,
                [
                    (shader.vertex_entry, ShaderStage::Vertex),
                    (shader.fragment_entry, ShaderStage::Fragment)
                ]
            );
            // The same particle layout as the kernel that fills the buffer,
            // and a view uniform the size view_bytes writes.
            assert_eq!(layout(&module, "VfxParticle").0 as usize, PARTICLE_SIZE);
            let (size, members) = layout(&module, "VfxView");
            assert_eq!(size as usize, VIEW_SIZE);
            let expected = [
                ("view_projection", 0),
                ("camera_position", 64),
                ("camera_right", 80),
                ("camera_up", 96),
            ];
            assert_eq!(members, expected.map(|(n, o)| (n.to_string(), o)));
        }
    }
}

#[test]
fn view_bytes_put_the_camera_where_the_shader_reads_it() {
    let camera = render::Camera {
        position: v(1.0, 2.0, 3.0),
        right: v(4.0, 5.0, 6.0),
        up: v(7.0, 8.0, 9.0),
    };
    let mut m = threers_math::Matrix4::identity();
    for (k, e) in m.elements.iter_mut().enumerate() {
        *e = 100.0 + k as f32;
    }
    let bytes = gpu::view_bytes(&m, &camera);
    let at = |offset: usize| f32::from_le_bytes([0, 1, 2, 3].map(|k| bytes[offset + k]));
    assert_eq!((at(0), at(60)), (100.0, 115.0));
    assert_eq!([at(64), at(68), at(72)], [1.0, 2.0, 3.0]);
    assert_eq!([at(80), at(84), at(88)], [4.0, 5.0, 6.0]);
    assert_eq!([at(96), at(100), at(104)], [7.0, 8.0, 9.0]);
}
