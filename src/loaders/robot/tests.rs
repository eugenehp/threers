use super::*;
use std::f32::consts::FRAC_PI_2;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

fn near_v(a: Vector3, b: Vector3) -> bool {
    (a - b).length() < 1e-5
}

/// One triangle, as an ASCII STL.
const TRIANGLE_STL: &str = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n";

fn files(reference: &str) -> Option<Vec<u8>> {
    match reference {
        "package://arm/meshes/tri.stl" | "meshes/tri.stl" => Some(TRIANGLE_STL.as_bytes().to_vec()),
        // Included inside <worldbody>: its top level's children go in place.
        "parts.xml" => Some(
            br#"<mujoco><body name="included" pos="0 0 3"><geom size=".1"/></body></mujoco>"#
                .to_vec(),
        ),
        _ => None,
    }
}

const ARM_URDF: &str = r#"<?xml version="1.0"?>
<robot name="arm">
  <!-- a named material, referred to below -->
  <material name="blue"><color rgba="0 0 1 1"/></material>
  <link name="base">
    <visual><geometry><box size="0.2 0.4 0.6"/></geometry><material name="blue"/></visual>
    <collision><geometry><cylinder radius="0.1" length="0.5"/></geometry></collision>
  </link>
  <link name="upper">
    <inertial>
      <origin xyz="0 0 0.25" rpy="0 0 1.5707963"/>
      <mass value="2"/>
      <inertia ixx="1" iyy="2" izz="3" ixy="0" ixz="0" iyz="0"/>
    </inertial>
    <visual><geometry><mesh filename="package://arm/meshes/tri.stl" scale="2 2 2"/></geometry></visual>
  </link>
  <link name="tool"/>
  <link name="wheel"/>
  <joint name="shoulder" type="revolute">
    <parent link="base"/><child link="upper"/>
    <origin xyz="0 0 0.5" rpy="0 0 1.5707963"/>
    <axis xyz="0 1 0"/>
    <limit lower="-1" upper="2" effort="10" velocity="1"/>
    <dynamics damping="0.5" friction="0.1"/>
  </joint>
  <joint name="mount" type="fixed">
    <parent link="upper"/><child link="tool"/>
    <origin xyz="0 0 1"/>
  </joint>
  <joint name="spin" type="continuous">
    <parent link="upper"/><child link="wheel"/>
    <limit lower="-1" upper="1"/>
  </joint>
  <transmission name="t"/>
</robot>"#;

#[test]
fn urdf_reads_links_joints_inertia_and_geometry() {
    let m = parse_urdf(ARM_URDF, &files).unwrap();
    assert_eq!(m.name, "arm");
    let names: Vec<&str> = m.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(
        names,
        ["base", "upper", "tool", "wheel"],
        "parents before children"
    );
    let upper = &m.bodies[1];
    assert_eq!(upper.parent, Some(0));
    assert!(near_v(upper.pose.position, Vector3::new(0.0, 0.0, 0.5)));
    // rpy yaw a quarter turn: +X goes to +Y.
    assert!(near_v(
        upper.pose.transform_vector(Vector3::new(1.0, 0.0, 0.0)),
        Vector3::new(0.0, 1.0, 0.0)
    ));
    let j = &upper.joints[0];
    assert_eq!(
        (j.name.as_str(), j.kind),
        ("shoulder", RobotJointKind::Hinge)
    );
    assert!(near_v(j.axis, Vector3::new(0.0, 1.0, 0.0)));
    assert_eq!(j.range, Some((-1.0, 2.0)));
    assert!(near(j.damping, 0.5) && near(j.friction, 0.1));

    // The inertia was given in a frame turned a quarter about Z: ixx and iyy swap.
    let i = upper.inertial.unwrap();
    assert!(near(i.mass, 2.0) && near_v(i.center, Vector3::new(0.0, 0.0, 0.25)));
    assert!(
        near(i.inertia[0], 2.0) && near(i.inertia[1], 1.0) && near(i.inertia[2], 3.0),
        "{:?}",
        i.inertia
    );

    // A fixed joint welds: no joints. A continuous one has no range.
    assert!(m.bodies[2].joints.is_empty());
    assert!(near_v(
        m.bodies[2].pose.position,
        Vector3::new(0.0, 0.0, 1.0)
    ));
    assert_eq!(m.bodies[3].joints[0].range, None);

    // Geometry: full box size halved, cylinder length halved, named material, scaled mesh.
    let base = &m.bodies[0];
    assert!(
        matches!(base.geoms[0].shape, GeomShape::Box { half_extents } if near_v(half_extents, Vector3::new(0.1, 0.2, 0.3)))
    );
    assert_eq!(
        base.geoms[0].usage,
        GeomUse {
            collision: false,
            visual: true
        }
    );
    assert_eq!(base.geoms[0].rgba, Some([0.0, 0.0, 1.0, 1.0]));
    assert!(
        matches!(base.geoms[1].shape, GeomShape::Cylinder { radius, half_length } if near(radius, 0.1) && near(half_length, 0.25))
    );
    assert!(base.geoms[1].usage.collision);
    let GeomShape::Mesh { geometry } = &upper.geoms[0].shape else {
        panic!("mesh")
    };
    let p = &geometry.get_attribute("position").unwrap().array;
    assert!(p.iter().any(|&v| near(v, 2.0)), "scaled by 2: {p:?}");

    // The transmission has no type: not a simple one, so named, not read.
    assert!(m.warnings.iter().any(|w| w.contains("transmission")));
}

#[test]
fn urdf_reports_what_it_cannot_read() {
    let missing = ARM_URDF.replace(
        "package://arm/meshes/tri.stl",
        "package://arm/meshes/gone.stl",
    );
    let m = parse_urdf(&missing, &files).unwrap();
    assert!(m.bodies[1].geoms.is_empty());
    assert!(m.warnings.iter().any(|w| w.contains("gone.stl")));

    let undefined = r#"<robot name="r"><link name="a"/><joint name="j" type="fixed"><parent link="a"/><child link="b"/></joint></robot>"#;
    assert!(
        matches!(parse_urdf(undefined, &NoAssets), Err(RobotLoadError::Invalid(e)) if e.contains("\"b\""))
    );
    let looped = r#"<robot name="r"><link name="a"/><link name="b"/>
        <joint name="1" type="fixed"><parent link="a"/><child link="b"/></joint>
        <joint name="2" type="fixed"><parent link="b"/><child link="a"/></joint></robot>"#;
    assert!(matches!(
        parse_urdf(looped, &NoAssets),
        Err(RobotLoadError::Invalid(_))
    ));
    assert!(matches!(
        parse_urdf("<mujoco/>", &NoAssets),
        Err(RobotLoadError::NotThisFormat(_))
    ));
}

const MJCF: &str = r#"
<mujoco model="m">
  <compiler angle="degree" eulerseq="zyx" meshdir="meshes"/>
  <option gravity="0 0 -5"/>
  <asset>
    <mesh file="tri.stl" scale="1 1 1"/>
    <material name="red" rgba="1 0 0 1"/>
  </asset>
  <default>
    <geom type="capsule" density="500"/>
    <joint damping="1"/>
    <default class="limb">
      <joint range="-90 45"/>
      <default class="stiff"><joint stiffness="7"/></default>
    </default>
    <default class="ghost"><geom contype="0" conaffinity="0" group="1"/></default>
  </default>
  <worldbody>
    <geom name="floor" type="plane" size="0 0 1" material="red"/>
    <body name="root" pos="0 0 1" childclass="limb">
      <freejoint name="free"/>
      <geom name="trunk" fromto="0 0 0 0 0.2 0" size="0.05"/>
      <geom name="shell" type="mesh" mesh="tri" class="ghost"/>
      <body name="arm" pos="0.1 0 0" euler="90 0 0">
        <joint name="a1" axis="1 0 0" class="stiff"/>
        <joint name="a2" axis="0 1 0"/>
        <geom name="arm" type="box" size="0.1 0.2 0.3" rgba="0 1 0 0.5"/>
        <body name="hand" xyaxes="0 1 0 -1 0 0">
          <inertial pos="0 0 0.1" mass="3" diaginertia="1 2 3"/>
          <joint name="h" type="slide" range="-0.5 0.5" ref="0.1"/>
        </body>
      </body>
    </body>
    <include file="parts.xml"/>
  </worldbody>
  <contact><exclude body1="root" body2="hand"/></contact>
  <actuator><motor joint="a1"/></actuator>
</mujoco>"#;

#[test]
fn mjcf_resolves_defaults_units_and_orientations() {
    let m = parse_mjcf(MJCF, &files).unwrap();
    let names: Vec<&str> = m.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["world", "root", "arm", "hand", "included"]);
    assert_eq!(m.gravity, Some(Vector3::new(0.0, 0.0, -5.0)));

    // The world's plane, coloured by its material.
    let floor = &m.bodies[0].geoms[0];
    assert!(matches!(floor.shape, GeomShape::Plane { .. }));
    assert!(near(floor.rgba.unwrap()[0], 1.0));

    let root = &m.bodies[1];
    assert_eq!(root.joints[0].kind, RobotJointKind::Free);
    // fromto: a capsule centred between the points, along +Y, half its length.
    let trunk = &root.geoms[0];
    assert!(
        matches!(trunk.shape, GeomShape::Capsule { radius, half_length } if near(radius, 0.05) && near(half_length, 0.1))
    );
    assert!(near_v(trunk.pose.position, Vector3::new(0.0, 0.1, 0.0)));
    assert!(near_v(
        trunk.pose.transform_vector(Vector3::new(0.0, 0.0, 1.0)),
        Vector3::new(0.0, 1.0, 0.0)
    ));
    assert_eq!(trunk.density, Some(500.0), "from the main default");
    // A class without collision: visual only (group 1 is drawn).
    assert_eq!(
        root.geoms[1].usage,
        GeomUse {
            collision: false,
            visual: true
        }
    );
    assert!(
        matches!(root.geoms[1].shape, GeomShape::Mesh { .. }),
        "from meshdir"
    );

    // childclass "limb" gives the range (degrees → radians); class "stiff" adds stiffness.
    let arm = &m.bodies[2];
    let (a1, a2) = (&arm.joints[0], &arm.joints[1]);
    let (lo, hi) = a1.range.unwrap();
    assert!(near(lo, -FRAC_PI_2) && near(hi, 45f32.to_radians()));
    assert!(near(a1.stiffness, 7.0) && near(a1.damping, 1.0));
    assert!(near(a2.stiffness, 0.0) && a2.range.is_some());
    // euler="90 0 0" in zyx: a quarter turn about Z first — +X goes to +Y.
    assert!(near_v(
        arm.pose.transform_vector(Vector3::new(1.0, 0.0, 0.0)),
        Vector3::new(0.0, 1.0, 0.0)
    ));
    assert!(near(arm.geoms[0].rgba.unwrap()[3], 0.5));

    // xyaxes: the body's X along the parent's Y, its Y along -X.
    let hand = &m.bodies[3];
    assert!(near_v(
        hand.pose.transform_vector(Vector3::new(1.0, 0.0, 0.0)),
        Vector3::new(0.0, 1.0, 0.0)
    ));
    assert!(near_v(
        hand.pose.transform_vector(Vector3::new(0.0, 0.0, 1.0)),
        Vector3::new(0.0, 0.0, 1.0)
    ));
    let h = &hand.joints[0];
    assert_eq!(h.kind, RobotJointKind::Slide);
    assert_eq!(
        h.range,
        Some((-0.5, 0.5)),
        "a slide's range is a length, not an angle"
    );
    assert!(near(h.reference, 0.1));
    let i = hand.inertial.unwrap();
    assert!(near(i.mass, 3.0) && i.inertia == [1.0, 2.0, 3.0, 0.0, 0.0, 0.0]);

    // <include> splices in its bodies; <exclude> names a pair.
    assert!(near_v(
        m.bodies[4].pose.position,
        Vector3::new(0.0, 0.0, 3.0)
    ));
    assert_eq!(m.excluded_pairs, [(1, 3)]);
    assert_eq!(
        m.actuators[0].target,
        ActuatorTarget::Joint("a1".into()),
        "the motor is read"
    );
}

#[test]
fn mjcf_radians_and_world_poses() {
    let doc = r#"<mujoco><compiler angle="radian"/><worldbody>
        <body name="a" pos="1 0 0" axisangle="0 0 1 1.5707963"><joint range="-1 1"/>
          <body name="b" pos="1 0 0"/></body></worldbody></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    assert_eq!(m.bodies[0].joints[0].range, Some((-1.0, 1.0)));
    let field = parse_mjcf(
        r#"<mujoco><option magnetic="0.2 0 -0.4"/></mujoco>"#,
        &NoAssets,
    )
    .unwrap();
    assert_eq!(field.magnetic, Some(Vector3::new(0.2, 0.0, -0.4)));
    // b is 1 along a's X, which a's quarter turn points along world +Y.
    let poses = m.world_poses();
    assert!(
        near_v(poses[1].position, Vector3::new(1.0, 1.0, 0.0)),
        "{:?}",
        poses[1].position
    );
    assert!(
        parse_robot(doc, &NoAssets).is_ok(),
        "told apart by the root"
    );
    assert!(matches!(
        parse_robot("<scene/>", &NoAssets),
        Err(RobotLoadError::NotThisFormat(_))
    ));
}

#[test]
fn mjcf_actuators() {
    let doc = r#"<mujoco><default><motor ctrlrange="-1 1"/><default class="arm"><position kp="30"/></default></default>
      <worldbody><body name="b"><joint name="j"/><geom size=".1"/></body></worldbody>
      <actuator>
        <motor name="m" joint="j" gear="40"/>
        <position name="p" joint="j" class="arm" kv="3" forcerange="-5 5"/>
        <velocity name="v" joint="j" kv="2" ctrllimited="false" ctrlrange="-9 9"/>
        <general name="servo" joint="j" gainprm="12" biastype="affine" biasprm="0 -12 -1.5"/>
        <general name="odd" joint="j" gainprm="12" biastype="affine" biasprm="1 -12 0"/>
        <motor name="t" tendon="tendon"/>
        <muscle name="mu" joint="j"/>
      </actuator></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    let names: Vec<&str> = m.actuators.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["m", "p", "v", "servo", "odd", "t", "mu"]);
    assert_eq!(
        m.actuators[5].target,
        ActuatorTarget::Tendon("tendon".into())
    );
    let a = &m.actuators;
    assert_eq!(a[0].kind, ActuatorKind::Motor { gain: 1.0 });
    assert_eq!(
        (a[0].gear, a[0].ctrl_range),
        (40.0, Some((-1.0, 1.0))),
        "range from the default"
    );
    assert_eq!(
        a[1].kind,
        ActuatorKind::Position { kp: 30.0, kv: 3.0 },
        "kp from its class"
    );
    assert_eq!(a[1].force_range, Some((-5.0, 5.0)));
    assert_eq!(a[2].kind, ActuatorKind::Velocity { kv: 2.0 });
    assert_eq!(a[2].ctrl_range, None, "ctrllimited=false");
    assert_eq!(
        a[3].kind,
        ActuatorKind::Position { kp: 12.0, kv: 1.5 },
        "a general servo"
    );
    // Not a plain servo (its bias has a constant): the general model.
    let ActuatorKind::General(odd) = &a[4].kind else {
        panic!("general")
    };
    assert_eq!(
        (odd.gain, odd.bias),
        (
            ActuatorGain::Fixed(12.0),
            ActuatorBias::Affine([1.0, -12.0, 0.0])
        )
    );
    let ActuatorKind::General(mu) = &a[6].kind else {
        panic!("muscle")
    };
    assert!(
        matches!(mu.dynamics, ActuatorDynamics::Muscle { tau_act, tau_deact, .. } if tau_act == 0.01 && tau_deact == 0.04)
    );
    assert!(matches!(mu.gain, ActuatorGain::Muscle(p) if p == MuscleParams::default()));
}

#[test]
fn mjcf_actuator_shortcuts() {
    let doc = r#"<mujoco><worldbody><body name="b"><joint name="j"/><geom size=".1"/><site name="s"/></body></worldbody>
      <actuator>
        <position name="slow" joint="j" kp="10" kv="1" timeconst="0.2"/>
        <intvelocity name="iv" joint="j" kp="5" actrange="-1 1"/>
        <damper name="d" joint="j" kv="3"/>
        <cylinder name="c" joint="j" diameter="2" timeconst="0.5" bias="1 2 3"/>
        <muscle name="m" joint="j" timeconst="0.02 0.06" force="100" lengthrange="0.1 0.3"/>
        <adhesion name="glue" body="b" gain="7" ctrlrange="0 1"/>
        <motor name="wrench" site="s" gear="0 0 1 0 0 0.5"/>
        <general name="g" joint="j" dyntype="filter" dynprm="0.3" gaintype="affine" gainprm="1 2 3" biastype="none"/>
      </actuator></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    assert!(m.warnings.is_empty(), "{:?}", m.warnings);
    let general = |k: usize| match &m.actuators[k].kind {
        ActuatorKind::General(g) => (**g).clone(),
        other => panic!("{other:?}"),
    };
    let slow = general(0);
    assert_eq!(slow.dynamics, ActuatorDynamics::FilterExact { tau: 0.2 });
    assert_eq!(
        (slow.gain, slow.bias),
        (
            ActuatorGain::Fixed(10.0),
            ActuatorBias::Affine([0.0, -10.0, -1.0])
        )
    );
    let iv = general(1);
    assert_eq!(
        (iv.dynamics, iv.act_range),
        (ActuatorDynamics::Integrator, Some((-1.0, 1.0)))
    );
    assert_eq!(general(2).gain, ActuatorGain::Affine([0.0, 0.0, -3.0]));
    let c = general(3);
    assert_eq!(c.dynamics, ActuatorDynamics::Filter { tau: 0.5 });
    assert!(
        matches!(c.gain, ActuatorGain::Fixed(a) if (a - std::f32::consts::PI).abs() < 1e-6),
        "π·2²/4"
    );
    assert_eq!(c.bias, ActuatorBias::Affine([1.0, 2.0, 3.0]));
    let mu = general(4);
    assert!(matches!(mu.gain, ActuatorGain::Muscle(p) if p.force == 100.0));
    assert_eq!(mu.length_range, Some((0.1, 0.3)));
    assert_eq!(m.actuators[5].target, ActuatorTarget::Body("b".into()));
    assert_eq!(
        m.actuators[6].target,
        ActuatorTarget::Site {
            site: "s".into(),
            refsite: None,
            gear: [0.0, 0.0, 1.0, 0.0, 0.0, 0.5]
        }
    );
    assert_eq!(general(7).dynamics, ActuatorDynamics::Filter { tau: 0.3 });
}

#[test]
fn mjcf_sites_and_sensors() {
    let doc = r#"<mujoco><default><site size="0.02"/></default><worldbody>
      <site name="origin"/>
      <body name="b" pos="0 0 1"><joint name="j"/><joint name="ball" type="ball"/>
        <geom name="g" size=".1"/>
        <site name="pad" type="box" size=".1 .2 .3" pos="0 0 -.1"/>
        <site name="tip" type="capsule" size=".01 .05"/>
      </body></worldbody>
      <actuator><motor name="m" joint="j"/></actuator>
      <sensor>
        <jointpos name="q" joint="j"/>
        <actuatorfrc name="f" actuator="m" cutoff="5"/>
        <framepos name="p" objtype="body" objname="b"/>
        <framequat name="xq" objtype="xbody" objname="b"/>
        <framelinvel name="gv" objtype="geom" objname="g"/>
        <frameangvel name="sw" objtype="site" objname="pad"/>
        <subtreecom name="c" body="b"/>
        <accelerometer name="acc" site="pad"/>
        <touch name="t" site="pad"/>
        <clock name="time"/>
        <ballquat name="bq" joint="ball"/>
        <force name="push" site="pad"/>
        <torque name="twist" site="pad"/>
        <rangefinder name="range" site="pad"/>
        <magnetometer name="compass" site="pad"/>
        <user name="u" dim="1"/>
        <tactile name="skin"/>
        <framepos name="rel" objtype="body" objname="b" reftype="site" refname="origin"/>
        <framepos name="cam" objtype="camera" objname="c"/>
      </sensor></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    // The world's site makes a world body.
    assert_eq!(m.bodies[0].name, "world");
    let names: Vec<&str> = m.sites.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["origin", "pad", "tip"]);
    assert_eq!(
        m.sites[0].zone,
        SiteZone::Sphere { radius: 0.02 },
        "size from the default"
    );
    assert_eq!(m.sites[1].body, 1);
    assert!(near_v(
        m.sites[1].pose.position,
        Vector3::new(0.0, 0.0, -0.1)
    ));
    assert!(m.sites[1].zone.contains(Vector3::new(0.09, -0.19, 0.29)));
    assert!(!m.sites[1].zone.contains(Vector3::new(0.11, 0.0, 0.0)));
    // Past the cylinder's end, inside its rounded cap — and just outside it.
    assert!(
        m.sites[2].zone.contains(Vector3::new(0.0, 0.005, 0.057)),
        "a capsule's cap"
    );
    assert!(!m.sites[2].zone.contains(Vector3::new(0.0, 0.009, 0.059)));

    let kinds: Vec<(&str, usize)> = m
        .sensors
        .iter()
        .map(|s| (s.name.as_str(), s.kind.dim()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("q", 1),
            ("f", 1),
            ("p", 3),
            ("xq", 4),
            ("gv", 3),
            ("sw", 3),
            ("c", 3),
            ("acc", 3),
            ("t", 1),
            ("time", 1),
            ("bq", 4),
            ("push", 3),
            ("twist", 3),
            ("range", 1),
            ("compass", 3),
            ("u", 1),
            ("rel", 3),
            ("cam", 3)
        ]
    );
    assert_eq!(
        m.sensors[2].kind,
        SensorKind::FramePos(SensorObject::Body("b".into()))
    );
    assert_eq!(
        m.sensors[3].kind,
        SensorKind::FrameQuat(SensorObject::XBody("b".into()))
    );
    assert_eq!(m.sensors[1].cutoff, 5.0);
    assert_eq!(m.sensors[11].kind, SensorKind::Force("pad".into()));
    assert_eq!(m.sensors[12].kind, SensorKind::Torque("pad".into()));
    assert_eq!(m.sensors[13].kind, SensorKind::Rangefinder("pad".into()));
    assert_eq!(m.sensors[14].kind, SensorKind::Magnetometer("pad".into()));
    assert_eq!(m.magnetic, None, "MuJoCo's default");
    assert_eq!(
        m.sensors[16].reference,
        Some(SensorObject::Site("origin".into()))
    );
    assert_eq!(
        m.sensors.last().unwrap().kind,
        SensorKind::FramePos(SensorObject::Camera("c".into()))
    );
    for what in ["tactile sensors"] {
        assert!(
            m.warnings.iter().any(|w| w.contains(what)),
            "{what}: {:?}",
            m.warnings
        );
    }
}

#[test]
fn mjcf_tendons() {
    let doc = r#"<mujoco><worldbody><body name="b"><joint name="j1"/><joint name="j2" axis="0 1 0"/>
        <geom name="wheel" size=".1"/><site name="s1"/><site name="s2"/><site name="side"/></body></worldbody>
      <tendon>
        <spatial name="cable" stiffness="5" damping="0.5" range="0.1 2" frictionloss="1"><site site="s1"/><geom geom="wheel" sidesite="side"/>
          <pulley divisor="2"/><site site="s2"/><site site="s1"/></spatial>
        <fixed name="sum"><joint joint="j1" coef="2"/><joint joint="j2" coef="-0.5"/></fixed>
      </tendon>
      <sensor><tendonpos name="len" tendon="cable"/><tendonvel name="rate" tendon="sum"/></sensor></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    assert_eq!(m.tendons.len(), 2);
    assert_eq!(
        m.tendons[0].path,
        TendonPath::Spatial(vec![
            TendonStep::Site("s1".into()),
            TendonStep::Geom {
                geom: "wheel".into(),
                side_site: Some("side".into())
            },
            TendonStep::Pulley { divisor: 2.0 },
            TendonStep::Site("s2".into()),
            TendonStep::Site("s1".into()),
        ])
    );
    assert_eq!(
        m.tendons[1].path,
        TendonPath::Fixed(vec![("j1".into(), 2.0), ("j2".into(), -0.5)])
    );
    assert_eq!(m.sensors[0].kind, SensorKind::TendonPos("cable".into()));
    assert_eq!(m.sensors[1].kind, SensorKind::TendonVel("sum".into()));
    let cable = &m.tendons[0];
    assert_eq!(cable.range, Some((0.1, 2.0)), "limited by its range");
    assert_eq!(
        (cable.stiffness, cable.damping, cable.spring_length),
        (5.0, 0.5, None)
    );
    assert_eq!(cable.friction, 1.0);
}

#[test]
fn mjcf_equalities() {
    let doc = r#"<mujoco><default><equality active="false"/></default><worldbody/>
      <equality>
        <connect name="c" body1="a" body2="b" anchor="1 2 3"/>
        <connect site1="s1" site2="s2" active="true"/>
        <weld body1="a"/>
        <weld body1="a" relpose="0 0 0 1 0 0 0" torquescale="0.5"/>
        <joint joint1="j1" joint2="j2" polycoef="0.5 2"/>
        <joint joint1="j3"/>
        <tendon tendon1="t1" tendon2="t2" polycoef="0 -1 0 0 0"/>
        <flex flex="f"/>
      </equality></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    let kinds: Vec<&EqualityKind> = m.equalities.iter().map(|e| &e.kind).collect();
    assert_eq!(
        kinds[0],
        &EqualityKind::Connect {
            body1: "a".into(),
            body2: Some("b".into()),
            anchor: Vector3::new(1.0, 2.0, 3.0)
        }
    );
    assert_eq!(
        kinds[1],
        &EqualityKind::ConnectSites {
            site1: "s1".into(),
            site2: "s2".into()
        }
    );
    assert!(matches!(kinds[2], EqualityKind::Weld { body2: None, .. }));
    assert_eq!(
        kinds[4],
        &EqualityKind::Joint {
            joint1: "j1".into(),
            joint2: Some("j2".into()),
            poly: [0.5, 2.0, 0.0, 0.0, 0.0]
        }
    );
    assert_eq!(
        kinds[5],
        &EqualityKind::Joint {
            joint1: "j3".into(),
            joint2: None,
            poly: [0.0, 1.0, 0.0, 0.0, 0.0]
        }
    );
    assert!(matches!(kinds[6], EqualityKind::Tendon { .. }));
    assert_eq!(
        kinds[7],
        &EqualityKind::Flex {
            flex: "f".into(),
            kind: 1,
            cell: [0.0; 3]
        }
    );
    assert_eq!(m.equalities.len(), 8);
    assert!(!m.equalities[0].active, "inactive by default class");
    assert!(m.equalities[1].active);
    let poses: Vec<_> = m.equalities[2..4]
        .iter()
        .map(|e| (e.relpose, e.torque_scale))
        .collect();
    assert_eq!(
        poses,
        [([0.0; 7], 1.0), ([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 0.5)]
    );
    assert_eq!(m.warnings, Vec::<String>::new());
}

#[test]
fn mjcf_more_sensors() {
    let doc = r#"<mujoco><worldbody/><sensor>
        <user name="u" dim="4"/>
        <framelinacc name="la" objtype="site" objname="s"/>
        <subtreeangmom name="am" body="b"/>
        <jointlimitfrc name="lf" joint="j"/>
        <insidesite name="in" objtype="xbody" objname="b" site="s"/>
        <geomfromto name="ft" geom1="g" body2="b" cutoff="1"/>
        <e_kinetic name="ke"/>
        <contact name="c" body1="b" subtree2="t" num="3" data="found force dist" reduce="maxforce"/>
        <framepos name="p" objtype="body" objname="b" reftype="xbody" refname="r"/>
      </sensor></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    let dims: Vec<usize> = m.sensors.iter().map(|s| s.kind.dim()).collect();
    assert_eq!(dims, [4, 3, 3, 1, 1, 6, 1, 15, 3]);
    assert_eq!(
        m.sensors[5].kind,
        SensorKind::GeomFromTo {
            from: GeomSet::Geom("g".into()),
            to: GeomSet::Body("b".into())
        }
    );
    let SensorKind::Contact(c) = &m.sensors[7].kind else {
        panic!("contact")
    };
    assert_eq!(
        (c.body1.as_deref(), c.subtree2.as_deref(), c.num),
        (Some("b"), Some("t"), 3)
    );
    assert_eq!(
        c.data,
        [true, true, false, true, false, false, false, false, false]
    );
    assert_eq!(c.reduce, ContactReduce::MaxForce);
    assert_eq!(
        m.sensors[8].reference,
        Some(SensorObject::XBody("r".into()))
    );
    assert!(m.warnings.is_empty(), "{:?}", m.warnings);
}

#[test]
fn urdf_transmissions() {
    let doc = r#"<robot name="r"><link name="a"/><link name="b"/><link name="c"/>
      <joint name="j" type="revolute"><parent link="a"/><child link="b"/><limit lower="-1" upper="1" effort="100" velocity="1"/></joint>
      <joint name="k" type="revolute"><parent link="b"/><child link="c"/><limit lower="-1" upper="1" effort="5" velocity="1"/></joint>
      <transmission name="t1"><type>transmission_interface/SimpleTransmission</type>
        <joint name="j"><hardwareInterface>hardware_interface/EffortJointInterface</hardwareInterface></joint>
        <actuator name="motor_j"><mechanicalReduction>50</mechanicalReduction></actuator></transmission>
      <transmission name="t2" type="pr2_mechanism_model/SimpleTransmission">
        <joint name="k"/><actuator name="motor_k"><hardwareInterface>EffortJointInterface</hardwareInterface></actuator></transmission>
      <transmission name="t3"><type>transmission_interface/SimpleTransmission</type>
        <joint name="k"><hardwareInterface>hardware_interface/PositionJointInterface</hardwareInterface></joint>
        <actuator name="servo_k"/></transmission>
      <transmission name="t4"><type>transmission_interface/DifferentialTransmission</type></transmission>
    </robot>"#;
    let m = parse_urdf(doc, &NoAssets).unwrap();
    assert_eq!(m.actuators.len(), 2);
    let a = &m.actuators[0];
    assert_eq!((a.name.as_str(), a.gear), ("motor_j", 50.0));
    assert_eq!(a.target, ActuatorTarget::Joint("j".into()));
    assert_eq!(
        a.force_range,
        Some((-2.0, 2.0)),
        "100 N·m at the joint, through 50:1"
    );
    assert_eq!(
        m.actuators[1].force_range,
        Some((-5.0, 5.0)),
        "old format, no reduction"
    );
    for what in ["PositionJointInterface", "DifferentialTransmission"] {
        assert!(
            m.warnings.iter().any(|w| w.contains(what)),
            "{what}: {:?}",
            m.warnings
        );
    }
}

#[test]
fn mjcf_cameras_lights_materials_and_textures() {
    let doc = r#"<mujoco><compiler texturedir="tex"/>
      <visual><headlight ambient=".2 .2 .2" active="0"/></visual>
      <default><light diffuse=".5 .5 .5"/></default>
      <asset>
        <texture name="grid" type="2d" builtin="checker" width="8" height="8" rgb1="1 1 1" rgb2="0 0 0" mark="edge" markrgb="1 0 0"/>
        <texture type="skybox" builtin="gradient" width="16" height="96" rgb1=".3 .5 .7" rgb2="0 0 0"/>
        <texture name="box" builtin="flat" width="4" height="24" rgb1=".5 .5 .5"/>
        <texture name="photo" type="2d" file="photo.png"/>
        <material name="floor" texture="grid" texrepeat="2 3" texuniform="true" reflectance=".2"/>
        <material name="shiny" rgba="1 0 0 1" shininess=".9" emission=".5" metallic=".3"/>
        <material name="layered"><layer role="rgb" texture="box"/></material>
      </asset>
      <worldbody>
        <light name="sun" directional="true" pos="0 0 5" dir="0 1 -1"/>
        <camera name="overview" pos="0 -3 1" xyaxes="1 0 0 0 0 1" fovy="60"/>
        <geom name="ground" type="plane" size="1 1 .1" material="floor"/>
        <body name="b" pos="0 0 1"><geom name="g" size=".1" material="shiny"/>
          <light name="lamp" mode="targetbody" target="b" cutoff="30" attenuation="1 0 .5"/>
          <camera name="eye" mode="trackcom" resolution="640 480" sensorsize=".004 .003" focalpixel="800 800" principal=".002 .0015"/>
          <site name="s"/>
        </body>
      </worldbody>
      <sensor><camprojection name="px" site="s" camera="eye"/></sensor></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    assert!(
        m.warnings.iter().any(|w| w.contains("tex/photo.png")),
        "under texturedir: {:?}",
        m.warnings
    );
    assert_eq!(m.textures.len(), 3, "the photo could not be read");
    let grid = m.texture("grid").unwrap();
    assert_eq!(
        (grid.kind, grid.width, grid.faces.len()),
        (TextureKind::TwoD, 8, 1)
    );
    assert_eq!(&grid.faces[0][0..3], &[255, 0, 0], "edge mark");
    assert_eq!(m.skybox.as_deref(), Some("skybox"), "the unnamed skybox");
    let sky = m.texture("skybox").unwrap();
    assert_eq!(
        (sky.kind, sky.width, sky.height, sky.faces.len()),
        (TextureKind::Skybox, 16, 16, 6)
    );
    assert_eq!(
        m.texture("box").unwrap().kind,
        TextureKind::Cube,
        "MuJoCo's default type"
    );

    let floor = m.material("floor").unwrap();
    assert_eq!(
        (
            floor.texture.as_deref(),
            floor.texrepeat,
            floor.texuniform,
            floor.reflectance,
            floor.rgba
        ),
        (Some("grid"), [2.0, 3.0], true, 0.2, [1.0; 4])
    );
    let shiny = m.material("shiny").unwrap();
    assert_eq!(
        (
            shiny.shininess,
            shiny.emission,
            shiny.metallic,
            shiny.roughness
        ),
        (0.9, 0.5, Some(0.3), None)
    );
    assert_eq!(
        m.material("layered").unwrap().texture.as_deref(),
        Some("box")
    );
    let world = &m.bodies[0];
    assert_eq!(world.geoms[0].material.as_deref(), Some("floor"));
    assert_eq!(m.bodies[1].geoms[0].material.as_deref(), Some("shiny"));
    assert_eq!(
        m.bodies[1].geoms[0].rgba,
        Some([1.0, 0.0, 0.0, 1.0]),
        "the material's colour"
    );

    let sun = &m.lights[0];
    assert_eq!(
        (sun.kind, sun.body, sun.diffuse),
        (LightKind::Directional, 0, [0.5; 3])
    );
    assert!((sun.direction - Vector3::new(0.0, 1.0, -1.0).normalize()).length() < 1e-6);
    let lamp = &m.lights[1];
    assert_eq!(
        (
            lamp.kind,
            lamp.mode.clone(),
            lamp.cutoff,
            lamp.attenuation,
            lamp.body
        ),
        (
            LightKind::Spot,
            CamLightMode::TargetBody("b".into()),
            30.0,
            [1.0, 0.0, 0.5],
            1
        )
    );
    assert_eq!(m.headlight.ambient, [0.2; 3]);
    assert!(!m.headlight.active);

    let over = &m.cameras[0];
    assert_eq!(
        (over.fovy, over.resolution, over.mode.clone()),
        (60.0, [1, 1], CamLightMode::Fixed)
    );
    // xyaxes x = X, y = Z: the camera's −Z looks along the model's +Y.
    let forward = Vector3::new(0.0, 0.0, -1.0).apply_quaternion(over.pose.rotation);
    assert!(
        (forward - Vector3::new(0.0, 1.0, 0.0)).length() < 1e-6,
        "{forward:?}"
    );
    let eye = &m.cameras[1];
    let i = eye.intrinsics.unwrap();
    assert!(
        (i.focal[0] - 0.005).abs() < 1e-7 && (i.focal[1] - 0.005).abs() < 1e-7,
        "800 px of 640 across 4 mm"
    );
    assert_eq!(i.principal, [0.002, 0.0015]);
    let (fx, fy) = eye.focal_pixels();
    assert!((fx - 800.0).abs() < 1e-2 && (fy - 800.0).abs() < 1e-2);
    assert!((eye.fovy_degrees() - 2.0 * (0.0015f32 / 0.005).atan().to_degrees()).abs() < 1e-4);
    assert_eq!(eye.mode, CamLightMode::TrackCom);
    assert_eq!(
        m.sensors[0].kind,
        SensorKind::CamProjection {
            site: "s".into(),
            camera: "eye".into()
        }
    );
    assert_eq!(m.sensors[0].kind.dim(), 2);
}

#[test]
fn mjcf_height_fields() {
    // A 3 × 2 image, darkest at its top row: the top row is +Y, the last.
    let mut rgba = Vec::new();
    for grey in [0u8, 0, 0, 100, 100, 100, 200, 200, 200]
        .chunks(3)
        .flat_map(|r| r.to_vec())
        .collect::<Vec<_>>()
        .chunks(3)
    {
        for &g in grey {
            rgba.extend([g, g, g, 255]);
        }
    }
    let png = crate::utils::png::encode_png(3, 3, &rgba);
    // MuJoCo's binary format: rows, columns, then the floats.
    let mut bin = Vec::new();
    bin.extend(2i32.to_le_bytes());
    bin.extend(2i32.to_le_bytes());
    for v in [1.0f32, 3.0, 5.0, 9.0] {
        bin.extend(v.to_le_bytes());
    }
    let files = move |path: &str| match path {
        "terrain/bumps.png" => Some(png.clone()),
        "terrain/steps.bin" => Some(bin.clone()),
        _ => None,
    };
    let doc = r#"<mujoco><compiler meshdir="terrain"/><asset>
        <hfield name="inline" nrow="2" ncol="3" elevation="2 4 6 2 4 10" size="1 2 .5 .1"/>
        <hfield file="bumps.png" size="1 1 1 .1"/>
        <hfield name="steps" file="steps.bin" size="1 1 2 .1"/>
        <hfield name="blank" nrow="4" ncol="4" size="1 1 1 .1"/>
      </asset><worldbody><geom name="g" type="hfield" hfield="inline"/>
        <geom name="b" type="hfield" hfield="bumps"/><geom name="missing" type="hfield" hfield="nope"/>
        <geom name="s" type="hfield" hfield="steps"/></worldbody></mujoco>"#;
    let m = parse_mjcf(doc, &files).unwrap();
    let GeomShape::HeightField { field } = &m.bodies[0].geoms[0].shape else {
        panic!()
    };
    assert_eq!(
        (field.nrow, field.ncol, field.size),
        (2, 3, [1.0, 2.0, 0.5, 0.1])
    );
    // Normalized: 2..10 onto 0..1; written top row first, as MuJoCo reads
    // it, so the last row written is row 0.
    assert_eq!(field.elevation, [0.0, 0.25, 1.0, 0.0, 0.25, 0.5]);
    assert!(near(field.height(1, 2), 0.25));
    let GeomShape::HeightField { field: bumps } = &m.bodies[0].geoms[1].shape else {
        panic!()
    };
    assert_eq!(bumps.name, "bumps", "named for its file");
    // Row 0 is the image's bottom row (200), the last its top (0).
    assert_eq!((bumps.nrow, bumps.ncol), (3, 3));
    assert_eq!(&bumps.elevation[0..3], &[1.0; 3]);
    assert_eq!(&bumps.elevation[6..9], &[0.0; 3]);
    assert!(
        m.warnings.iter().any(|w| w.contains("\"nope\"")),
        "{:?}",
        m.warnings
    );
    assert_eq!(m.bodies[0].geoms.len(), 3);
    let GeomShape::HeightField { field: steps } = &m.bodies[0].geoms[2].shape else {
        panic!()
    };
    assert_eq!((steps.nrow, steps.ncol), (2, 2));
    assert_eq!(
        steps.elevation,
        [0.0, 0.25, 0.5, 1.0],
        "1, 3, 5, 9 normalized"
    );
    // A bad size is refused.
    assert!(parse_mjcf(
        r#"<mujoco><asset><hfield name="h" nrow="2" ncol="2" size="1 1 0 1"/></asset></mujoco>"#,
        &NoAssets
    )
    .is_err());
}

#[test]
fn mjcf_options_contacts_and_delays() {
    let doc = r#"<mujoco>
      <option timestep=".005" integrator="implicitfast" cone="elliptic" impratio="10" density="1.2" viscosity="2e-5" wind="1 0 0">
        <flag gravity="disable" warmstart="enable" energy="enable"/></option>
      <default><geom condim="4" friction=".7"/></default>
      <worldbody>
        <geom name="floor" type="plane" size="1 1 .1" contype="2" conaffinity="4" margin=".01" gap=".002" priority="1"
              solref=".01 .5" solimp=".8 .9 .01"/>
        <body name="b" gravcomp="1"><freejoint/>
          <geom name="g" size=".1" friction=".3 .02" fluidshape="ellipsoid" fluidcoef=".4 .2"/></body>
      </worldbody>
      <contact><pair geom1="floor" geom2="g" condim="6" friction=".9 .8 .01" margin=".03"/></contact>
      <actuator><motor name="m" joint="j" delay=".01" nsample="8" interp="linear"/><motor name="auto" joint="j" delay=".01"/></actuator>
      <sensor><jointpos name="q" joint="j" delay=".02" nsample="12"/></sensor></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    let o = &m.options;
    assert_eq!(
        (
            o.timestep,
            o.integrator,
            o.elliptic_cones,
            o.impratio,
            o.density,
            o.viscosity,
            o.wind
        ),
        (
            0.005,
            Integrator::ImplicitFast,
            true,
            10.0,
            1.2,
            2e-5,
            Vector3::new(1.0, 0.0, 0.0)
        )
    );
    assert!(!o.flag("gravity") && o.flag("warmstart") && o.flag("energy"));
    assert!(
        o.flag("contact") && !o.flag("sleep"),
        "defaults: disable flags on, enable flags off"
    );
    let floor = &m.bodies[0].geoms[0].contact;
    assert_eq!(
        (
            floor.contype,
            floor.conaffinity,
            floor.condim,
            floor.margin,
            floor.gap,
            floor.priority
        ),
        (2, 4, 4, 0.01, 0.002, 1)
    );
    assert_eq!(floor.friction, [0.7, 0.005, 0.0001], "from the default");
    assert_eq!(
        (floor.solref, floor.solimp),
        ([0.01, 0.5], [0.8, 0.9, 0.01, 0.5, 2.0])
    );
    let g = &m.bodies[1].geoms[0];
    assert_eq!(g.contact.friction, [0.3, 0.02, 0.0001]);
    assert_eq!(g.fluid, Some([0.4, 0.2, 1.5, 1.0, 1.0]));
    assert_eq!(m.bodies[1].gravcomp, 1.0);
    let p = &m.pairs[0];
    assert_eq!(
        (
            p.geom1.as_str(),
            p.geom2.as_str(),
            p.condim,
            p.friction,
            p.margin
        ),
        ("floor", "g", 6, [0.9, 0.8, 0.01, 0.0001, 0.0001], 0.03)
    );
    assert_eq!(
        m.actuators[0].delay,
        Delay {
            seconds: 0.01,
            samples: 8,
            interp: Interp::Linear
        }
    );
    assert_eq!(
        m.actuators[1].delay.samples, 7,
        "enough for the delay at 2 ms"
    );
    assert_eq!(
        (m.sensors[0].delay.seconds, m.sensors[0].delay.samples),
        (0.02, 12)
    );
}

#[test]
fn mjcf_frames_replicates_and_vertex_meshes() {
    let doc = r#"<mujoco><default><default class="red"><geom rgba="1 0 0 1"/></default></default>
      <asset><mesh name="tet" vertex="0 0 0  1 0 0  0 1 0  0 0 1"/>
        <mesh name="tri" vertex="0 0 0  1 0 0  0 1 0" face="0 1 2"/></asset>
      <worldbody>
        <frame pos="1 0 0" euler="0 0 90" childclass="red">
          <geom name="a" type="box" size=".1 .1 .1" pos="1 0 0"/>
          <geom name="cap" type="capsule" size=".1" fromto="0 0 0 1 0 0"/>
          <frame pos="0 0 1"><site name="s"/></frame>
          <body name="b" pos="0 1 0"><geom size=".1"/></body>
        </frame>
        <replicate count="12" offset="1 0 0" sep="-">
          <body name="leg"><geom name="foot" type="mesh" mesh="tet"/></body>
        </replicate>
      </worldbody></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    assert!(m.warnings.is_empty(), "{:?}", m.warnings);
    let world = &m.bodies[0];
    let a = &world.geoms[0];
    // (1, 0, 0) turned a quarter about Z is (0, 1, 0); then 1 along X.
    assert!(
        near_v(a.pose.position, Vector3::new(1.0, 1.0, 0.0)),
        "{:?}",
        a.pose.position
    );
    assert_eq!(
        a.rgba,
        Some(linear_rgba(&[1.0, 0.0, 0.0, 1.0])),
        "the frame's childclass"
    );
    let GeomShape::Capsule { half_length, .. } = world.geoms[1].shape else {
        panic!()
    };
    assert!(near(half_length, 0.5));
    assert!(
        near_v(world.geoms[1].pose.position, Vector3::new(1.0, 0.5, 0.0)),
        "fromto turned with the frame"
    );
    assert!(
        near_v(m.sites[0].pose.position, Vector3::new(1.0, 0.0, 1.0)),
        "nested frames"
    );
    let b = &m.bodies[m.body("b").unwrap()];
    assert!(
        near_v(b.pose.position, Vector3::new(0.0, 0.0, 0.0)),
        "{:?}",
        b.pose.position
    );
    // Twelve legs, two-digit suffixes, a metre apart.
    let legs: Vec<&RobotBody> = m
        .bodies
        .iter()
        .filter(|b| b.name.starts_with("leg-"))
        .collect();
    assert_eq!(legs.len(), 12);
    assert_eq!(
        (legs[0].name.as_str(), legs[11].name.as_str()),
        ("leg-00", "leg-11")
    );
    assert_eq!(legs[3].geoms[0].name, "foot-03");
    assert!(near_v(legs[3].pose.position, Vector3::new(3.0, 0.0, 0.0)));
    // A mesh from vertices alone is their hull.
    let GeomShape::Mesh { geometry } = &legs[0].geoms[0].shape else {
        panic!()
    };
    assert_eq!(geometry.positions().unwrap().count() >= 4, true);
}

/// A `<general>`'s numbers that need double precision keep it, written out
/// and read back too.
// π to ten places is how MJCF files write it, which is the point here.
#[allow(clippy::approx_constant)]
#[test]
fn general_prm_in_double() {
    let doc = r#"<mujoco><worldbody><body><joint name="j"/><geom size=".1"/></body></worldbody><actuator>
        <general name="a" joint="j" biastype="affine" gainprm="50" biasprm="104.71975512 0 -50"/>
        <general name="p" joint="j" biastype="affine" gainprm="31.415926536" biasprm="0 -31.415926536"/>
        <general name="m" joint="j" gainprm="3.1415926536"/>
        <general name="s" joint="j" gainprm="2.5"/>
      </actuator></mujoco>"#;
    let a = parse_mjcf(doc, &|_: &str| None).unwrap();
    let prm = |k: usize| {
        a.actuators[k]
            .prm_exact
            .as_deref()
            .map(|p| (p[1].clone(), p[2].clone()))
    };
    assert_eq!(prm(0), Some((vec![50.0], vec![104.71975512, 0.0, -50.0])));
    assert_eq!(prm(1), Some((vec![31.415926536], vec![0.0, -31.415926536])));
    assert_eq!(prm(2), Some((vec![3.1415926536], vec![])));
    assert_eq!(prm(3), None);
    let b = parse_mjcf(&write_mjcf(&a).xml, &|_: &str| None).unwrap();
    for (x, y) in a.actuators.iter().zip(&b.actuators) {
        assert_eq!(
            (&x.kind, &x.prm_exact),
            (&y.kind, &y.prm_exact),
            "{}",
            x.name
        );
    }
}

/// Written out and read back, a model is the model it was.
#[test]
fn mjcf_round_trip() {
    let mut rgba = Vec::new();
    for g in [0u8, 80, 160, 240] {
        rgba.extend([g, g, g, 255]);
    }
    let png = crate::utils::png::encode_png(2, 2, &rgba);
    let files = move |path: &str| (path == "bump.png").then(|| png.clone());
    let doc = r#"<mujoco model="rt"><compiler angle="degree"/>
      <option timestep=".004" cone="elliptic" density="1.2" wind="1 0 0"><flag gravity="disable"/></option>
      <visual><headlight ambient=".2 .2 .2"/></visual>
      <asset>
        <texture name="grid" type="2d" builtin="checker" width="4" height="4"/>
        <texture name="sky" type="skybox" builtin="gradient" width="4" height="24"/>
        <material name="m" texture="grid" texrepeat="2 2" texuniform="true" rgba=".2 .4 .6 1" shininess=".8"/>
        <mesh name="tet" vertex="0 0 0  .1 0 0  0 .1 0  0 0 .1"/>
        <hfield name="bump" file="bump.png" size="1 1 .2 .1"/>
      </asset>
      <worldbody>
        <geom name="floor" type="hfield" hfield="bump"/>
        <light name="sun" directional="true" dir="0 .5 -1"/>
        <camera name="cam" pos="0 -2 1" xyaxes="1 0 0 0 .5 1" fovy="50" mode="targetbody" target="b"/>
        <body name="b" pos="0 0 1" euler="10 20 30" gravcomp=".5"><freejoint/>
          <inertial pos=".01 0 0" mass="2" fullinertia=".1 .2 .3 .01 0 0"/>
          <geom name="g" type="capsule" size=".05 .2" material="m" condim="6" friction=".8 .01 .001" margin=".01" solref=".03 1" fluidshape="ellipsoid"/>
          <geom name="t" type="mesh" mesh="tet" contype="2" conaffinity="4"/>
          <site name="s" type="box" size=".01 .02 .03" pos="0 0 .1"/>
          <body name="arm" pos=".3 0 0"><joint name="h" axis="0 1 0" range="-45 90" damping=".5" ref="5"/>
            <geom name="ag" size=".04"/><site name="tip" pos=".2 0 0"/>
            <body name="tool"><joint name="sl" type="slide" axis="1 0 0" stiffness="10"/><geom size=".02"/></body></body>
        </body>
        <flexcomp name="cloth" type="grid" dim="2" count="3 3 1" spacing=".1 .1 .1" pos="2 0 1" mass=".2">
          <edge equality="true"/><pin id="0 2"/><elasticity young="1e4" poisson=".3" thickness=".01" elastic2d="bend"/></flexcomp>
      </worldbody>
      <contact><exclude body1="b" body2="arm"/><pair geom1="g" geom2="floor" condim="4"/></contact>
      <tendon><spatial name="sp" range="0 1"><site site="s"/><site site="tip"/></spatial>
        <fixed name="fx" stiffness="2"><joint joint="h" coef="1"/><joint joint="sl" coef="-.5"/></fixed></tendon>
      <equality><joint joint1="h" joint2="sl" polycoef="0 2 0 0 0" active="false"/><connect body1="arm" anchor="0 0 0"/></equality>
      <actuator>
        <motor name="m" joint="h" gear="3" ctrlrange="-1 1" delay=".01" nsample="6"/>
        <position name="p" joint="sl" kp="20" kv="2" forcerange="-5 5"/>
        <muscle name="mu" tendon="fx" force="10" lengthrange=".1 .5"/>
        <motor name="w" site="tip" gear="0 0 1 0 0 0"/>
        <general name="g2" joint="h" dyntype="filter" dynprm=".2" gaintype="affine" gainprm="1 2 3" biastype="affine" biasprm="1 -2 0"/>
      </actuator>
      <sensor><jointpos name="q" joint="h"/><framequat name="fq" objtype="site" objname="tip" reftype="body" refname="b"/>
        <camprojection name="px" site="tip" camera="cam"/><contact name="c" geom1="g" data="found force" reduce="netforce" num="2"/>
        <geomdist name="gd" geom1="ag" body2="b" cutoff="1"/><tendonpos name="tp" tendon="sp" delay=".02" nsample="10" interp="linear"/></sensor>
      <keyframe><key name="k" qpos="0 0 1 1 0 0 0 .1 .02" ctrl="0 0 0 0 0"/></keyframe>
    </mujoco>"#;
    let a = parse_mjcf(doc, &files).unwrap();
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);
    let out = write_mjcf(&a);
    let written: Vec<(String, Vec<u8>)> = out.files.clone();
    let b = parse_mjcf(&out.xml, &move |p: &str| {
        written.iter().find(|f| f.0 == p).map(|f| f.1.clone())
    })
    .unwrap_or_else(|e| panic!("{e:?}\n{}", out.xml));
    assert!(b.warnings.is_empty(), "{:?}\n{}", b.warnings, out.xml);

    assert_eq!(a.bodies.len(), b.bodies.len());
    for (x, y) in a.bodies.iter().zip(&b.bodies) {
        assert_eq!(
            (&x.name, x.parent, x.mocap, x.gravcomp),
            (&y.name, y.parent, y.mocap, y.gravcomp)
        );
        assert!(
            near_v(x.pose.position, y.pose.position)
                && x.pose.rotation.dot(y.pose.rotation).abs() > 1.0 - 1e-6,
            "{}",
            x.name
        );
        assert_eq!(x.joints.len(), y.joints.len());
        for (j, k) in x.joints.iter().zip(&y.joints) {
            assert_eq!(
                (&j.name, j.kind, j.reference, j.damping, j.stiffness),
                (&k.name, k.kind, k.reference, k.damping, k.stiffness)
            );
            assert_eq!(
                j.range.map(|r| (r.0 * 1e4).round()),
                k.range.map(|r| (r.0 * 1e4).round())
            );
        }
        assert_eq!(x.inertial, y.inertial, "{}", x.name);
        assert_eq!(x.geoms.len(), y.geoms.len());
        for (g, h) in x.geoms.iter().zip(&y.geoms) {
            assert_eq!(
                (&g.name, &g.material, g.usage, g.fluid, g.contact),
                (&h.name, &h.material, h.usage, h.fluid, h.contact)
            );
            let close = |p: Option<[f32; 4]>, q: Option<[f32; 4]>| match (p, q) {
                (Some(p), Some(q)) => p.iter().zip(&q).all(|(u, v)| (u - v).abs() < 1e-5),
                (p, q) => p.is_none() && q.is_none(),
            };
            assert!(close(g.rgba, h.rgba), "{:?} {:?}", g.rgba, h.rgba);
            match (&g.shape, &h.shape) {
                (GeomShape::Mesh { geometry: p }, GeomShape::Mesh { geometry: q }) => {
                    assert_eq!(
                        p.positions().unwrap().count(),
                        q.positions().unwrap().count()
                    );
                }
                (GeomShape::HeightField { field: p }, GeomShape::HeightField { field: q }) => {
                    assert_eq!(**p, **q)
                }
                (p, q) => assert_eq!(format!("{p:?}"), format!("{q:?}")),
            }
        }
    }
    assert_eq!(a.sites.len(), b.sites.len());
    for (x, y) in a.sites.iter().zip(&b.sites) {
        assert_eq!((&x.name, x.body, x.zone), (&y.name, y.body, y.zone));
    }
    assert_eq!(a.cameras.len(), b.cameras.len());
    assert_eq!(
        (&a.cameras[0].mode, a.cameras[0].fovy),
        (&b.cameras[0].mode, b.cameras[0].fovy)
    );
    assert!(
        a.cameras[0]
            .pose
            .rotation
            .dot(b.cameras[0].pose.rotation)
            .abs()
            > 1.0 - 1e-6
    );
    assert_eq!(a.lights.len(), b.lights.len());
    for (x, y) in a.lights.iter().zip(&b.lights) {
        assert!(
            near_v(x.direction, y.direction),
            "renormalized: {:?} {:?}",
            x.direction,
            y.direction
        );
        let same = RobotLight {
            direction: x.direction,
            ..y.clone()
        };
        assert_eq!(*x, same);
    }
    assert_eq!(a.materials.len(), b.materials.len());
    for (x, y) in a.materials.iter().zip(&b.materials) {
        assert_eq!(
            (&x.name, &x.texture, x.texrepeat, x.texuniform, x.shininess),
            (&y.name, &y.texture, y.texrepeat, y.texuniform, y.shininess)
        );
    }
    assert_eq!(a.textures, b.textures, "pixels through PNG files");
    assert_eq!(a.skybox, b.skybox);
    assert_eq!(a.tendons.len(), b.tendons.len());
    for (x, y) in a.tendons.iter().zip(&b.tendons) {
        assert_eq!(
            (&x.name, &x.path, x.range, x.stiffness),
            (&y.name, &y.path, y.range, y.stiffness)
        );
    }
    assert_eq!(a.equalities, b.equalities);
    assert_eq!(a.actuators.len(), b.actuators.len());
    for (x, y) in a.actuators.iter().zip(&b.actuators) {
        assert_eq!(x, y, "{}", x.name);
    }
    assert_eq!(a.sensors, b.sensors);
    assert_eq!(a.keyframes, b.keyframes);
    assert_eq!(
        (a.pairs.clone(), a.excluded_pairs.clone()),
        (b.pairs.clone(), b.excluded_pairs.clone())
    );
    assert_eq!(a.flexes, b.flexes);
    assert_eq!(
        (a.options.clone(), a.headlight, a.gravity, a.magnetic),
        (b.options.clone(), b.headlight, b.gravity, b.magnetic)
    );
}

/// What MuJoCo runs and the joint-space engine does not is named, so the
/// engine refuses it; the rest of the file is still read.
#[test]
fn mjcf_names_what_it_does_not_model() {
    let body = |inside: &str, after: &str| {
        format!(
            r#"<mujoco>{after}<worldbody><site name="s" type="sphere" size="1"/><geom name="g" size=".1"/>
              <body name="b"><joint name="j"/><geom name="h" size=".1"/>{inside}</body></worldbody></mujoco>"#
        )
    };
    let refused = |doc: String| parse_mjcf(&doc, &NoAssets).unwrap().unsupported;
    assert!(refused(body("", "")).is_empty());
    for (after, word) in [
        (
            r#"<actuator><plugin joint="j" plugin="my.motor"/></actuator>"#,
            "my.motor",
        ),
        (
            r#"<default><pid kp="1"/></default><actuator><general joint="j"/></actuator>"#,
            "pid",
        ),
        (
            r#"<default><general gaintype="muscle"/></default><actuator><muscle joint="j"/></actuator>"#,
            "muscle",
        ),
    ] {
        let lines = refused(body("", after));
        assert!(lines.iter().any(|l| l.contains(word)), "{after}: {lines:?}");
    }
    // What is at its default changes nothing.
    assert!(refused(body("", r#"<compiler fusestatic="false"/>"#)).is_empty());
    // Actuators of the user types are read (a program may compute them).
    assert!(refused(body("", r#"<actuator><general joint="j" dyntype="user" gaintype="user" biastype="user"/></actuator>"#)).is_empty());
    // The enclosed `insidesite` is read.
    assert!(refused(body(
        "",
        r#"<sensor><insidesite objtype="body" objname="b" site="s" enclosed="true"/></sensor>"#
    ))
    .is_empty());
    // A site's volume is a distance sensor's side.
    assert!(refused(body(
        "",
        r#"<sensor><distance site1="s" geom2="h"/></sensor>"#
    ))
    .is_empty());
}

/// An actuator of one kind under another kind's default starts from the
/// numbers that default sets.
#[test]
fn mjcf_general_under_a_shortcut_default() {
    let doc = r#"<mujoco><default><position kp="3" kv="0.5"/></default>
      <worldbody><body name="b"><joint name="j"/><geom size=".1"/></body></worldbody>
      <actuator><general name="g" joint="j" biasprm="1"/></actuator></mujoco>"#;
    let m = parse_mjcf(doc, &NoAssets).unwrap();
    let ActuatorKind::General(g) = &m.actuators[0].kind else {
        panic!("general")
    };
    assert_eq!(
        (g.gain, g.bias),
        (
            ActuatorGain::Fixed(3.0),
            ActuatorBias::Affine([1.0, -3.0, -0.5])
        )
    );
}

/// An OBJ of lines is a chain of segments, a `.msh` its arrays.
#[test]
fn mesh_files_of_lines_and_msh() {
    let (v, f) = super::obj_raw("v 0 0 0\nv 1 0 0\nv 2 0 0\nl 1 2 3\n");
    assert_eq!(v.len(), 3);
    assert_eq!(f, vec![[0, 1, 1], [1, 2, 2]]);
    let mut msh: Vec<u8> = [4i32, 0, 0, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    msh.extend((0..12).flat_map(|k| (k as f32).to_le_bytes()));
    msh.extend([0i32, 1, 2].iter().flat_map(|n| n.to_le_bytes()));
    let (v, f) = super::msh_raw("a.msh", &msh).unwrap();
    assert_eq!((v.len(), v[3], f), (4, [9.0, 10.0, 11.0], vec![[0, 1, 2]]));
    assert!(super::msh_raw("a.msh", &msh[..msh.len() - 4]).is_err());
}

/// An attached file's flex, skin and plugin instance come with its bodies,
/// and its settings by the policy; what rides on a body left behind does not.
#[test]
fn attached_deformables_plugins_and_settings() {
    let child = r#"<mujoco><option gravity="0 0 -5" timestep=".004" o_solref=".03"><flag contact="disable"/></option>
        <extension><plugin plugin="mujoco.pid"><instance name="pid"><config key="kp" value="4"/></instance></plugin></extension>
        <worldbody><body name="a"><geom size=".1"/><body name="b"><joint name="j"/><geom size=".1"/></body>
          <body name="c"><geom size=".1"/></body></body><body name="out"><geom size=".1"/></body></worldbody>
        <deformable>
          <flex name="f" dim="2" body="a b c" element="0 1 2"/>
          <flex name="g" dim="1" body="a out" element="0 1"/>
          <skin name="s" vertex="0 0 0 1 0 0 0 1 0" face="0 1 2">
            <bone body="b" bindpos="0 0 0" bindquat="1 0 0 0" vertid="0 1 2" vertweight="1 1 1"/></skin>
        </deformable>
        <equality><flex flex="f"/></equality>
        <actuator><plugin joint="j" plugin="mujoco.pid" instance="pid"/></actuator></mujoco>"#;
    let parent = |policy: &str| {
        format!(
            r#"<mujoco><compiler conflict="{policy}"/><option timestep=".002" o_solimp=".8"/>
            <asset><model name="m" file="child.xml"/></asset><worldbody>
            <body name="h"><flexcomp name="rope" type="grid" count="3 1 1" dim="1"/>
              <attach model="m" body="a" prefix="x_"/></body>
            <attach model="m" body="a" prefix="y_"/></worldbody></mujoco>"#
        )
    };
    let files = |p: &str| (p == "child.xml").then(|| child.as_bytes().to_vec());
    let m = parse_mjcf(&parent("merge"), &files).unwrap();
    let flexes: Vec<&str> = m.flexes.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(flexes, ["rope", "x_f", "y_f"]);
    let skins: Vec<(&str, &str)> = m
        .skins
        .iter()
        .map(|s| (s.name.as_str(), s.bones[0].body.as_str()))
        .collect();
    assert_eq!(skins, [("x_s", "x_b"), ("y_s", "y_b")]);
    assert!(m
        .actuators
        .iter()
        .all(|a| a.pid.as_ref().is_some_and(|p| p.kp == 4.0)));
    assert_eq!(m.gravity, Some(Vector3::new(0.0, 0.0, -5.0)));
    assert!(near(m.options.timestep, 0.002));
    assert!(
        near(m.options.o_softness.solref[0], 0.03) && near(m.options.o_softness.solimp[0], 0.8)
    );
    assert!(m.options.flags.contains(&("contact".into(), false)));

    let kept = parse_mjcf(&parent("warning"), &files).unwrap();
    assert_eq!(kept.gravity, None);
    assert!(kept.options.flags.is_empty());
    assert!(matches!(
        parse_mjcf(&parent("error"), &files),
        Err(RobotLoadError::Invalid(_))
    ));
}

/// Contact sensors' fields, and what MuJoCo refuses.
#[test]
fn contact_sensor_fields() {
    let read = |attrs: &str| {
        let doc = format!(
            r#"<mujoco><worldbody><geom name="g" size=".1"/></worldbody>
            <sensor><contact name="c" geom1="g" {attrs}/></sensor></mujoco>"#
        );
        let m = parse_mjcf(&doc, &NoAssets).unwrap();
        m.sensors.first().map(|s| match &s.kind {
            SensorKind::Contact(c) => (c.slot_size(), c.num),
            other => panic!("{other:?}"),
        })
    };
    assert_eq!(read(r#"data="found linvel angvel" num="2""#), Some((7, 2)));
    assert_eq!(read(""), Some((1, 1)));
    for bad in [
        r#"data="angvel linvel""#,
        r#"data="speed""#,
        r#"num="0""#,
        r#"data="linvel" reduce="netforce""#,
    ] {
        assert_eq!(read(bad), None, "{bad}");
    }
}

/// A pixel intrinsic goes before a length, each number by itself, and
/// neither goes without a sensor size.
#[test]
fn camera_intrinsics() {
    let read = |attrs: &str| {
        let doc = format!(r#"<mujoco><worldbody><camera name="k" {attrs}/></worldbody></mujoco>"#);
        parse_mjcf(&doc, &NoAssets).map(|m| m.cameras[0].intrinsics.clone())
    };
    let i = read(
        r#"resolution="64 48" sensorsize=".0128 .0096" focal=".01 .02" focalpixel="100 0" principal=".001 .002" principalpixel="0 5""#,
    )
    .unwrap()
    .unwrap();
    assert!(near(i.focal[0], 0.02) && near(i.focal[1], 0.02), "{i:?}");
    assert!(
        near(i.principal[0], 0.001) && near(i.principal[1], 0.001),
        "{i:?}"
    );
    assert!(read(r#"focal=".01 .02""#).is_err());
    assert!(read(r#"resolution="0 48" sensorsize=".01 .01""#).is_err());
}

/// A servo is one to the last digit of its numbers.
#[test]
fn general_near_a_servo() {
    let kind = |bias: &str| {
        let doc = format!(
            r#"<mujoco><worldbody><body><joint name="j"/><geom size=".1"/></body></worldbody><actuator>
            <general joint="j" gainprm="1000" biastype="affine" biasprm="{bias}"/></actuator></mujoco>"#
        );
        parse_mjcf(&doc, &NoAssets).unwrap().actuators[0]
            .kind
            .clone()
    };
    assert!(matches!(kind("0 -1000 -1"), ActuatorKind::Position { .. }));
    assert!(!matches!(
        kind("0 -1000.0005 -1"),
        ActuatorKind::Position { .. }
    ));
    assert!(!matches!(
        kind("0 -1000.00000001 -1"),
        ActuatorKind::Position { .. }
    ));
}

/// Two numbers of one element that share an `f32` are seen, also when one
/// is a plain decimal.
#[test]
fn numbers_that_clash() {
    let of = |t: &str| Exact::of([&t.to_string()]).clash().is_some();
    assert!(of("0.1 0.100000001") && of("0.100000001 -0.1"));
    assert!(!of("0.1 0.1 -0.1 0.2"));
}
