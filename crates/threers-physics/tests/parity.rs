//! Parity with MuJoCo: every scene in `parity/manifest.txt` run here and
//! compared, frame by frame, with the trajectory MuJoCo wrote for it
//! (`parity/golden`, from `scripts/parity-reference.sh`, run in
//! `parity/Dockerfile`'s image with the tests themselves).
//!
//! The run prints a table — per scene, the largest qpos, qvel and sensor
//! differences and when qpos first strays by 1 mm (or mrad) and by 1 cm —
//! and fails only on scenes whose manifest line gives a bound. Each scene
//! runs on both engines: the joint-space port of MuJoCo's pipeline
//! (`threers_physics::mj`), which the bounds hold, and this crate's
//! body-coordinate world, which is tracked. With
//! `PARITY_REPORT=path` it also writes the table there as Markdown. Beside
//! each scene, MuJoCo's own noise floor: how far MuJoCo strays from itself
//! when every qpos starts up to 1e-9 off — a chaotic scene's floor is high,
//! and no engine can be held closer than that.
//!
//! Both sides drive actuator `k` with the same control, a sine of frequency
//! `(k + 1) / 2` Hz spanning its control range, and start from the model's
//! first keyframe when it has one.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use threers::loaders::robot::{parse_mjcf, FileAssets, RobotJointKind, RobotModel};
use threers_physics::mj::{Data, Model};
use threers_physics::robot::{spawn_robot, RobotOptions, SpawnedRobot};
use threers_physics::world::World;

fn parity_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("parity")
}

/// One manifest line.
struct Scene {
    name: String,
    steps: usize,
    every: usize,
    bound: Option<f64>,
    /// `mj-only`: the body-coordinate world is not run (its hull contacts
    /// would take minutes on the scene's meshes).
    mj_only: bool,
}

fn manifest() -> Vec<Scene> {
    let text = std::fs::read_to_string(parity_dir().join("manifest.txt")).unwrap();
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            Scene {
                name: f[0].to_string(),
                steps: f[1].parse().unwrap(),
                every: f[2].parse().unwrap(),
                bound: f[3].parse().ok(),
                mj_only: f.get(4) == Some(&"mj-only"),
            }
        })
        .collect()
}

/// MuJoCo's trajectory: per frame, time, qpos, qvel and sensordata.
struct Golden {
    nq: usize,
    nv: usize,
    frames: Vec<Vec<f64>>,
}

fn golden(name: &str) -> Golden {
    let text = std::fs::read_to_string(parity_dir().join("golden").join(format!("{name}.txt")))
        .unwrap_or_else(|e| panic!("{name}: {e} (run scripts/parity-reference.sh)"));
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
    let field = |key: &str| -> usize {
        let i = header.iter().position(|&h| h == key).unwrap();
        header[i + 1].parse().unwrap()
    };
    Golden {
        nq: field("nq"),
        nv: field("nv"),
        frames: lines
            .map(|l| l.split_whitespace().map(|x| x.parse().unwrap()).collect())
            .collect(),
    }
}

/// Where the quaternions sit in qpos, in MuJoCo's order.
fn quaternion_slots(model: &RobotModel) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = 0;
    for body in &model.bodies {
        for j in &body.joints {
            match j.kind {
                RobotJointKind::Free => {
                    out.push(at + 3);
                    at += 7;
                }
                RobotJointKind::Ball => {
                    out.push(at);
                    at += 4;
                }
                RobotJointKind::Hinge | RobotJointKind::Slide => at += 1,
                RobotJointKind::Planar => {}
            }
        }
    }
    out
}

/// The angle between two quaternions, precise near zero (`acos` of their
/// dot product cannot resolve below ~1e-8).
fn quat_angle(a: [f64; 4], b: [f64; 4]) -> f64 {
    // a⁻¹·b's vector part and scalar part.
    let w = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let v = [
        a[0] * b[1] - a[1] * b[0] - a[2] * b[3] + a[3] * b[2],
        a[0] * b[2] + a[1] * b[3] - a[2] * b[0] - a[3] * b[1],
        a[0] * b[3] - a[1] * b[2] + a[2] * b[1] - a[3] * b[0],
    ];
    2.0 * (v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
        .sqrt()
        .atan2(w.abs())
}

/// The largest qpos difference: coordinates by their difference,
/// quaternions by the angle between them.
fn qpos_error(ours: &[f32], theirs: &[f64], quats: &[usize]) -> f64 {
    let mut worst = 0.0f64;
    let mut i = 0;
    while i < theirs.len() {
        if quats.contains(&i) {
            let q = |x: &[f64]| [x[0], x[1], x[2], x[3]];
            let o: Vec<f64> = ours[i..i + 4].iter().map(|x| *x as f64).collect();
            worst = worst.max(quat_angle(q(&o), q(&theirs[i..i + 4])));
            i += 4;
        } else {
            worst = worst.max((ours[i] as f64 - theirs[i]).abs());
            i += 1;
        }
    }
    worst
}

fn max_difference(ours: &[f32], theirs: &[f64]) -> f64 {
    ours.iter()
        .zip(theirs)
        .map(|(&a, &b)| (a as f64 - b).abs())
        .fold(0.0, f64::max)
}

/// The sensors' largest difference; four-wide readings (quaternions) up to sign.
fn sensor_error(robot: &SpawnedRobot, theirs: &[f64]) -> f64 {
    let mut worst = 0.0f64;
    for s in &robot.sensors {
        let Some(ours) = robot.sensor(&s.spec.name) else {
            continue;
        };
        let at = robot
            .sensors
            .iter()
            .take_while(|t| !std::ptr::eq(*t, s))
            .map(|t| t.dim())
            .sum::<usize>();
        let Some(theirs) = theirs.get(at..at + ours.len()) else {
            continue;
        };
        let mut e = max_difference(ours, theirs);
        if ours.len() == 4 {
            let flipped: Vec<f32> = ours.iter().map(|x| -x).collect();
            e = e.min(max_difference(&flipped, theirs));
        }
        worst = worst.max(e);
    }
    worst
}

/// MuJoCo's harness control for actuator `k` at time `t` (see
/// `mujoco-ref`'s `parity_ctrl`).
fn parity_ctrl(range: Option<(f32, f32)>, k: usize, t: f64) -> f32 {
    let s = (2.0 * std::f64::consts::PI * 0.5 * (k + 1) as f64 * t).sin();
    match range {
        Some((lo, hi)) => (0.5 * (lo + hi) as f64 + 0.5 * (hi - lo) as f64 * s) as f32,
        None => s as f32,
    }
}

/// A symmetric tensor `[xx, yy, zz, xy, xz, yz]`'s eigenvalues, sorted
/// (Jacobi rotations).
fn moments(t: [f32; 6]) -> [f64; 3] {
    let mut a = [
        [t[0] as f64, t[3] as f64, t[4] as f64],
        [t[3] as f64, t[1] as f64, t[5] as f64],
        [t[4] as f64, t[5] as f64, t[2] as f64],
    ];
    for _ in 0..50 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-30 {
                continue;
            }
            let theta = 0.5 * (a[q][q] - a[p][p]) / a[p][q];
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let (c, s) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
        }
    }
    let mut d = [a[0][0], a[1][1], a[2][2]];
    d.sort_by(f64::total_cmp);
    d
}

/// The joint-space engine's compiled bodies against MuJoCo's: mass,
/// centre and principal moments, relative, and the body.
fn engine_body_error(model: &Model, name: &str) -> (f64, String) {
    let Ok(text) = std::fs::read_to_string(
        parity_dir()
            .join("golden")
            .join(format!("{name}.bodies.txt")),
    ) else {
        return (f64::NAN, String::new());
    };
    let mut worst = (0.0f64, String::new());
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let v: Vec<f64> = f[1..].iter().map(|x| x.parse().unwrap()).collect();
        let Some(b) = model.body(f[0]) else {
            worst = (f64::INFINITY, format!("{} missing", f[0]));
            continue;
        };
        let b = &model.bodies[b];
        // A massless body has no centre or moments to compare.
        if v[0] == 0.0 && b.mass == 0.0 {
            continue;
        }
        let scale = v[0].abs().max(1e-9);
        let mut e = (b.mass - v[0]).abs() / scale;
        let size = (v[6] / scale).sqrt().max(1e-3);
        for k in 0..3 {
            e = e.max((b.ipos[k] - v[1 + k]).abs() / size);
        }
        let mut m = b.inertia;
        m.sort_by(f64::total_cmp);
        let big = v[6].abs().max(1e-12);
        for k in 0..3 {
            e = e.max((m[k] - v[4 + k]).abs() / big);
        }
        if e > worst.0 {
            worst = (e, f[0].to_string());
        }
    }
    worst
}

/// The compiled bodies' largest relative difference from MuJoCo's — mass,
/// centre and principal moments — and the body it was in.
fn body_error(model: &RobotModel, name: &str) -> (f64, String) {
    let Ok(text) = std::fs::read_to_string(
        parity_dir()
            .join("golden")
            .join(format!("{name}.bodies.txt")),
    ) else {
        return (f64::NAN, String::new());
    };
    let mut worst = (0.0f64, String::new());
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let v: Vec<f64> = f[1..].iter().map(|x| x.parse().unwrap()).collect();
        let Some(body) = model.bodies.iter().find(|b| b.name == f[0]) else {
            worst = (f64::INFINITY, format!("{} missing", f[0]));
            continue;
        };
        if v[0] == 0.0 && body.inertial.is_none_or(|i| i.mass == 0.0) {
            continue;
        }
        let i = body.inertial.unwrap_or(threers::loaders::robot::Inertial {
            mass: 0.0,
            center: threers::math::Vector3::ZERO,
            inertia: [0.0; 6],
        });
        let scale = v[0].abs().max(1e-9);
        let mut e = (i.mass as f64 - v[0]).abs() / scale;
        let size = (v[6] / scale).sqrt().max(1e-3);
        for (k, c) in [i.center.x, i.center.y, i.center.z].into_iter().enumerate() {
            e = e.max((c as f64 - v[1 + k]).abs() / size);
        }
        let m = moments(i.inertia);
        let big = v[6].abs().max(1e-12);
        for k in 0..3 {
            e = e.max((m[k] - v[4 + k]).abs() / big);
        }
        if e > worst.0 {
            worst = (e, f[0].to_string());
        }
    }
    worst
}

/// What one scene came to on one engine.
struct Outcome {
    name: String,
    engine: &'static str,
    bound: Option<f64>,
    qpos: f64,
    qvel: f64,
    sensors: f64,
    /// When qpos first strayed by 1e-3 and by 1e-2, in seconds.
    stray_fine: Option<f64>,
    stray_coarse: Option<f64>,
    final_qpos: f64,
    seconds: f64,
    /// The compiled masses' largest relative difference, and where.
    bodies: (f64, String),
    note: String,
}

impl Outcome {
    fn new(scene: &Scene, engine: &'static str, seconds: f64, bodies: (f64, String)) -> Self {
        Outcome {
            name: scene.name.clone(),
            engine,
            bound: scene.bound,
            qpos: 0.0,
            qvel: 0.0,
            sensors: 0.0,
            stray_fine: None,
            stray_coarse: None,
            final_qpos: 0.0,
            seconds,
            bodies,
            note: String::new(),
        }
    }

    /// What went past the scene's bound: qpos itself, or, as rates and
    /// forces are larger than positions, a thousand times it for qvel and
    /// the sensors.
    fn past_bound(&self) -> Option<String> {
        let b = self.bound?;
        [
            ("qpos", self.qpos, b),
            ("qvel", self.qvel, 1e3 * b),
            ("sensors", self.sensors, 1e3 * b),
        ]
        .into_iter()
        .find(|(_, x, b)| !(x <= b))
        .map(|(what, x, b)| format!("{} {what}: {x:.3e} > {b:.0e}", self.name))
    }

    /// Fold in one frame: qpos error, qvel and sensor differences.
    fn record(&mut self, t: f64, qpos: f64, qvel: f64, sensors: f64) {
        let e = if qpos.is_finite() {
            qpos
        } else {
            f64::INFINITY
        };
        self.qpos = self.qpos.max(e);
        self.final_qpos = e;
        self.qvel = self.qvel.max(if qvel.is_finite() {
            qvel
        } else {
            f64::INFINITY
        });
        self.sensors = self.sensors.max(if sensors.is_finite() {
            sensors
        } else {
            f64::INFINITY
        });
        if e > 1e-3 && self.stray_fine.is_none() {
            self.stray_fine = Some(t);
        }
        if e > 1e-2 && self.stray_coarse.is_none() {
            self.stray_coarse = Some(t);
        }
    }
}

/// MuJoCo against itself, every qpos nudged by up to 1e-9: the largest
/// qpos difference a run that close strays to — the scene's noise floor.
fn noise_floor(name: &str, model: &RobotModel) -> Option<f64> {
    let text = std::fs::read_to_string(
        parity_dir()
            .join("golden")
            .join(format!("{name}.floor.txt")),
    )
    .ok()?;
    let g = golden(name);
    let quats = quaternion_slots(model);
    let mut worst = 0.0f64;
    for (a, line) in g.frames.iter().zip(text.lines().skip(1)) {
        let b: Vec<f64> = line
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect();
        let mut i = 0;
        while i < g.nq {
            if quats.contains(&i) {
                let q = |x: &[f64]| [x[0], x[1], x[2], x[3]];
                worst = worst.max(quat_angle(q(&a[1 + i..]), q(&b[1 + i..])));
                i += 4;
            } else {
                worst = worst.max((a[1 + i] - b[1 + i]).abs());
                i += 1;
            }
        }
    }
    Some(worst)
}

/// A contact side as the debug dumps name it: its geom, or a flex's
/// `-1000 - element` or `-100000 - vertex`.
fn side_id(c: &threers_physics::mj::constraint::Contact, k: usize) -> i64 {
    if c.geom[k] != usize::MAX {
        c.geom[k] as i64
    } else if let Some(e) = c.elem[k] {
        -1000 - e as i64
    } else {
        -100000 - c.vert[k].unwrap_or(0) as i64
    }
}

fn load(scene: &Scene) -> RobotModel {
    let path = parity_dir()
        .join("scenes")
        .join(format!("{}.xml", scene.name));
    let text = std::fs::read_to_string(&path).unwrap();
    let assets = FileAssets {
        base: path.parent().unwrap().to_path_buf(),
        packages: Vec::new(),
    };
    let mut robot = parse_mjcf(&text, &assets).unwrap();
    spec_numerics(&text, &mut robot);
    robot
}

/// What MJCF cannot say and MuJoCo's spec can, set from the scene's custom
/// numerics as `mjref` sets them: `flex_viscosity:NAME`.
fn spec_numerics(text: &str, robot: &mut RobotModel) {
    let prefix = "flex_viscosity:";
    for tag in text.split("<numeric").skip(1) {
        let attr = |a: &str| {
            let at = tag.find(&format!("{a}=\""))? + a.len() + 2;
            Some(&tag[at..at + tag[at..].find('"')?])
        };
        let (Some(name), Some(data)) = (attr("name"), attr("data")) else {
            continue;
        };
        let Some(flex) = name.strip_prefix(prefix) else {
            continue;
        };
        let value: f64 = data.split_whitespace().next().unwrap().parse().unwrap();
        let f = robot
            .flexes
            .iter_mut()
            .find(|f| f.name == flex)
            .expect("no such flex");
        f.exact.as_mut().expect("a flexcomp").viscosity = value;
    }
}

/// The scene on this crate's body-coordinate world.
fn run_world(scene: &Scene) -> Outcome {
    let model = load(scene);
    let golden = golden(&scene.name);
    let mut world = World::new();
    let options = RobotOptions {
        use_model_gravity: true,
        use_model_options: true,
        visuals: false,
        ..Default::default()
    };
    let mut robot = spawn_robot(&model, &mut world, None, &options);
    if let Some(key) = robot.keyframes.first().map(|k| k.name.clone()) {
        robot.reset_to_keyframe(&mut world, &key);
    }
    let quats = quaternion_slots(&model);
    let (nq, nv) = (golden.nq, golden.nv);
    let dt = world.timestep as f64;
    let mut out = Outcome::new(
        scene,
        "world",
        scene.steps as f64 * dt,
        body_error(&model, &scene.name),
    );
    let ours_nq = robot.qpos(&world).len();
    if ours_nq != nq || robot.nv() != nv {
        out.note = format!("nq/nv {ours_nq}/{} vs MuJoCo's {nq}/{nv}", robot.nv());
        out.qpos = f64::INFINITY;
        return out;
    }
    let compare = |robot: &SpawnedRobot, world: &World, frame: &[f64], out: &mut Outcome| {
        out.record(
            frame[0],
            qpos_error(&robot.qpos(world), &frame[1..1 + nq], &quats),
            max_difference(&robot.qvel(world), &frame[1 + nq..1 + nq + nv]),
            sensor_error(robot, &frame[1 + nq + nv..frame.len() - 1]),
        );
    };
    robot.update_sensors(&world);
    compare(&robot, &world, &golden.frames[0], &mut out);
    let ranges: Vec<Option<(f32, f32)>> =
        robot.actuators.iter().map(|a| a.spec.ctrl_range).collect();
    let names: Vec<String> = robot
        .actuators
        .iter()
        .map(|a| a.spec.name.clone())
        .collect();
    for step in 1..=scene.steps {
        let t = (step - 1) as f64 * dt;
        for (k, name) in names.iter().enumerate() {
            robot.set_control(&mut world, name, parity_ctrl(ranges[k], k, t));
        }
        robot.step_fixed(&mut world);
        if step % scene.every == 0
            && let Some(frame) = golden.frames.get(step / scene.every)
        {
            compare(&robot, &world, frame, &mut out);
        }
    }
    out
}

/// The scene on the joint-space engine, [`threers_physics::mj`].
fn run_mj(scene: &Scene) -> Outcome {
    let robot = load(scene);
    match Model::compile(&robot) {
        Ok(model) => simulate(scene, &model, "joint-space"),
        Err(e) => {
            let mut out = Outcome::new(scene, "joint-space", 0.0, (0.0, String::new()));
            out.note = e;
            out.qpos = f64::INFINITY;
            out
        }
    }
}

/// The quaternions' places in `qpos`: free joints' and ball joints'.
fn model_quaternion_slots(model: &Model) -> Vec<usize> {
    use threers_physics::mj::model::JointType;
    model
        .joints
        .iter()
        .filter_map(|j| match j.ty {
            JointType::Free => Some(j.qposadr + 3),
            JointType::Ball => Some(j.qposadr),
            _ => None,
        })
        .collect()
}

/// Step `model` as `mjref` steps the scene and hold it to the golden.
fn simulate(scene: &Scene, model: &Model, engine: &'static str) -> Outcome {
    let model = model.clone();
    let golden = golden(&scene.name);
    let mut data = Data::new(&model);
    if !model.keyframes.is_empty() {
        data.reset_to_keyframe(&model, 0);
    }
    let quats = model_quaternion_slots(&model);
    let (nq, nv) = (golden.nq, golden.nv);
    let dt = model.opt.timestep;
    let mut out = Outcome::new(
        scene,
        engine,
        scene.steps as f64 * dt,
        engine_body_error(&model, &scene.name),
    );
    if model.nq != nq || model.nv != nv {
        out.note = format!("nq/nv {}/{} vs MuJoCo's {nq}/{nv}", model.nq, model.nv);
        out.qpos = f64::INFINITY;
        return out;
    }
    let dims: Vec<usize> = model.sensors.iter().map(|s| s.dim).collect();
    let compare = |data: &Data, frame: &[f64], out: &mut Outcome| {
        let qpos: Vec<f32> = data.qpos.iter().map(|x| *x as f32).collect();
        // Compared in f64 for the velocities and sensors.
        let qerr = {
            let mut worst = qpos_error(&qpos, &frame[1..1 + nq], &quats);
            // f32 rounding of qpos would floor the error at ~1e-7: use f64.
            let mut i = 0;
            let mut w64 = 0.0f64;
            while i < nq {
                if quats.contains(&i) {
                    let q = |x: &[f64]| [x[0], x[1], x[2], x[3]];
                    w64 = w64.max(quat_angle(q(&data.qpos[i..]), q(&frame[1 + i..])));
                    i += 4;
                } else {
                    w64 = w64.max((data.qpos[i] - frame[1 + i]).abs());
                    i += 1;
                }
            }
            if w64.is_finite() {
                worst = w64;
            }
            worst
        };
        let verr = (0..nv)
            .map(|k| (data.qvel[k] - frame[1 + nq + k]).abs())
            .fold(0.0, f64::max);
        let theirs = &frame[1 + nq + nv..frame.len() - 1];
        let mut serr = 0.0f64;
        let mut at = 0;
        for &dim in &dims {
            let ours = &data.sensordata[at..at + dim];
            let t = &theirs[at..at + dim];
            let mut e = (0..dim).map(|k| (ours[k] - t[k]).abs()).fold(0.0, f64::max);
            if dim == 4 {
                e = e.min((0..dim).map(|k| (ours[k] + t[k]).abs()).fold(0.0, f64::max));
            }
            serr = serr.max(e);
            at += dim;
        }
        out.record(frame[0], qerr, verr, serr);
    };
    data.forward(&model);
    compare(&data, &golden.frames[0], &mut out);
    for step in 1..=scene.steps {
        set_ctrl(&model, &mut data);
        data.step(&model);
        if step % scene.every == 0
            && let Some(frame) = golden.frames.get(step / scene.every)
        {
            compare(&data, frame, &mut out);
        }
    }
    out
}

/// `mjref`'s `parity_ctrl` for every control: a slow sine per control,
/// inside its range when it has one.
fn set_ctrl(model: &Model, data: &mut Data) {
    for a in &model.actuators {
        for (j, r) in a.ctrlranges.iter().enumerate() {
            let k = a.ctrladr + j;
            let w = (2.0 * std::f64::consts::PI * 0.5 * (k + 1) as f64 * data.time).sin();
            data.ctrl[k] = match r {
                Some([lo, hi]) => 0.5 * (lo + hi) + 0.5 * (hi - lo) * w,
                None => w,
            };
        }
    }
}

fn time(t: Option<f64>) -> String {
    t.map_or("—".into(), |t| format!("{t:.3}"))
}

#[test]
fn parity_with_mujoco() {
    let mut outcomes: Vec<Outcome> = Vec::new();
    // `PARITY_ONLY=a,b` runs those scenes alone.
    let only = std::env::var("PARITY_ONLY").ok();
    for scene in manifest() {
        if only
            .as_ref()
            .is_some_and(|o| !o.split(',').any(|n| n == scene.name))
        {
            continue;
        }
        outcomes.push(run_mj(&scene));
        if !scene.mj_only {
            outcomes.push(run_world(&scene));
        }
    }
    let mut table = String::from(
        "| scene | engine | seconds | masses | max qpos | MuJoCo's floor | final qpos | max qvel | max sensor | strays 1e-3 at | strays 1e-2 at | bound |\n\
         |---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    for o in &outcomes {
        let floor = noise_floor(
            &o.name,
            &load(&manifest().into_iter().find(|s| s.name == o.name).unwrap()),
        );
        writeln!(
            table,
            "| {} | {} | {:.2} | {} | {:.2e} | {} | {:.2e} | {:.2e} | {:.2e} | {} | {} | {}{} |",
            o.name,
            o.engine,
            o.seconds,
            if o.bodies.0 > 1e-4 {
                format!("{:.1e} ({})", o.bodies.0, o.bodies.1)
            } else {
                format!("{:.0e}", o.bodies.0)
            },
            o.qpos,
            floor.map_or("—".into(), |f| format!("{f:.2e}")),
            o.final_qpos,
            o.qvel,
            o.sensors,
            time(o.stray_fine),
            time(o.stray_coarse),
            o.bound.map_or("—".into(), |b| format!("{b:.0e}")),
            if o.note.is_empty() {
                String::new()
            } else {
                format!(" ({})", o.note)
            },
        )
        .unwrap();
    }
    println!("{table}");
    if let Ok(path) = std::env::var("PARITY_REPORT") {
        std::fs::write(path, &table).unwrap();
    }
    // The compiler's masses are arithmetic, not simulation: they match.
    let mut failed: Vec<String> = outcomes
        .iter()
        .filter(|o| !(o.bodies.0 <= 1e-4))
        .map(|o| format!("{} masses: {:.3e} in {}", o.name, o.bodies.0, o.bodies.1))
        .collect();
    failed.extend(
        outcomes
            .iter()
            .filter(|o| o.engine == "joint-space")
            .filter_map(Outcome::past_bound),
    );
    assert!(failed.is_empty(), "past their bounds: {failed:?}");
}

/// MuJoCo's binary models: each scene MuJoCo saved as MJB
/// (`parity/mjb/<scene>.mjb`, by `scripts/parity-reference.sh`), read by
/// `mj::mjb::load` and held to the same golden as the scene's MJCF.
#[test]
fn mjb_with_mujoco() {
    let only = std::env::var("PARITY_ONLY").ok();
    let mut failed = Vec::new();
    let mut ran = 0;
    for scene in manifest() {
        if only
            .as_ref()
            .is_some_and(|o| !o.split(',').any(|n| n == scene.name))
        {
            continue;
        }
        let path = parity_dir().join("mjb").join(format!("{}.mjb", scene.name));
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        // The writing process's plugin registry, which the file's plugin
        // slots refer to.
        let slots: std::collections::HashMap<i32, String> =
            std::fs::read_to_string(path.with_extension("mjb.plugins"))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once(' ')?;
                    Some((k.parse().ok()?, v.to_string()))
                })
                .collect();
        let model = match threers_physics::mj::mjb::load_with_plugins(&bytes, &slots) {
            Ok(m) => m,
            // What MJB reading leaves out is named, not failed.
            Err(e) if e.contains("not read") || e.contains("not modelled") => {
                println!("| {} | mjb | skipped: {e} |", scene.name);
                continue;
            }
            Err(e) => {
                failed.push(format!("{}: {e}", scene.name));
                continue;
            }
        };
        ran += 1;
        let o = simulate(&scene, &model, "mjb");
        println!(
            "| {} | mjb | masses {:.0e} | qpos {:.2e} | qvel {:.2e} | sensor {:.2e} |",
            o.name, o.bodies.0, o.qpos, o.qvel, o.sensors
        );
        if !(o.bodies.0 <= 1e-4) {
            failed.push(format!(
                "{} masses: {:.3e} in {}",
                o.name, o.bodies.0, o.bodies.1
            ));
        }
        failed.extend(o.past_bound());
    }
    println!("{ran} MJB models run");
    assert!(failed.is_empty(), "MJB past their bounds: {failed:?}");
}

/// For debugging collisions: `PARITY_CONTACTS=scene:steps cargo test
/// --release --test parity dump_contacts -- --ignored` writes this
/// engine's contacts after each step to `/tmp/rs_contacts.txt`, in the
/// format of `mjref scene.xml contacts steps out.txt`, and its state to
/// `/tmp/rs_state.txt` (`mjref scene.xml state steps out.txt`).
/// With `PARITY_REPLAY=path` to such a state file of MuJoCo's, each step
/// takes MuJoCo's qpos and qvel instead of stepping: the contacts are then
/// this engine's at MuJoCo's states, whatever came before.
/// With `PARITY_LIGHT=1` the state file holds qpos and qvel alone
/// (`mjref scene.xml light steps out.txt`), for large models.
#[test]
#[ignore]
fn dump_contacts() {
    let spec = std::env::var("PARITY_CONTACTS").expect("PARITY_CONTACTS=scene:steps");
    let (name, steps) = spec.split_once(':').unwrap();
    let steps: usize = steps.parse().unwrap();
    let scene = Scene {
        name: name.to_string(),
        steps,
        every: 1,
        bound: None,
        mj_only: true,
    };
    // (`PARITY_MJB`: the model as MuJoCo compiled it, the loader left out.)
    let model = match std::env::var("PARITY_MJB") {
        Ok(path) => threers_physics::mj::mjb::load(&std::fs::read(path).unwrap()).unwrap(),
        Err(_) => Model::compile(&load(&scene)).unwrap(),
    };
    let mut data = Data::new(&model);
    if !model.keyframes.is_empty() {
        data.reset_to_keyframe(&model, 0);
    }
    let mut out = String::new();
    let mut state = String::new();
    let set_ctrl = |data: &mut Data| set_ctrl(&model, data);
    let light = std::env::var_os("PARITY_LIGHT").is_some();
    let replay: Option<Vec<(Vec<f64>, Vec<f64>)>> =
        std::env::var("PARITY_REPLAY").ok().map(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            let mut rows = vec![(Vec::new(), Vec::new()); steps + 1];
            for line in text.lines() {
                let mut it = line.split(' ');
                let (Some(s), Some(name)) = (it.next(), it.next()) else {
                    continue;
                };
                let s: usize = s.parse().unwrap();
                if s > steps {
                    continue;
                }
                let vals: Vec<f64> = it.map(|v| v.parse().unwrap()).collect();
                match name {
                    "qpos" => rows[s].0 = vals,
                    "qvel" => rows[s].1 = vals,
                    _ => {}
                }
            }
            rows
        });
    for s in 0..=steps {
        if let Some(rows) = &replay {
            data.qpos.copy_from_slice(&rows[s].0);
            data.qvel.copy_from_slice(&rows[s].1);
        } else if s > 0 {
            set_ctrl(&mut data);
            data.step(&model);
        }
        set_ctrl(&mut data);
        data.forward(&model);
        if light {
            for (name, vals) in [("qpos", &data.qpos), ("qvel", &data.qvel)] {
                write!(state, "{s} {name}").unwrap();
                for v in vals {
                    write!(state, " {v:e}").unwrap();
                }
                state.push('\n');
            }
            continue;
        }
        state += &format!("{s} niter {}\n", data.solver_niter);
        let nv = model.nv;
        let mut qm = Vec::new();
        for i in 0..nv {
            for j in 0..=i {
                qm.push(data.m[i * nv + j]);
            }
        }
        let flat = |v: &[f64]| v.to_vec();
        let xpos: Vec<f64> = data.xpos.iter().flat_map(|v| flat(v)).collect();
        let xquat: Vec<f64> = data.xquat.iter().flat_map(|v| flat(v)).collect();
        let xipos: Vec<f64> = data.xipos.iter().flat_map(|v| flat(v)).collect();
        let ximat: Vec<f64> = data.ximat.iter().flat_map(|v| flat(v)).collect();
        let cinert: Vec<f64> = data.cinert.iter().flat_map(|v| flat(v)).collect();
        let cdof: Vec<f64> = data.cdof.iter().flat_map(|v| flat(v)).collect();
        let geom_xmat: Vec<f64> = data.geom_xmat.iter().flat_map(|v| flat(v)).collect();
        for (name, vals) in [
            ("xpos", &xpos),
            ("xquat", &xquat),
            ("xipos", &xipos),
            ("ximat", &ximat),
            ("cinert", &cinert),
            ("cdof", &cdof),
            ("geom_xmat", &geom_xmat),
            ("qfrc_bias", &data.qfrc_bias),
            ("qfrc_smooth", &data.qfrc_smooth),
            ("qM", &qm),
            ("qpos", &data.qpos),
            ("qvel", &data.qvel),
            ("qacc", &data.qacc),
            ("qfrc_actuator", &data.qfrc_actuator),
            ("qfrc_passive", &data.qfrc_passive),
            ("qfrc_constraint", &data.qfrc_constraint),
            ("actuator_force", &data.actuator_force),
            ("act", &data.act),
            ("act_dot", &data.act_dot),
            ("sensordata", &data.sensordata),
            ("efc_pos", &data.efc_pos),
            ("efc_margin", &data.efc_margin),
            ("efc_D", &data.efc_d),
            ("efc_R", &data.efc_r),
            ("efc_aref", &data.efc_aref),
            ("efc_force", &data.efc_force),
        ] {
            state += &format!("{s} {name}");
            for v in vals.iter() {
                state += &format!(" {v:e}");
            }
            state += "\n";
        }
        for (name, vals) in [
            ("geom_xpos", data.geom_xpos.as_flattened()),
            ("geom_xmat", data.geom_xmat.as_flattened()),
        ] {
            state += &format!("{s} {name}");
            for v in vals.iter() {
                state += &format!(" {v:e}");
            }
            state += "\n";
        }
        for c in &data.contacts {
            out += &format!(
                "{s} {} {} {:e} {:e} {:e} {:e} {:e} {:e} {:e}\n",
                side_id(c, 0),
                side_id(c, 1),
                c.dist,
                c.pos[0],
                c.pos[1],
                c.pos[2],
                c.frame[0],
                c.frame[1],
                c.frame[2]
            );
        }
    }
    // `PARITY_DUMP_DIR` moves both files out of /tmp.
    let dir = std::env::var("PARITY_DUMP_DIR").unwrap_or_else(|_| "/tmp".into());
    std::fs::write(format!("{dir}/rs_contacts.txt"), out).unwrap();
    std::fs::write(format!("{dir}/rs_state.txt"), state).unwrap();
}

/// Skins against MuJoCo's `mjv_updateActiveSkin`: after each step, every
/// skin vertex and normal, in single precision (scenes in
/// `parity/skins.txt`), from the MJCF and from MuJoCo's MJB.
#[test]
fn skins_with_mujoco() {
    let text = std::fs::read_to_string(parity_dir().join("skins.txt")).unwrap();
    let mut failures = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (name, steps): (&str, usize) = (f[0], f[1].parse().unwrap());
        let golden: Vec<Vec<f32>> =
            std::fs::read_to_string(parity_dir().join(format!("golden/{name}.skins.txt")))
                .unwrap()
                .lines()
                .map(|l| {
                    l.split_whitespace()
                        .skip(1)
                        .map(|x| x.parse().unwrap())
                        .collect()
                })
                .collect();
        let scene = Scene {
            name: name.to_string(),
            steps,
            every: 1,
            bound: None,
            mj_only: true,
        };
        let mut models = vec![("mjcf", Model::compile(&load(&scene)).unwrap())];
        let mjb = parity_dir().join("mjb").join(format!("{name}.mjb"));
        if let Ok(bytes) = std::fs::read(&mjb) {
            models.push(("mjb", threers_physics::mj::mjb::load(&bytes).unwrap()));
        }
        for (how, model) in &models {
            let mut data = Data::new(model);
            if !model.keyframes.is_empty() {
                data.reset_to_keyframe(model, 0);
            }
            let mut off = 0usize;
            for s in 0..=steps {
                if s > 0 {
                    set_ctrl(model, &mut data);
                    data.step(model);
                }
                data.forward(model);
                let (mut vs, mut ns) = (Vec::new(), Vec::new());
                for sk in &model.skins {
                    let (v, n) = threers_physics::mj::skin::vertices(model, &data, sk);
                    vs.extend(v.into_iter().flatten());
                    ns.extend(n.into_iter().flatten());
                }
                vs.extend(ns);
                assert_eq!(
                    vs.len(),
                    golden[s].len(),
                    "{name} ({how}): skin vertex count"
                );
                off += vs.iter().zip(&golden[s]).filter(|(a, b)| a != b).count();
            }
            println!(
                "skins {name} ({how}): {} skins, {off} values differ",
                model.skins.len()
            );
            if off > 0 {
                failures.push(format!("{name} ({how}): {off}"));
            }
        }
    }
    assert!(failures.is_empty(), "skins strayed: {failures:?}");
}

/// Lights placed against MuJoCo's `mj_camlight`: after each step,
/// `light_xpos` and `light_xdir` (scenes in `parity/lights.txt`).
#[test]
fn lights_with_mujoco() {
    let text = std::fs::read_to_string(parity_dir().join("lights.txt")).unwrap();
    let mut failures = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (name, steps): (&str, usize) = (f[0], f[1].parse().unwrap());
        let golden: Vec<Vec<f64>> =
            std::fs::read_to_string(parity_dir().join(format!("golden/{name}.lights.txt")))
                .unwrap()
                .lines()
                .map(|l| {
                    l.split_whitespace()
                        .skip(1)
                        .map(|x| x.parse().unwrap())
                        .collect()
                })
                .collect();
        let scene = Scene {
            name: name.to_string(),
            steps,
            every: 1,
            bound: None,
            mj_only: true,
        };
        // From the MJCF, and from MuJoCo's own compiled model (its MJB).
        let mut models = vec![("mjcf", Model::compile(&load(&scene)).unwrap())];
        let mjb = parity_dir().join("mjb").join(format!("{name}.mjb"));
        if let Ok(bytes) = std::fs::read(&mjb) {
            models.push(("mjb", threers_physics::mj::mjb::load(&bytes).unwrap()));
        }
        for (how, model) in &models {
            let mut data = Data::new(model);
            if !model.keyframes.is_empty() {
                data.reset_to_keyframe(model, 0);
            }
            let mut worst = 0.0f64;
            for s in 0..=steps {
                if s > 0 {
                    set_ctrl(model, &mut data);
                    data.step(model);
                }
                data.forward(model);
                let mine: Vec<f64> = data
                    .light_xpos
                    .iter()
                    .chain(&data.light_xdir)
                    .flatten()
                    .copied()
                    .collect();
                assert_eq!(mine.len(), golden[s].len(), "{name} ({how}): light count");
                for (a, b) in mine.iter().zip(&golden[s]) {
                    worst = worst.max((a - b).abs());
                }
            }
            println!(
                "lights {name} ({how}): {} lights, worst {worst:.2e}",
                model.lights.len()
            );
            if !(worst <= 1e-12) {
                failures.push(format!("{name} ({how}): {worst:e}"));
            }
        }
    }
    assert!(failures.is_empty(), "lights strayed: {failures:?}");
}

/// Rays against flexes against MuJoCo's `mj_rayFlex`: after the steps, a
/// fixed fan of rays at each flex under each choice of its parts (scenes
/// in `parity/rayflex.txt`, rays as `mjref`'s `rayflex` form casts them).
#[test]
fn ray_flex_with_mujoco() {
    use threers_physics::mj::ray::{self, FlexParts};
    const PARTS: [[usize; 5]; 7] = [
        [1, 0, 0, 0, 0],
        [0, 1, 0, 0, 0],
        [0, 0, 1, 0, 0],
        [0, 0, 1, 0, 1],
        [0, 0, 0, 1, 0],
        [1, 1, 1, 0, 0],
        [1, 0, 0, 1, 0],
    ];
    let text = std::fs::read_to_string(parity_dir().join("rayflex.txt")).unwrap();
    let mut failures = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (name, steps): (&str, usize) = (f[0], f[1].parse().unwrap());
        let golden =
            std::fs::read_to_string(parity_dir().join(format!("golden/{name}.rayflex.txt")))
                .unwrap();
        let scene = Scene {
            name: name.to_string(),
            steps,
            every: 1,
            bound: None,
            mj_only: true,
        };
        let model = Model::compile(&load(&scene)).unwrap();
        let mut data = Data::new(&model);
        if !model.keyframes.is_empty() {
            data.reset_to_keyframe(&model, 0);
        }
        for _ in 0..steps {
            set_ctrl(&model, &mut data);
            data.step(&model);
        }
        data.forward(&model);
        let mut lines = golden.lines();
        let (mut worst, mut vert_off, mut n) = (0.0f64, 0, 0);
        for fl in 0..model.flexes.len() {
            let x = &data.flexvert_xpos[fl];
            let nv = x.len();
            let (mut c, mut lo, mut hi) = ([0.0; 3], [0.0; 3], [0.0; 3]);
            for (i, p) in x.iter().enumerate() {
                for j in 0..3 {
                    c[j] += p[j];
                    if i == 0 || p[j] < lo[j] {
                        lo[j] = p[j];
                    }
                    if i == 0 || p[j] > hi[j] {
                        hi[j] = p[j];
                    }
                }
            }
            let mut e = 0.0f64;
            for j in 0..3 {
                c[j] /= nv as f64;
                if (hi[j] - lo[j]) / 2.0 > e {
                    e = (hi[j] - lo[j]) / 2.0;
                }
            }
            e += model.flexes[fl].radius;
            for (pi, p) in PARTS.iter().enumerate() {
                let parts = FlexParts {
                    vert: p[0] != 0,
                    edge: p[1] != 0,
                    face: p[2] != 0,
                    skin: p[3] != 0,
                    layer: p[4],
                };
                for k in 0..98i64 {
                    let r = k % 49;
                    let a = (r % 7 - 3) as f64 / 3.0 * 0.8;
                    let b = (r / 7 - 3) as f64 / 3.0 * 0.8;
                    let (pnt, vec) = if k < 49 {
                        (
                            [c[0] + e * a, c[1] + e * b, c[2] + e * 2.0],
                            [0.05 * a, -0.03 * b, -1.0],
                        )
                    } else {
                        (
                            [c[0] + e * 2.0, c[1] + e * a, c[2] + e * b],
                            [-1.0, 0.02 * b, 0.04 * a],
                        )
                    };
                    let (dist, nrm, vid) = ray::flex(&model, &data, fl, parts, pnt, vec);
                    let g: Vec<&str> = lines
                        .next()
                        .expect("golden too short")
                        .split_whitespace()
                        .collect();
                    assert_eq!(
                        (g[0], g[1], g[2]),
                        (&*fl.to_string(), &*pi.to_string(), &*k.to_string())
                    );
                    let gd: f64 = g[3].parse().unwrap();
                    let gv: i64 = g[4].parse().unwrap();
                    let gn: Vec<f64> = g[5..8].iter().map(|x| x.parse().unwrap()).collect();
                    worst = worst.max((dist - gd).abs());
                    for j in 0..3 {
                        worst = worst.max((nrm[j] - gn[j]).abs());
                    }
                    if vid.map_or(-1, |v| v as i64) != gv {
                        vert_off += 1;
                    }
                    n += 1;
                }
            }
        }
        println!("rayflex {name}: {n} rays, worst {worst:.2e}, {vert_off} nearest vertices differ");
        if !(worst <= 1e-12) || vert_off > 0 {
            failures.push(format!("{name}: {worst:e}, {vert_off} vertices"));
        }
    }
    assert!(
        failures.is_empty(),
        "rays against flexes strayed: {failures:?}"
    );
}

/// Inverse dynamics against MuJoCo: after each step, forward then
/// inverse, `qfrc_inverse` compared (scenes and bounds in
/// `parity/inverse.txt`).
#[test]
fn inverse_dynamics_with_mujoco() {
    let text = std::fs::read_to_string(parity_dir().join("inverse.txt")).unwrap();
    let mut failures = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (name, steps, bound): (&str, usize, f64) =
            (f[0], f[1].parse().unwrap(), f[2].parse().unwrap());
        let golden: Vec<Vec<f64>> =
            std::fs::read_to_string(parity_dir().join(format!("golden/{name}.inverse.txt")))
                .unwrap()
                .lines()
                .map(|l| {
                    l.split_whitespace()
                        .skip(1)
                        .map(|x| x.parse().unwrap())
                        .collect()
                })
                .collect();
        let scene = Scene {
            name: name.to_string(),
            steps,
            every: 1,
            bound: None,
            mj_only: true,
        };
        let robot = load(&scene);
        let model = Model::compile(&robot).unwrap();
        let mut data = Data::new(&model);
        if !model.keyframes.is_empty() {
            data.reset_to_keyframe(&model, 0);
        }
        let mut worst = 0.0f64;
        for s in 0..=steps {
            if s > 0 {
                set_ctrl(&model, &mut data);
                data.step(&model);
            }
            data.forward(&model);
            data.inverse(&model);
            for (a, b) in data.qfrc_inverse.iter().zip(&golden[s]) {
                worst = worst.max((a - b).abs());
            }
        }
        println!("inverse {name}: {worst:.2e} (bound {bound:e})");
        if !(worst <= bound) {
            failures.push(format!("{name}: {worst:e} > {bound:e}"));
        }
    }
    assert!(
        failures.is_empty(),
        "inverse dynamics strayed: {failures:?}"
    );
}
