//! A rig as a file: its rules, springs and drivers, by the names of the
//! objects they hold.
//!
//! What [`Rig::add_to`](super::Rig::add_to) and a loader put in a scene is
//! saved with the scene. The rules between its objects are made in code and
//! were lost with the program. A [`RigFile`] writes them as JSON, naming
//! each object, and reads them back onto any scene whose objects have those
//! names: the same character loaded again, or another with the same
//! skeleton.
//!
//! ```
//! use threers::rigging::{Constraint, RigFile};
//! use threers::{Object3D, Scene, Vector3};
//!
//! let mut scene = Scene::new();
//! let mut named = |scene: &mut Scene, name: &str| {
//!     let mut o = Object3D::group();
//!     o.name = name.into();
//!     scene.add(o)
//! };
//! let (eye, prey) = (named(&mut scene, "eye"), named(&mut scene, "prey"));
//! let mut rig = RigFile::default();
//! rig.constraints.add(eye, Constraint::Point { target: prey, offset: Vector3::ZERO });
//!
//! let text = rig.to_json(&scene)?;
//! let again = RigFile::from_json(&text, &mut scene)?;
//! assert_eq!(again.constraints.len(), 1);
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

use super::constraints::Rule;
use super::pose_driver::Measure;
use super::{
    fail, Collider, Constraint, Constraints, Kernel, PoseDriver, RigError, Space, SpringBones,
    SpringOptions, Up,
};
use crate::core::ObjectId;
use crate::loaders::json::{self, Value};
use crate::math::{Matrix4, Quaternion, Vector3};
use crate::scene::Scene;
use std::collections::HashMap;

/// Everything about a rig that is not in its scene.
#[derive(Debug, Clone, Default)]
pub struct RigFile {
    pub constraints: Constraints,
    pub springs: SpringBones,
    /// Pose drivers, each by a name of your choosing.
    pub drivers: Vec<(String, PoseDriver)>,
}

fn numbers(all: &[f32]) -> Value {
    Value::Array(all.iter().map(|&c| Value::Number(c as f64)).collect())
}

fn vector(v: Vector3) -> Value {
    numbers(&v.to_array())
}

fn rows(all: &[Vec<f64>]) -> Value {
    let row = |r: &Vec<f64>| Value::Array(r.iter().map(|&c| Value::Number(c)).collect());
    Value::Array(all.iter().map(row).collect())
}

struct Names<'a> {
    scene: &'a Scene,
    /// How many objects have each name.
    count: HashMap<&'a str, usize>,
}

impl<'a> Names<'a> {
    fn new(scene: &'a Scene) -> Names<'a> {
        let mut count = HashMap::new();
        for (_, o) in scene.arena.nodes.iter() {
            *count.entry(o.name.as_str()).or_insert(0) += 1;
        }
        Names { scene, count }
    }

    fn of(&self, id: ObjectId) -> Result<Value, RigError> {
        let Some(o) = self.scene.get(id) else {
            return fail("the rig holds an object that is not in the scene");
        };
        if o.name.is_empty() {
            return fail("the rig holds an object with no name");
        }
        if self.count.get(o.name.as_str()) != Some(&1) {
            return fail(format!("more than one object is named {:?}", o.name));
        }
        Ok(Value::string(o.name.clone()))
    }
}

fn up_to_json(up: Up, names: &Names) -> Result<Value, RigError> {
    Ok(match up {
        Up::Free => Value::string("free"),
        Up::World(v) => Value::object([("world", vector(v))]),
        Up::Object(o) => Value::object([("object", names.of(o)?)]),
    })
}

fn rule_to_json(rule: &Rule, names: &Names) -> Result<Value, RigError> {
    let mut all: Vec<(&str, Value)> = vec![
        ("owner", names.of(rule.owner)?),
        ("weight", Value::Number(rule.weight as f64)),
    ];
    let kind = match &rule.constraint {
        Constraint::Point { target, offset } => {
            all.extend([("target", names.of(*target)?), ("offset", vector(*offset))]);
            "point"
        }
        Constraint::Orient { target, offset } => {
            let q = numbers(&[offset.x, offset.y, offset.z, offset.w]);
            all.extend([("target", names.of(*target)?), ("offset", q)]);
            "orient"
        }
        Constraint::Parent { target, offset } => {
            all.extend([
                ("target", names.of(*target)?),
                ("offset", numbers(&offset.elements)),
            ]);
            "parent"
        }
        Constraint::Aim {
            target,
            axis,
            up_axis,
            up,
        } => {
            all.extend([
                ("target", names.of(*target)?),
                ("axis", vector(*axis)),
                ("up_axis", vector(*up_axis)),
                ("up", up_to_json(*up, names)?),
            ]);
            "aim"
        }
        Constraint::Clamp { min, max, space } => {
            let space = Value::string(if *space == Space::World {
                "world"
            } else {
                "local"
            });
            all.extend([
                ("min", vector(*min)),
                ("max", vector(*max)),
                ("space", space),
            ]);
            "clamp"
        }
        Constraint::Distance { target, min, max } => {
            all.extend([
                ("target", names.of(*target)?),
                ("min", Value::Number(*min as f64)),
                ("max", Value::Number(*max as f64)),
            ]);
            "distance"
        }
        Constraint::Spring {
            target,
            stiffness,
            damping,
        } => {
            all.extend([
                ("target", names.of(*target)?),
                ("stiffness", Value::Number(*stiffness as f64)),
                ("damping", Value::Number(*damping as f64)),
            ]);
            "spring"
        }
        Constraint::Path {
            points,
            closed,
            at,
            forward,
            up,
        } => {
            all.extend([
                (
                    "points",
                    Value::Array(points.iter().map(|p| vector(*p)).collect()),
                ),
                ("closed", Value::Bool(*closed)),
                ("at", Value::Number(*at as f64)),
                ("forward", forward.map_or(Value::Null, vector)),
                ("up", up_to_json(*up, names)?),
            ]);
            "path"
        }
        Constraint::Limb {
            root,
            mid,
            target,
            pole,
        } => {
            let pole = match pole {
                Some(p) => names.of(*p)?,
                None => Value::Null,
            };
            all.extend([
                ("root", names.of(*root)?),
                ("mid", names.of(*mid)?),
                ("target", names.of(*target)?),
                ("pole", pole),
            ]);
            "limb"
        }
        Constraint::Spline {
            joints,
            points,
            twist,
        } => {
            let joints: Result<Vec<Value>, RigError> =
                joints.iter().map(|j| names.of(*j)).collect();
            all.extend([
                ("joints", Value::Array(joints?)),
                (
                    "points",
                    Value::Array(points.iter().map(|p| vector(*p)).collect()),
                ),
                ("twist", Value::Number(*twist as f64)),
            ]);
            "spline"
        }
    };
    all.push(("kind", Value::string(kind)));
    Ok(Value::Object(
        all.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}

/// Reads the members of one object of a file.
struct Reader<'a> {
    v: &'a Value,
    what: &'a str,
    ids: &'a HashMap<String, Option<ObjectId>>,
}

impl Reader<'_> {
    fn member(&self, key: &str) -> Result<&Value, RigError> {
        match self.v.get(key) {
            Some(v) => Ok(v),
            None => fail(format!("a {} has no {key:?}", self.what)),
        }
    }

    fn number(&self, key: &str) -> Result<f32, RigError> {
        match self.member(key)?.as_number() {
            Some(n) if n.is_finite() => Ok(n as f32),
            _ => fail(format!("the {key:?} of a {} is not a number", self.what)),
        }
    }

    fn floats(&self, v: &Value, key: &str, n: usize) -> Result<Vec<f32>, RigError> {
        let all: Option<Vec<f32>> = (v.as_array())
            .and_then(|a| {
                a.iter()
                    .map(|c| c.as_number().filter(|n| n.is_finite()))
                    .collect()
            })
            .map(|a: Vec<f64>| a.into_iter().map(|c| c as f32).collect());
        match all {
            Some(a) if a.len() == n => Ok(a),
            _ => fail(format!("the {key:?} of a {} is not {n} numbers", self.what)),
        }
    }

    fn vector_of(&self, v: &Value, key: &str) -> Result<Vector3, RigError> {
        let c = self.floats(v, key, 3)?;
        Ok(Vector3::new(c[0], c[1], c[2]))
    }

    fn vector(&self, key: &str) -> Result<Vector3, RigError> {
        self.vector_of(self.member(key)?, key)
    }

    fn vectors(&self, key: &str) -> Result<Vec<Vector3>, RigError> {
        let Some(all) = self.member(key)?.as_array() else {
            return fail(format!("the {key:?} of a {} is not a list", self.what));
        };
        all.iter().map(|v| self.vector_of(v, key)).collect()
    }

    fn id_of(&self, v: &Value, key: &str) -> Result<ObjectId, RigError> {
        let Some(name) = v.as_str() else {
            return fail(format!("the {key:?} of a {} is not a name", self.what));
        };
        match self.ids.get(name) {
            Some(Some(id)) => Ok(*id),
            Some(None) => fail(format!("more than one object is named {name:?}")),
            None => fail(format!("no object is named {name:?}")),
        }
    }

    fn id(&self, key: &str) -> Result<ObjectId, RigError> {
        self.id_of(self.member(key)?, key)
    }

    fn ids(&self, key: &str) -> Result<Vec<ObjectId>, RigError> {
        let Some(all) = self.member(key)?.as_array() else {
            return fail(format!("the {key:?} of a {} is not a list", self.what));
        };
        all.iter().map(|v| self.id_of(v, key)).collect()
    }

    fn up(&self) -> Result<Up, RigError> {
        let v = self.member("up")?;
        if v.as_str() == Some("free") {
            Ok(Up::Free)
        } else if let Some(w) = v.get("world") {
            Ok(Up::World(self.vector_of(w, "up")?))
        } else if let Some(o) = v.get("object") {
            Ok(Up::Object(self.id_of(o, "up")?))
        } else {
            fail("an up is \"free\", {\"world\"} or {\"object\"}")
        }
    }

    fn rule(&self) -> Result<Rule, RigError> {
        let kind = self.member("kind")?.as_str().unwrap_or("");
        let constraint = match kind {
            "point" => Constraint::Point {
                target: self.id("target")?,
                offset: self.vector("offset")?,
            },
            "orient" => {
                let q = self.floats(self.member("offset")?, "offset", 4)?;
                Constraint::Orient {
                    target: self.id("target")?,
                    offset: Quaternion::new(q[0], q[1], q[2], q[3]),
                }
            }
            "parent" => {
                let m = self.floats(self.member("offset")?, "offset", 16)?;
                let mut offset = Matrix4::identity();
                offset.elements.copy_from_slice(&m);
                Constraint::Parent {
                    target: self.id("target")?,
                    offset,
                }
            }
            "aim" => Constraint::Aim {
                target: self.id("target")?,
                axis: self.vector("axis")?,
                up_axis: self.vector("up_axis")?,
                up: self.up()?,
            },
            "clamp" => Constraint::Clamp {
                min: self.vector("min")?,
                max: self.vector("max")?,
                space: match self.member("space")?.as_str() {
                    Some("world") => Space::World,
                    Some("local") => Space::Local,
                    _ => return fail("a clamp's space is \"local\" or \"world\""),
                },
            },
            "distance" => Constraint::Distance {
                target: self.id("target")?,
                min: self.number("min")?,
                max: self.number("max")?,
            },
            "spring" => Constraint::Spring {
                target: self.id("target")?,
                stiffness: self.number("stiffness")?,
                damping: self.number("damping")?,
            },
            "path" => Constraint::Path {
                points: self.vectors("points")?,
                closed: self.member("closed")?.as_bool().unwrap_or(false),
                at: self.number("at")?,
                forward: match self.member("forward")? {
                    Value::Null => None,
                    v => Some(self.vector_of(v, "forward")?),
                },
                up: self.up()?,
            },
            "limb" => Constraint::Limb {
                root: self.id("root")?,
                mid: self.id("mid")?,
                target: self.id("target")?,
                pole: match self.member("pole")? {
                    Value::Null => None,
                    v => Some(self.id_of(v, "pole")?),
                },
            },
            "spline" => Constraint::Spline {
                joints: self.ids("joints")?,
                points: self.vectors("points")?,
                twist: self.number("twist")?,
            },
            other => return fail(format!("{other:?} is not a kind of constraint")),
        };
        Ok(Rule {
            owner: self.id("owner")?,
            constraint,
            weight: self.number("weight")?.clamp(0.0, 1.0),
            spring: None,
        })
    }
}

pub(crate) fn driver_to_json(name: &str, d: &PoseDriver) -> Value {
    let kernel = match d.kernel {
        Kernel::Linear => Value::string("linear"),
        Kernel::Cubic => Value::string("cubic"),
        Kernel::Gaussian(w) => Value::object([("gaussian", Value::Number(w))]),
    };
    let measure = if d.measure == Measure::Turn {
        "turn"
    } else {
        "straight"
    };
    Value::object([
        ("name", Value::string(name)),
        ("kernel", kernel),
        ("measure", Value::string(measure)),
        ("poses", rows(&d.poses)),
        ("shares", rows(&d.shares)),
        ("trend", rows(&d.trend)),
    ])
}

pub(crate) fn driver_from_json(v: &Value) -> Result<(String, PoseDriver), RigError> {
    let table = |key: &str| -> Result<Vec<Vec<f64>>, RigError> {
        let bad = || RigError(format!("a driver's {key:?} is not rows of numbers"));
        let all = v.get(key).and_then(Value::as_array).ok_or_else(bad)?;
        let mut out = Vec::new();
        for row in all {
            let row: Option<Vec<f64>> = (row.as_array()).and_then(|r| {
                r.iter()
                    .map(|c| c.as_number().filter(|n| n.is_finite()))
                    .collect()
            });
            out.push(row.ok_or_else(bad)?);
        }
        Ok(out)
    };
    let kernel = match v.get("kernel") {
        Some(k) if k.as_str() == Some("linear") => Kernel::Linear,
        Some(k) if k.as_str() == Some("cubic") => Kernel::Cubic,
        Some(k) => match k.get("gaussian").and_then(Value::as_number) {
            Some(w) if w > 0.0 && w.is_finite() => Kernel::Gaussian(w),
            _ => {
                return fail("a driver's kernel is \"linear\", \"cubic\" or {\"gaussian\": width}")
            }
        },
        None => return fail("a driver has no \"kernel\""),
    };
    let measure = match v.get("measure").and_then(Value::as_str) {
        Some("turn") => Measure::Turn,
        Some("straight") => Measure::Straight,
        _ => return fail("a driver's measure is \"straight\" or \"turn\""),
    };
    let (poses, shares, trend) = (table("poses")?, table("shares")?, table("trend")?);
    // What evaluating takes for granted: a pose, and rows of one length.
    let dims = poses.first().map_or(0, Vec::len);
    let outs = shares.first().map_or(0, Vec::len);
    let even = dims > 0
        && poses.iter().all(|p| p.len() == dims)
        && shares.len() == poses.len()
        && shares.iter().chain(&trend).all(|s| s.len() == outs)
        && trend.len() <= 1 + dims;
    if !even {
        return fail("a driver's poses, shares and trend do not fit each other");
    }
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let driver = PoseDriver {
        poses,
        shares,
        trend,
        kernel,
        measure,
    };
    Ok((name, driver))
}

impl RigFile {
    /// The rig as JSON. Every object it holds must be in `scene` and have a
    /// name no other object has. How springs are moving is not saved: they
    /// start at rest.
    pub fn to_json(&self, scene: &Scene) -> Result<String, RigError> {
        let names = Names::new(scene);
        let rules: Result<Vec<Value>, RigError> = (self.constraints.rules.iter())
            .map(|r| rule_to_json(r, &names))
            .collect();
        let mut chains = Vec::new();
        for chain in &self.springs.chains {
            let mut joints: Vec<Value> = Vec::new();
            for (i, link) in chain.links.iter().enumerate() {
                if i == 0 {
                    joints.push(names.of(link.joint)?);
                }
                joints.push(names.of(link.child)?);
            }
            let o = chain.options;
            chains.push(Value::object([
                ("joints", Value::Array(joints)),
                ("stiffness", Value::Number(o.stiffness as f64)),
                ("damping", Value::Number(o.damping as f64)),
                ("gravity", vector(o.gravity)),
                ("radius", Value::Number(o.radius as f64)),
            ]));
        }
        let mut colliders = Vec::new();
        for c in &self.springs.colliders {
            colliders.push(Value::object([
                ("object", names.of(c.object)?),
                ("offset", vector(c.offset)),
                ("tail", c.tail.map_or(Value::Null, vector)),
                ("radius", Value::Number(c.radius as f64)),
            ]));
        }
        let drivers = (self.drivers.iter())
            .map(|(name, d)| driver_to_json(name, d))
            .collect();
        let file = Value::object([
            ("threers_rig", Value::Number(1.0)),
            ("constraints", Value::Array(rules?)),
            ("chains", Value::Array(chains)),
            ("colliders", Value::Array(colliders)),
            ("drivers", Value::Array(drivers)),
        ]);
        Ok(file.to_json())
    }

    /// A rig read onto a scene, whose objects are found by their names.
    /// Spring chains settle to the pose the scene has now, as
    /// [`SpringBones::add_chain`] has it: load the rig with the figure in
    /// its rest pose.
    pub fn from_json(text: &str, scene: &mut Scene) -> Result<RigFile, RigError> {
        let file = json::parse(text).map_err(|e| RigError(format!("not JSON: {e}")))?;
        if file.get("threers_rig").and_then(Value::as_number) != Some(1.0) {
            return fail("this is not a rig file of a version that can be read");
        }
        // A name two objects have names neither.
        let mut ids: HashMap<String, Option<ObjectId>> = HashMap::new();
        for (id, o) in scene.arena.nodes.iter() {
            ids.entry(o.name.clone())
                .and_modify(|e| *e = None)
                .or_insert(Some(id));
        }
        let list = |key: &str| {
            file.get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let mut rig = RigFile::default();
        for v in &list("constraints") {
            let reader = Reader {
                v,
                what: "constraint",
                ids: &ids,
            };
            rig.constraints.rules.push(reader.rule()?);
        }
        for v in &list("chains") {
            let r = Reader {
                v,
                what: "chain",
                ids: &ids,
            };
            let options = SpringOptions {
                stiffness: r.number("stiffness")?,
                damping: r.number("damping")?,
                gravity: r.vector("gravity")?,
                radius: r.number("radius")?,
            };
            rig.springs.add_chain(scene, &r.ids("joints")?, options)?;
        }
        for v in &list("colliders") {
            let r = Reader {
                v,
                what: "collider",
                ids: &ids,
            };
            rig.springs.add_collider(Collider {
                object: r.id("object")?,
                offset: r.vector("offset")?,
                tail: match r.member("tail")? {
                    Value::Null => None,
                    v => Some(r.vector_of(v, "tail")?),
                },
                radius: r.number("radius")?,
            });
        }
        for v in &list("drivers") {
            rig.drivers.push(driver_from_json(v)?);
        }
        Ok(rig)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;
    use crate::rigging::constraints::place;

    fn named(scene: &mut Scene, parent: Option<ObjectId>, name: &str, p: [f32; 3]) -> ObjectId {
        let mut o = Object3D::group();
        o.name = name.into();
        o.position = Vector3::new(p[0], p[1], p[2]);
        match parent {
            Some(parent) => scene.add_to(parent, o),
            None => scene.add(o),
        }
    }

    /// A scene with a chain, two targets and a tail, the same every time.
    fn build() -> (Scene, HashMap<&'static str, ObjectId>) {
        let mut scene = Scene::new();
        let mut ids = HashMap::new();
        let mut last = None;
        for (name, p) in [
            ("a", [0.0, 1.0, 0.0]),
            ("b", [0.4, 0.1, 0.0]),
            ("c", [0.4, -0.1, 0.0]),
            ("d", [0.3, 0.0, 0.0]),
        ] {
            last = Some(named(&mut scene, last, name, p));
            ids.insert(name, last.unwrap());
        }
        for (name, p) in [
            ("goal", [0.5, 1.4, 0.3]),
            ("pole", [0.0, 0.0, 5.0]),
            ("eye", [2.0, 1.0, 0.0]),
        ] {
            ids.insert(name, named(&mut scene, None, name, p));
        }
        let t0 = named(&mut scene, Some(ids["eye"]), "tail0", [0.0, -0.2, 0.0]);
        ids.insert("tail0", t0);
        ids.insert(
            "tail1",
            named(&mut scene, Some(t0), "tail1", [0.0, -0.3, 0.0]),
        );
        (scene, ids)
    }

    fn rig(scene: &mut Scene, ids: &HashMap<&'static str, ObjectId>) -> RigFile {
        let mut rig = RigFile::default();
        let c = &mut rig.constraints;
        c.add(
            ids["c"],
            Constraint::Limb {
                root: ids["a"],
                mid: ids["b"],
                target: ids["goal"],
                pole: Some(ids["pole"]),
            },
        );
        c.add(
            ids["eye"],
            Constraint::Aim {
                target: ids["c"],
                axis: Vector3::new(0.0, 0.0, 1.0),
                up_axis: Vector3::new(0.0, 1.0, 0.0),
                up: Up::Object(ids["pole"]),
            },
        );
        let parent = Constraint::parent(scene, ids["d"], ids["goal"]);
        let w = c.add(ids["d"], parent);
        c.set_weight(w, 0.25);
        for extra in [
            Constraint::Point {
                target: ids["goal"],
                offset: Vector3::new(0.1, 0.2, 0.3),
            },
            Constraint::Orient {
                target: ids["a"],
                offset: Quaternion::from_euler_xyz(0.1, 0.2, 0.3),
            },
            Constraint::Clamp {
                min: Vector3::new(-9.0, -9.0, -9.0),
                max: Vector3::new(9.0, 9.0, 9.0),
                space: Space::World,
            },
            Constraint::Distance {
                target: ids["a"],
                min: 0.5,
                max: 30.0,
            },
            Constraint::Spring {
                target: ids["goal"],
                stiffness: 50.0,
                damping: 14.0,
            },
            Constraint::Path {
                points: vec![Vector3::ZERO, Vector3::new(1.0, 2.0, 3.0)],
                closed: true,
                at: 0.3,
                forward: Some(Vector3::new(1.0, 0.0, 0.0)),
                up: Up::World(Vector3::new(0.0, 1.0, 0.0)),
            },
            Constraint::Path {
                points: vec![],
                closed: false,
                at: 0.0,
                forward: None,
                up: Up::Free,
            },
            Constraint::Limb {
                root: ids["a"],
                mid: ids["b"],
                target: ids["goal"],
                pole: None,
            },
            Constraint::Spline {
                joints: vec![ids["tail1"]],
                points: vec![Vector3::ZERO, Vector3::new(0.0, 1.0, 0.0)],
                twist: 0.5,
            },
        ] {
            // Held by the pole, which nothing else reads, so they do not
            // disturb the rest.
            let n = c.add(ids["pole"], extra);
            c.set_weight(n, 0.0);
        }
        let o = SpringOptions {
            stiffness: 40.0,
            ..SpringOptions::default()
        };
        rig.springs
            .add_chain(scene, &[ids["eye"], ids["tail0"], ids["tail1"]], o)
            .unwrap();
        rig.springs.add_collider(Collider {
            object: ids["a"],
            offset: Vector3::new(0.0, 0.1, 0.0),
            tail: Some(Vector3::new(0.0, 0.5, 0.0)),
            radius: 0.2,
        });
        let poses = [vec![0.0, 0.0], vec![1.0, 0.5], vec![0.2, 2.0]];
        let values = [vec![0.0], vec![1.0], vec![0.3]];
        for (name, kernel) in [
            ("l", Kernel::Linear),
            ("g", Kernel::Gaussian(0.8)),
            ("c", Kernel::Cubic),
        ] {
            let d = PoseDriver::new(&poses, &values, kernel).unwrap();
            rig.drivers.push((name.into(), d));
        }
        let turns = [
            Quaternion::identity(),
            Quaternion::from_euler_xyz(1.0, 0.0, 0.0),
        ];
        let d =
            PoseDriver::rotations(&turns, &[vec![0.0], vec![1.0]], Kernel::Gaussian(1.0)).unwrap();
        rig.drivers.push(("turn".into(), d));
        rig
    }

    /// A rig saved and read onto a scene built again does there exactly
    /// what the first does.
    #[test]
    fn a_rig_read_back_does_what_it_did() {
        let (mut scene, ids) = build();
        let mut first = rig(&mut scene, &ids);
        let text = first.to_json(&scene).unwrap();
        let (mut other, there) = build();
        let mut second = RigFile::from_json(&text, &mut other).unwrap();
        assert_eq!(second.constraints.len(), 12);
        // The same text again: nothing was lost on the way.
        assert_eq!(second.to_json(&other).unwrap(), text);
        for step in 0..40 {
            for (s, i) in [(&mut scene, &ids), (&mut other, &there)] {
                s.get_mut(i["goal"]).unwrap().position.y = 1.4 + 0.2 * (step as f32 * 0.3).sin();
                s.get_mut(i["eye"]).unwrap().position.x = 2.0 + 0.3 * (step as f32 * 0.5).cos();
            }
            first.constraints.solve(&mut scene, 1.0 / 60.0);
            first.springs.step(&mut scene, 1.0 / 60.0);
            second.constraints.solve(&mut other, 1.0 / 60.0);
            second.springs.step(&mut other, 1.0 / 60.0);
            for name in ["b", "c", "d", "tail1", "eye"] {
                assert_eq!(
                    place(&scene, ids[name]),
                    place(&other, there[name]),
                    "{step} {name}"
                );
            }
            let (a, b) = (
                scene.get(ids["eye"]).unwrap(),
                other.get(there["eye"]).unwrap(),
            );
            assert_eq!(a.quaternion, b.quaternion);
        }
        // The hand did go to its goal, so the check above is of something.
        assert!((place(&scene, ids["c"]) - place(&scene, ids["goal"])).length() < 1e-3);
        for ((na, a), (nb, b)) in first.drivers.iter().zip(&second.drivers) {
            assert_eq!(na, nb);
            let at = [0.4, 0.9, 0.1, 0.8];
            assert_eq!(a.eval(&at[..a.sizes().0]), b.eval(&at[..b.sizes().0]));
        }
    }

    #[test]
    fn names_that_cannot_find_their_object_are_refused() {
        let (mut scene, ids) = build();
        let good = rig(&mut scene, &ids).to_json(&scene).unwrap();
        // An object without a name, and two with one.
        let mut rig = RigFile::default();
        let bare = scene.add(Object3D::group());
        rig.constraints.add(
            bare,
            Constraint::Point {
                target: ids["a"],
                offset: Vector3::ZERO,
            },
        );
        assert!(rig.to_json(&scene).unwrap_err().0.contains("no name"));
        let twin = named(&mut scene, None, "goal", [0.0; 3]);
        let mut rig = RigFile::default();
        rig.constraints.add(
            ids["a"],
            Constraint::Point {
                target: twin,
                offset: Vector3::ZERO,
            },
        );
        assert!(rig.to_json(&scene).unwrap_err().0.contains("more than one"));
        assert!(RigFile::from_json(&good, &mut scene)
            .unwrap_err()
            .0
            .contains("more than one"));
        let mut empty = Scene::new();
        assert!(RigFile::from_json(&good, &mut empty)
            .unwrap_err()
            .0
            .contains("no object is named"));
        for (text, why) in [
            ("", "not JSON"),
            ("{}", "not a rig file"),
            ("{\"threers_rig\":2}", "not a rig file"),
            ("{\"threers_rig\":1,\"constraints\":[{}]}", "no \"kind\""),
            ("{\"threers_rig\":1,\"constraints\":[{\"kind\":\"glue\"}]}", "not a kind"),
            ("{\"threers_rig\":1,\"drivers\":[{}]}", "kernel"),
            ("{\"threers_rig\":1,\"drivers\":[{\"kernel\":\"linear\",\"measure\":\"straight\",\"poses\":[[1]],\"shares\":[],\"trend\":[]}]}", "do not fit"),
            ("{\"threers_rig\":1,\"drivers\":[{\"kernel\":\"linear\",\"measure\":\"straight\",\"poses\":[[]],\"shares\":[[]],\"trend\":[]}]}", "do not fit"),
        ] {
            let e = RigFile::from_json(text, &mut empty).unwrap_err();
            assert!(e.0.contains(why), "{text}: {e}");
        }
        // The least there can be.
        let none = RigFile::from_json("{\"threers_rig\":1}", &mut empty).unwrap();
        assert!(none.constraints.is_empty() && none.drivers.is_empty());
        // A file cut anywhere, or with any one of its values gone wrong,
        // is an error or a rig, and never a panic.
        let (mut scene, _) = build();
        for end in (0..good.len()).step_by(7) {
            if good.is_char_boundary(end) {
                let _ = RigFile::from_json(&good[..end], &mut scene);
            }
        }
        for (from, to) in [
            ("[", "{"),
            ("1", "\"x\""),
            ("\"a\"", "7"),
            ("0.", "null"),
            ("]", ""),
        ] {
            let mut at = 0;
            while let Some(i) = good[at..].find(from) {
                let broken = format!("{}{to}{}", &good[..at + i], &good[at + i + from.len()..]);
                if let Ok(mut rig) = RigFile::from_json(&broken, &mut scene) {
                    rig.constraints.solve(&mut scene, 0.1);
                    rig.springs.step(&mut scene, 0.1);
                    for (_, d) in &rig.drivers {
                        let _ = d.eval(&[0.5; 4]);
                    }
                }
                at += i + from.len();
            }
        }
    }
}
