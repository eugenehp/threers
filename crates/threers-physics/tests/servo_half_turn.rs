//! An angle servo held at a half turn stays there. Its joint's angle is
//! read from a quaternion, and a body's quaternion may change sign without
//! the body turning: the reading then jumps a whole turn, and the servo
//! used to see an error of a revolution and swing the joint round.
#![cfg(feature = "mechanism")]

use threers_physics::prelude::*;

#[test]
fn a_servo_at_a_half_turn_holds() {
    let mut world = World::new()
        .with_gravity(Vector3::new(0.0, 0.0, 0.0))
        .with_timestep_hz(240.0);
    let base = world.add_body(RigidBody::fixed().collider(Collider::new(Shape::ball(0.05))));
    // The arm starts turned a half turn from the base about Y.
    let half = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), std::f32::consts::PI);
    let arm = world.add_body(
        RigidBody::dynamic()
            .collider(
                Collider::new(Shape::cuboid(0.3, 0.02, 0.02)).groups(InteractionGroups::new(0, 0)),
            )
            .position(Isometry::new(Vector3::new(0.0, 0.0, 0.0), half))
            .mass(2.0),
    );
    let hinge = Joint::revolute_at_point(
        world.bodies(),
        arm,
        base,
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let id = world.add_joint(hinge);
    let start = world.joint_angle(id).unwrap();
    world.joint_mut(id).unwrap().servo = Some(Servo::new(start, 50.0).response(20.0, 1.0));
    let mut worst = 0.0f32;
    for k in 0..480 {
        // A small disturbance, one way and then the other, about the half turn.
        let push = if (k / 60) % 2 == 0 { 0.5 } else { -0.5 };
        world
            .body_mut(arm)
            .unwrap()
            .add_torque(Vector3::new(0.0, push, 0.0));
        // Halfway, the same rotation written with the other sign, as a pose
        // set from a frame may be: nothing turns.
        if k == 240 {
            let b = world.body_mut(arm).unwrap();
            let q = b.rotation();
            b.set_rotation(Quaternion::new(-q.x, -q.y, -q.z, -q.w));
        }
        world.step(1.0 / 240.0);
        let q = world.body(arm).unwrap().rotation();
        let turned = 2.0 * q.y.abs().atan2(q.w.abs());
        worst = worst.max((turned - std::f32::consts::PI).abs());
    }
    assert!(worst < 0.05, "the arm swung {worst} rad off its half turn");
}
