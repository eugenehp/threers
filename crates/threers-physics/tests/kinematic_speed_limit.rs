//! A kinematic body with a speed cap follows a target that jumps at that
//! pace, over as many steps as it takes, and then stops there.

use threers_physics::prelude::*;

#[test]
fn a_capped_kinematic_body_goes_at_its_pace() {
    let mut world = World::new()
        .with_gravity(Vector3::new(0.0, 0.0, 0.0))
        .with_timestep_hz(240.0);
    let id = world.add_body(
        RigidBody::kinematic()
            .collider(Collider::new(Shape::ball(0.05)))
            .kinematic_speed_limit(0.5, 2.0),
    );
    // A whole metre and a half turn away, at once.
    let turn = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 3.0);
    world
        .body_mut(id)
        .unwrap()
        .set_kinematic_target(Isometry::new(Vector3::new(1.0, 0.0, 0.0), turn));
    let mut last = world.body(id).unwrap().translation();
    let mut fastest = 0.0f32;
    for _ in 0..(240 * 3) {
        world.step(1.0 / 240.0);
        let p = world.body(id).unwrap().translation();
        fastest = fastest.max(p.distance_to(last) * 240.0);
        last = p;
    }
    assert!(fastest < 0.51, "went {fastest} m/s");
    let b = world.body(id).unwrap();
    assert!(
        b.translation().distance_to(Vector3::new(1.0, 0.0, 0.0)) < 1e-4,
        "stopped at {:?}",
        b.translation()
    );
    let q = b.rotation();
    let off = 2.0
        * (q.x * turn.x + q.y * turn.y + q.z * turn.z + q.w * turn.w)
            .abs()
            .min(1.0)
            .acos();
    assert!(off < 1e-3, "{off} rad off the turn");
    assert!(b.linear_velocity.length() < 1e-6, "still moving");
    // After one second it had gone half a metre, not the whole one.
    let mut world2 = World::new()
        .with_gravity(Vector3::new(0.0, 0.0, 0.0))
        .with_timestep_hz(240.0);
    let id2 = world2.add_body(
        RigidBody::kinematic()
            .collider(Collider::new(Shape::ball(0.05)))
            .kinematic_speed_limit(0.5, 0.0),
    );
    world2
        .body_mut(id2)
        .unwrap()
        .set_kinematic_target(Isometry::new(
            Vector3::new(1.0, 0.0, 0.0),
            Quaternion::IDENTITY,
        ));
    for _ in 0..240 {
        world2.step(1.0 / 240.0);
    }
    let x = world2.body(id2).unwrap().translation().x;
    assert!((x - 0.5).abs() < 0.01, "at {x} after a second");
}
