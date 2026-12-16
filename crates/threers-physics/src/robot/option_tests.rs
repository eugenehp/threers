//! The model's `<option>`s, contact settings and delays, end to end.

use super::{spawn_robot, RobotOptions, SpawnedRobot};
use crate::world::World;
use threers::loaders::robot::{parse_mjcf, NoAssets};
use threers::math::Vector3;

fn build(doc: &str, options: RobotOptions) -> (World, SpawnedRobot) {
    let model = parse_mjcf(doc, &NoAssets).unwrap();
    let mut world = World::new();
    let robot = spawn_robot(&model, &mut world, None, &options);
    assert!(
        !robot.warnings.iter().any(|w| w.contains("left out")),
        "{:?}",
        robot.warnings
    );
    (world, robot)
}

fn run(world: &mut World, robot: &mut SpawnedRobot, seconds: f32) {
    let steps = (seconds / world.timestep).round() as usize;
    for _ in 0..steps {
        robot.step_fixed(world);
    }
}

fn velocity(world: &World, robot: &SpawnedRobot, body: &str) -> Vector3 {
    world.body(robot.bodies[body]).unwrap().linear_velocity
}

/// A 0.1 m cube of 0.5 kg falling through water reaches MuJoCo's
/// inertia-box terminal velocity: weight = ½ ρ A v², v = √(2 m g / (ρ A)).
#[test]
fn inertia_box_terminal_velocity() {
    let (mut world, mut robot) = build(
        r#"<mujoco><option density="1000"/><worldbody><body name="cube" pos="0 0 10"><freejoint/>
          <geom type="box" size=".05 .05 .05" mass=".5"/></body></worldbody></mujoco>"#,
        RobotOptions::default(),
    );
    run(&mut world, &mut robot, 3.0);
    let want = (2.0 * 0.5 * 9.81 / (1000.0 * 0.01f32)).sqrt();
    let v = velocity(&world, &robot, "cube");
    assert!((v.y + want).abs() < 0.02 * want, "{v:?} vs {want}");
}

/// A sphere with `fluidshape="ellipsoid"`: its blunt drag, ½ ρ π r² v²
/// (projected and largest areas the same), sets its terminal velocity.
#[test]
fn ellipsoid_terminal_velocity() {
    let (mut world, mut robot) = build(
        r#"<mujoco><option density="1000"/><worldbody><body name="ball" pos="0 0 10"><freejoint/>
          <geom size=".05" mass=".5" fluidshape="ellipsoid" fluidcoef=".5 .25 1.5 1 1"/></body></worldbody></mujoco>"#,
        RobotOptions::default(),
    );
    run(&mut world, &mut robot, 3.0);
    let area = std::f32::consts::PI * 0.05 * 0.05;
    let want = (0.5 * 9.81 / (0.5 * 1000.0 * area)).sqrt();
    let v = velocity(&world, &robot, "ball");
    assert!((v.y + want).abs() < 0.02 * want, "{v:?} vs {want}");
}

/// Wind carries a body along until it moves with it.
#[test]
fn wind_carries() {
    let (mut world, mut robot) = build(
        r#"<mujoco><option density="1.2" wind="0 0 2"/><worldbody><body name="kite" pos="0 0 1"><freejoint/>
          <geom type="box" size=".5 .5 .01" mass=".05"/></body></worldbody></mujoco>"#,
        RobotOptions::default(),
    );
    world.gravity = Vector3::ZERO;
    run(&mut world, &mut robot, 20.0);
    // Face-on: the model's Z is this world's Y.
    let v = velocity(&world, &robot, "kite");
    assert!((v.y - 2.0).abs() < 0.02 && v.x.abs() < 1e-3, "{v:?}");
}

/// `gravcomp="1"` holds a body up; one half lets it fall at half gravity.
#[test]
fn gravity_compensation() {
    let (mut world, mut robot) = build(
        r#"<mujoco><worldbody>
          <body name="held" pos="0 0 1" gravcomp="1"><freejoint/><geom size=".1"/></body>
          <body name="half" pos="2 0 1" gravcomp=".5"><freejoint/><geom size=".1"/></body></worldbody></mujoco>"#,
        RobotOptions::default(),
    );
    run(&mut world, &mut robot, 0.5);
    assert!(velocity(&world, &robot, "held").length() < 1e-4);
    let v = velocity(&world, &robot, "half").y;
    assert!((v + 0.5 * 9.81 * 0.5).abs() < 0.05, "{v}");
}

/// MuJoCo's filter: a ball whose contype meets nothing's conaffinity, and
/// whose conaffinity meets nothing's contype, falls through the floor; an
/// explicit pair catches another.
#[test]
fn contact_filters_and_pairs() {
    let (mut world, mut robot) = build(
        r#"<mujoco><worldbody><geom name="floor" type="plane" size="5 5 .1"/>
          <body name="ghost" pos="0 0 .5"><freejoint/><geom size=".1" contype="2" conaffinity="2"/></body>
          <body name="one_way" pos="1 0 .5"><freejoint/><geom size=".1" contype="0" conaffinity="1"/></body>
          <body name="paired" pos="2 0 .5"><freejoint/><geom name="p" size=".1" contype="0" conaffinity="0"/></body></worldbody>
          <contact><pair geom1="floor" geom2="p" margin=".02"/></contact></mujoco>"#,
        RobotOptions::default(),
    );
    run(&mut world, &mut robot, 1.0);
    let y = |b: &str| world.body(robot.bodies[b]).unwrap().translation().y;
    assert!(y("ghost") < -1.0, "falls through: {}", y("ghost"));
    assert!(
        (y("one_way") - 0.1).abs() < 0.01,
        "either way is enough: {}",
        y("one_way")
    );
    assert!(
        (y("paired") - 0.12).abs() < 0.01,
        "held by its pair, at its margin: {}",
        y("paired")
    );
}

/// A delayed motor does nothing until its delay has passed; a delayed
/// sensor reports late.
#[test]
fn delays() {
    let (mut world, mut robot) = build(
        r#"<mujoco><worldbody><body name="b"><joint name="j" axis="0 0 1"/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/></body></worldbody>
          <actuator><motor name="m" joint="j" delay=".1" nsample="20"/></actuator>
          <sensor><jointvel name="late" joint="j" delay=".05" nsample="20"/><jointvel name="now" joint="j"/></sensor></mujoco>"#,
        RobotOptions::default(),
    );
    world.gravity = Vector3::ZERO;
    let dt = world.timestep;
    robot.set_control(&mut world, "m", 1.0);
    assert_eq!(robot.control("m"), Some(1.0), "as set");
    // Joint velocity under 1 N·m on I = 1 is t − 0.1 once it starts.
    run(&mut world, &mut robot, 0.1 - 0.5 * dt);
    assert!(robot.sensor("now").unwrap()[0].abs() < 1e-6, "not yet");
    run(&mut world, &mut robot, 0.2);
    let t = world.time() as f32;
    let now = robot.sensor("now").unwrap()[0];
    assert!((now - (t - 0.1)).abs() < 2.0 * dt, "{now} at {t}");
    let late = robot.sensor("late").unwrap()[0];
    assert!((late - (now - 0.05)).abs() < 2.0 * dt, "{late} vs {now}");
}

/// `use_model_options` takes the model's step and its gravity flag.
#[test]
fn model_options_for_the_world() {
    let doc = r#"<mujoco><option timestep=".004"><flag gravity="disable"/></option>
      <worldbody><body name="b" pos="0 0 1"><freejoint/><geom size=".1"/></body></worldbody></mujoco>"#;
    let (world, robot) = build(doc, RobotOptions::default());
    assert_eq!(robot.options.timestep, 0.004);
    assert!(
        world.timestep != 0.004 && world.gravity.length() > 9.0,
        "reported only"
    );
    let (world, _) = build(
        doc,
        RobotOptions {
            use_model_options: true,
            ..Default::default()
        },
    );
    assert_eq!((world.timestep, world.gravity), (0.004, Vector3::ZERO));
}

/// The soft contact's resting penetration, as MuJoCo's: where the reference
/// spring and the impedance blend hold the weight — `depth = (1 − d)·g /
/// (K·d²)` with `d` from `solimp` at that depth.
#[test]
fn soft_contact_rests_at_mujocos_depth() {
    for (solref, label) in [("0.02 1", "default"), ("0.1 1", "soft")] {
        let (mut world, mut robot) = build(
            &format!(
                r#"<mujoco><worldbody><geom type="plane" size="5 5 .1" solref="{solref}"/>
                  <body name="ball" pos="0 0 .2"><freejoint/><geom size=".1" solref="{solref}"/></body></worldbody></mujoco>"#
            ),
            RobotOptions::default(),
        );
        run(&mut world, &mut robot, 3.0);
        let depth = 0.1 - world.body(robot.bodies["ball"]).unwrap().translation().y;
        let params = crate::contact_model::ContactParams {
            condim: 3,
            friction: [1.0; 5],
            solref: if label == "soft" {
                [0.1, 1.0]
            } else {
                [0.02, 1.0]
            },
            solimp: [0.9, 0.95, 0.001, 0.5, 2.0],
        };
        let h = world.timestep / world.substeps.max(1) as f32;
        let (k, _) = params.stiffness_and_damping(h);
        let mut want = 0.001;
        for _ in 0..200 {
            let d = params.impedance(want);
            want = (1.0 - d) * 9.81 / (k * d * d);
        }
        assert!(
            (depth - want).abs() < 0.025 * want,
            "{label}: {depth} vs {want}"
        );
    }
}

/// Torsional friction (`condim="4"`): a ball spinning on its contact point
/// slows at μ_t·m·g / I; with `condim="3"` nothing resists the spin.
#[test]
fn torsional_friction() {
    let spin = |condim: u32| {
        let (mut world, mut robot) = build(
            &format!(
                r#"<mujoco><worldbody><geom type="plane" size="5 5 .1"/>
                  <body name="ball" pos="0 0 .1"><freejoint/><geom size=".1" mass="1" condim="{condim}" friction="1 .005 0"/></body></worldbody></mujoco>"#
            ),
            RobotOptions::default(),
        );
        run(&mut world, &mut robot, 0.2);
        world
            .body_mut(robot.bodies["ball"])
            .unwrap()
            .angular_velocity = Vector3::new(0.0, 5.0, 0.0);
        run(&mut world, &mut robot, 0.2);
        world.body(robot.bodies["ball"]).unwrap().angular_velocity.y
    };
    let decel = 0.005 * 9.81 / (0.4 * 0.01);
    assert!((spin(4) - (5.0 - 0.2 * decel)).abs() < 0.15, "{}", spin(4));
    assert!((spin(3) - 5.0).abs() < 1e-3, "{}", spin(3));
}

/// Rolling friction (`condim="6"`): a rolling ball slows by a torque τ
/// over (1.4·m·r), τ the rolling friction MuJoCo's pyramid leaves beside
/// the sliding friction that keeps it rolling — |f|/μ_s + τ/μ_r = N with
/// |f| = τ / (1.4·r) — so τ = N / (1/μ_r + 1/(1.4·r·μ_s)).
#[test]
fn rolling_friction() {
    let speed = |condim: u32| {
        let (mut world, mut robot) = build(
            &format!(
                r#"<mujoco><worldbody><geom type="plane" size="50 50 .1"/>
                  <body name="ball" pos="0 0 .1"><freejoint/><geom size=".1" mass="1" condim="{condim}" friction="1 .005 .01"/></body></worldbody></mujoco>"#
            ),
            RobotOptions::default(),
        );
        run(&mut world, &mut robot, 0.2);
        let b = world.body_mut(robot.bodies["ball"]).unwrap();
        // Rolling without slipping along +X: ω = v / r about −Z.
        b.linear_velocity = Vector3::new(2.0, 0.0, 0.0);
        b.angular_velocity = Vector3::new(0.0, 0.0, -20.0);
        run(&mut world, &mut robot, 1.0);
        world.body(robot.bodies["ball"]).unwrap().linear_velocity.x
    };
    let torque = 9.81 / (1.0 / 0.01 + 1.0 / (1.4 * 0.1 * 1.0));
    let decel = torque / (1.4 * 0.1);
    assert!(
        (speed(6) - (2.0 - decel)).abs() < 0.02,
        "{} vs {}",
        speed(6),
        2.0 - decel
    );
    assert!((speed(3) - 2.0).abs() < 0.01, "{}", speed(3));
}

/// `condim="1"`: no friction at all — a box slides down a 20° slope at
/// g·sin 20°, where with friction it holds.
#[test]
fn frictionless_contacts() {
    let slide = |condim: u32| {
        let (mut world, mut robot) = build(
            &format!(
                r#"<mujoco><worldbody><geom type="box" size="5 5 .1" euler="0 20 0" condim="{condim}"/>
                  <body name="box" pos="0 0 .3" euler="0 20 0"><freejoint/><geom type="box" size=".1 .1 .1" condim="{condim}"/></body></worldbody></mujoco>"#
            ),
            RobotOptions::default(),
        );
        run(&mut world, &mut robot, 0.5);
        world
            .body(robot.bodies["box"])
            .unwrap()
            .linear_velocity
            .length()
    };
    assert!(slide(3) < 0.05, "held: {}", slide(3));
    let want = 9.81 * 20f32.to_radians().sin() * 0.5;
    assert!(
        (slide(1) - want).abs() < 0.15 * want,
        "{} vs {want}",
        slide(1)
    );
}

/// Elliptic cones: friction is μ·N whichever way a body slides. MuJoCo's
/// pyramid allows μ·N along an axis of the contact frame but μ·N/√2 along
/// a diagonal. (Both geoms take μ: MuJoCo uses the larger of the two.)
#[test]
fn elliptic_cones() {
    let decel = |cone: &str, diagonal: bool| {
        let (mut world, mut robot) = build(
            &format!(
                r#"<mujoco><option cone="{cone}"/><worldbody><geom type="plane" size="50 50 .1" friction=".3"/>
                  <body name="box" pos="0 0 .1"><freejoint/><geom type="box" size=".1 .1 .1" friction=".3"/></body></worldbody></mujoco>"#
            ),
            RobotOptions {
                use_model_options: true,
                ..Default::default()
            },
        );
        world.timestep = 1.0 / 240.0;
        run(&mut world, &mut robot, 0.2);
        let v0 = 2.0f32;
        // The contact frame on a floor is X and −Z.
        world.body_mut(robot.bodies["box"]).unwrap().linear_velocity = if diagonal {
            Vector3::new(v0 / 2f32.sqrt(), 0.0, v0 / 2f32.sqrt())
        } else {
            Vector3::new(v0, 0.0, 0.0)
        };
        run(&mut world, &mut robot, 0.25);
        (v0 - world
            .body(robot.bodies["box"])
            .unwrap()
            .linear_velocity
            .length())
            / 0.25
    };
    let mu_g = 0.3 * 9.81;
    for diagonal in [false, true] {
        let e = decel("elliptic", diagonal);
        assert!((e - mu_g).abs() < 0.1 * mu_g, "elliptic {diagonal}: {e}");
    }
    let along = decel("pyramidal", false);
    assert!((along - mu_g).abs() < 0.1 * mu_g, "{along}");
    let across = decel("pyramidal", true);
    assert!((across - mu_g / 2f32.sqrt()).abs() < 0.1 * mu_g, "{across}");
}
