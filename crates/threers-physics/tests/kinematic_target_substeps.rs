//! A kinematic body given one target and then stepped several times (a frame
//! of fixed substeps) goes there and stops. It used to keep the velocity that
//! reached the target, and so ran on without end.

use threers_physics::prelude::*;

#[test]
fn a_kinematic_body_stops_at_its_target() {
    let mut world = World::new().with_timestep_hz(240.0);
    let id = world.add_body(RigidBody::kinematic().collider(Collider::new(Shape::ball(0.05))));
    for frame in 1..=30 {
        let x = 0.01 * frame as f32;
        world
            .body_mut(id)
            .unwrap()
            .set_kinematic_target(Isometry::new(
                Vector3::new(x, 0.0, 0.0),
                Quaternion::identity(),
            ));
        // Four substeps a frame; only the first is told where to go.
        for _ in 0..4 {
            world.step(1.0 / 240.0);
        }
        let at = world.body(id).unwrap().translation();
        assert!(
            (at.x - x).abs() < 1e-5,
            "frame {frame}: at {} not {x}",
            at.x
        );
    }
    // A body moved by its velocity keeps moving.
    let free = world.add_body(
        RigidBody::kinematic()
            .collider(Collider::new(Shape::ball(0.05)))
            .linear_velocity(Vector3::new(1.0, 0.0, 0.0)),
    );
    for _ in 0..24 {
        world.step(1.0 / 240.0);
    }
    assert!((world.body(free).unwrap().translation().x - 0.1).abs() < 1e-4);
}
