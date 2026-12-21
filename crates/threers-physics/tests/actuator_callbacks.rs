//! A program's actuator dynamics, gain and bias (`Model::callbacks`) for
//! actuators of MuJoCo's `user` types.

use std::sync::Arc;
use threers::loaders::robot::{parse_mjcf, FileAssets};
use threers_physics::mj::model::Model;
use threers_physics::mj::Data;

const XML: &str = r#"<mujoco><worldbody><body><joint name="j" axis="0 1 0"/>
  <geom type="capsule" fromto="0 0 0 .3 0 0" size=".02"/></body></worldbody>
  <actuator><general joint="j" dyntype="user" gaintype="user" biastype="user"/></actuator></mujoco>"#;

fn model() -> Model {
    let robot = parse_mjcf(
        XML,
        &FileAssets {
            base: ".".into(),
            packages: vec![],
        },
    )
    .unwrap();
    Model::compile(&robot).unwrap()
}

#[test]
fn without_callbacks_as_mujoco() {
    let m = model();
    let mut d = Data::new(&m);
    d.ctrl[0] = 0.7;
    d.act[0] = 0.25;
    d.forward(&m);
    // Gain 1, bias 0; the activation holds.
    assert_eq!(d.actuator_force[0], 0.25);
    assert_eq!(d.act_dot[0], 0.0);
}

#[test]
fn callbacks_compute_the_actuator() {
    let mut m = model();
    m.callbacks.gain = Some(Arc::new(|_, _, _| 3.0));
    m.callbacks.bias = Some(Arc::new(|_, d, _| -d.qpos[0]));
    m.callbacks.dynamics = Some(Arc::new(|_, d, i| d.ctrl[i] - d.act[i]));
    let mut d = Data::new(&m);
    d.qpos[0] = 0.1;
    d.ctrl[0] = 0.7;
    d.act[0] = 0.25;
    d.forward(&m);
    assert!((d.actuator_force[0] - (3.0 * 0.25 - 0.1)).abs() < 1e-15);
    assert!((d.act_dot[0] - 0.45).abs() < 1e-15);
}
