//! A catalogue of modules for the shader tests: every variant of every
//! module at least once, with awkward values where a variant has them.

#![allow(dead_code)]

use threers_math::{Box3, Plane, Sphere, Vector3};
use threers_vfx::*;

pub fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

pub fn spawns() -> Vec<Spawn> {
    vec![
        Spawn::Rate {
            rate: 120.0,
            start: 0.0,
            duration: None,
        },
        Spawn::Rate {
            rate: 33.3,
            start: 0.1,
            duration: Some(0.7),
        },
        Spawn::Burst {
            time: 0.0,
            count: 40,
            interval: 0.0,
            cycles: 1,
        },
        Spawn::Burst {
            time: 0.05,
            count: 7,
            interval: 0.11,
            cycles: 0,
        },
    ]
}

/// The position shapes.
pub fn shapes() -> Vec<Shape> {
    vec![
        Shape::Point(v(1.0, -2.0, 0.5)),
        Shape::Sphere {
            center: v(0.0, 1.0, 0.0),
            radius: 2.0,
            inner_radius: 0.5,
        },
        Shape::Sphere {
            center: v(3.0, 0.0, 0.0),
            radius: 1.0,
            inner_radius: 1.0,
        },
        Shape::Box(Box3::new(v(-1.0, 0.0, -3.0), v(1.0, 0.5, 3.0))),
        Shape::Cone {
            apex: v(0.0, 0.0, 0.0),
            axis: v(0.0, 3.0, 0.0),
            angle: 0.4,
            near: 0.2,
            far: 1.5,
        },
        Shape::Cone {
            apex: v(1.0, 1.0, 1.0),
            axis: v(0.0, 0.0, -1.0),
            angle: std::f32::consts::PI,
            near: 0.0,
            far: 2.0,
        },
        Shape::Disc {
            center: v(0.0, 0.1, 0.0),
            normal: v(1.0, 1.0, 0.0),
            radius: 2.0,
            inner_radius: 1.5,
        },
        Shape::Line {
            start: v(-1.0, 0.0, 0.0),
            end: v(1.0, 2.0, 3.0),
        },
    ]
}

pub fn velocities() -> Vec<Velocity> {
    vec![
        Velocity::Box {
            min: v(-1.0, 2.0, -1.0),
            max: v(1.0, 4.0, 1.0),
        },
        Velocity::Box {
            min: v(0.0, 5.0, 0.0),
            max: v(0.0, 5.0, 0.0),
        },
        Velocity::Cone {
            axis: v(0.2, 1.0, -0.3),
            angle: 0.5,
            speed_min: 2.0,
            speed_max: 6.0,
        },
        Velocity::Cone {
            axis: v(0.0, 0.0, 1.0),
            angle: 3.0,
            speed_min: 1.0,
            speed_max: 1.0,
        },
        Velocity::Radial {
            origin: v(0.0, 1.0, 0.0),
            speed_min: -1.0,
            speed_max: 3.0,
        },
    ]
}

/// One init module of each of the other kinds.
pub fn attributes() -> Vec<Init> {
    vec![
        Init::Lifetime { min: 0.5, max: 2.5 },
        Init::Color {
            min: [1.0, 0.2, 0.0, 1.0],
            max: [0.2, 0.4, 1.0, 0.5],
        },
        Init::Size {
            min: 0.05,
            max: 0.3,
        },
    ]
}

pub fn all_inits() -> Vec<Init> {
    let mut all: Vec<Init> = shapes().into_iter().map(Init::Position).collect();
    all.extend(velocities().into_iter().map(Init::Velocity));
    all.extend(attributes());
    all
}

fn collision(collider: Collider, kill: bool) -> Update {
    Update::Collide(Collision {
        collider,
        restitution: 0.6,
        friction: 0.2,
        radius_scale: 0.5,
        kill,
    })
}

/// The update modules, grouped by kind: gravity, drag, turbulence, vortex,
/// attractor, collision, kill volume, colour over life, size over life.
pub fn updates_by_kind() -> Vec<Vec<Update>> {
    let fade = Gradient {
        keys: vec![
            (0.0, [1.0, 1.0, 1.0, 0.0]),
            (0.1, [1.0, 0.9, 0.5, 1.0]),
            (1.0, [0.3, 0.0, 0.0, 0.0]),
        ],
    };
    let stepped = Gradient {
        keys: vec![
            (0.2, [1.0, 0.0, 0.0, 1.0]),
            (0.5, [0.0, 1.0, 0.0, 1.0]),
            (0.5, [0.0, 0.0, 1.0, 1.0]),
            (0.9, [1.0, 1.0, 1.0, 0.0]),
        ],
    };
    vec![
        vec![
            Update::Gravity(v(0.0, -9.81, 0.0)),
            Update::Gravity(v(1.5, 0.0, -0.5)),
        ],
        vec![
            Update::Drag {
                linear: 0.8,
                quadratic: 0.0,
            },
            Update::Drag {
                linear: 0.0,
                quadratic: 0.3,
            },
            Update::Drag {
                linear: 0.0,
                quadratic: 0.0,
            },
        ],
        vec![
            Update::Turbulence {
                strength: 4.0,
                frequency: 0.7,
                octaves: 1,
                scroll: v(0.0, 0.0, 0.0),
            },
            Update::Turbulence {
                strength: 2.0,
                frequency: 1.3,
                octaves: 4,
                scroll: v(0.3, -0.2, 1.0),
            },
        ],
        vec![
            Update::Vortex {
                center: v(0.0, 0.0, 0.0),
                axis: v(0.0, 2.0, 0.0),
                strength: 3.0,
                pull: 0.5,
            },
            Update::Vortex {
                center: v(1.0, 2.0, 3.0),
                axis: v(1.0, 1.0, 1.0),
                strength: -1.0,
                pull: 0.0,
            },
        ],
        vec![
            Update::Attractor {
                position: v(0.0, 2.0, 0.0),
                strength: 5.0,
                falloff: Falloff::InverseSquare,
                softening: 0.3,
            },
            Update::Attractor {
                position: v(2.0, 0.0, 1.0),
                strength: -2.0,
                falloff: Falloff::Constant,
                softening: 0.0,
            },
        ],
        vec![
            collision(Collider::Plane(Plane::new(v(0.0, 1.0, 0.0), 1.0)), false),
            collision(Collider::Plane(Plane::new(v(1.0, 2.0, 0.0), -0.5)), true),
            collision(
                Collider::Sphere {
                    sphere: Sphere::new(v(0.5, 0.0, 0.0), 1.0),
                    inside: false,
                },
                false,
            ),
            collision(
                Collider::Sphere {
                    sphere: Sphere::new(v(0.0, 0.0, 0.0), 6.0),
                    inside: true,
                },
                false,
            ),
        ],
        vec![
            Update::Kill {
                volume: Volume::Box(Box3::new(v(4.0, -9.0, -9.0), v(9.0, 9.0, 9.0))),
                invert: false,
            },
            Update::Kill {
                volume: Volume::Sphere(Sphere::new(v(0.0, 0.0, 0.0), 8.0)),
                invert: true,
            },
            Update::Kill {
                volume: Volume::HalfSpace(Plane::new(v(0.0, 3.0, 0.0), 15.0)),
                invert: false,
            },
        ],
        vec![
            Update::ColorOverLife(fade),
            Update::ColorOverLife(stepped),
            Update::ColorOverLife(Gradient::constant([0.5, 0.5, 0.5, 1.0])),
        ],
        vec![
            Update::SizeOverLife(Curve::linear(1.0, 0.0)),
            Update::SizeOverLife(Curve {
                keys: vec![(0.0, 0.0), (0.3, 2.0), (0.3, 1.0), (1.0, 0.5)],
            }),
        ],
    ]
}

pub fn all_updates() -> Vec<Update> {
    updates_by_kind().into_iter().flatten().collect()
}

/// An effect with one of everything, for tests that want it all at once.
pub fn kitchen_sink() -> Effect {
    Effect {
        capacity: 512,
        spawn: vec![spawns()[0], spawns()[3]],
        init: vec![
            Init::Position(shapes()[4]),
            Init::Velocity(velocities()[2]),
            Init::Velocity(velocities()[4]),
            Init::Lifetime { min: 0.6, max: 1.4 },
            Init::Color {
                min: [1.0, 0.2, 0.0, 1.0],
                max: [0.2, 0.4, 1.0, 0.5],
            },
            Init::Size {
                min: 0.05,
                max: 0.3,
            },
        ],
        update: updates_by_kind()
            .into_iter()
            .map(|kind| kind[0].clone())
            .collect(),
        render: Render::default(),
    }
}
