//! Takes: variations of one scene, kept side by side.
//!
//! The scene as it stands is the main take. Every other [`Take`] is a list
//! of *overrides* — a property by path and the value, or the keys, it has
//! in that take — under a parent whose overrides it inherits. Switching to
//! a take ([`Takes::switch`]) puts back what the take before it changed and
//! writes its own, so any number of looks, layouts, camera angles and
//! animations live in one scene, and all of them render in one go
//! ([`Takes::each`]).
//!
//! A take may also name a camera, replace the materials of objects (by
//! name, from the materials given to [`Takes::add_material`]) and hold
//! settings for whatever renders it — each inherited from its parent
//! unless it says otherwise.
//!
//! ```
//! use threers::params::{Take, Takes};
//! use threers::prelude::*;
//!
//! let mut scene = Scene::new();
//! let mut cup = Object3D::mesh(Mesh::new(
//!     BoxGeometry::new(1.0, 1.0, 1.0),
//!     Material::Standard(StandardMaterial::new(Color::WHITE)),
//! ));
//! cup.name = "Cup".into();
//! let id = scene.add(cup);
//!
//! let mut takes = Takes::new();
//! takes.add(Take::new("Red").set("Cup.material.color", Color::new(1.0, 0.0, 0.0)))?;
//! takes.add(Take::new("Red, tall").under("Red").set("Cup.scale.y", 2.0).camera("Low"))?;
//!
//! takes.switch("Red, tall", 0.0, &mut scene)?;
//! assert_eq!(scene.get(id).unwrap().scale.y, 2.0);
//! assert_eq!(takes.camera("Red, tall"), Some("Low"));
//! takes.switch("Main", 0.0, &mut scene)?;
//! assert_eq!(scene.get(id).unwrap().scale.y, 1.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use super::json::{ease_to_json, keys_from_json, value_from_json, value_to_json};
use super::keys::{Extrapolate, Keys};
use super::set::{error, ParamError};
use super::target::ParamTarget;
use super::value::ParamValue;
use crate::animation::three::{AnimationHost, SceneHost};
use crate::core::ObjectKind;
use crate::loaders::json::{self, Value};
use crate::materials::Material;
use crate::scene::Scene;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The name of the take that is the scene as it stands.
pub const MAIN: &str = "Main";

/// What a property is in a take.
#[derive(Debug, Clone, PartialEq)]
pub enum TakeValue {
    Value(ParamValue),
    /// Animated, in this take alone.
    Keys(Keys),
}

impl TakeValue {
    fn at(&self, time: f64) -> Option<ParamValue> {
        match self {
            TakeValue::Value(v) => Some(*v),
            TakeValue::Keys(k) => k.sample(time),
        }
    }
}

/// One variation: what it changes, and what it is seen through.
#[derive(Debug, Clone, PartialEq)]
pub struct Take {
    pub name: String,
    /// The take whose overrides this one starts from; none is the main
    /// take.
    pub parent: Option<String>,
    overrides: Vec<(String, TakeValue)>,
    materials: Vec<(String, String)>,
    camera: Option<String>,
    settings: BTreeMap<String, ParamValue>,
    /// Among those [`Takes::each`] renders.
    pub marked: bool,
}

impl Take {
    pub fn new(name: impl Into<String>) -> Take {
        Take {
            name: name.into(),
            parent: None,
            overrides: Vec::new(),
            materials: Vec::new(),
            camera: None,
            settings: BTreeMap::new(),
            marked: true,
        }
    }

    /// Under `parent`: its overrides, camera, materials and settings hold
    /// here too, unless this take has its own.
    pub fn under(mut self, parent: impl Into<String>) -> Take {
        self.parent = Some(parent.into());
        self
    }

    /// `path` is `value` in this take.
    pub fn set(mut self, path: impl Into<String>, value: impl Into<ParamValue>) -> Take {
        self.put(path.into(), TakeValue::Value(value.into()));
        self
    }

    /// `path` follows `keys` in this take.
    pub fn animate(mut self, path: impl Into<String>, keys: Keys) -> Take {
        self.put(path.into(), TakeValue::Keys(keys));
        self
    }

    /// An override group: one property of several objects at once —
    /// `group(&["Floor", "Walls"], "visible", false)`.
    pub fn group(mut self, objects: &[&str], property: &str, value: impl Into<ParamValue>) -> Take {
        let value = value.into();
        for o in objects {
            self.put(format!("{o}.{property}"), TakeValue::Value(value));
        }
        self
    }

    /// These objects are not drawn in this take.
    pub fn hide(self, objects: &[&str]) -> Take {
        self.group(objects, "visible", false)
    }

    pub fn show(self, objects: &[&str]) -> Take {
        self.group(objects, "visible", true)
    }

    /// `object` is drawn with the material called `material` in this take.
    pub fn material(mut self, object: impl Into<String>, material: impl Into<String>) -> Take {
        let (object, material) = (object.into(), material.into());
        self.materials.retain(|(o, _)| *o != object);
        self.materials.push((object, material));
        self
    }

    /// Every one of `objects` with one material: a matte, a clay pass.
    pub fn materials(mut self, objects: &[&str], material: &str) -> Take {
        for o in objects {
            self = self.material(*o, material);
        }
        self
    }

    /// The camera this take is seen through, by name.
    pub fn camera(mut self, camera: impl Into<String>) -> Take {
        self.camera = Some(camera.into());
        self
    }

    /// A setting for whatever renders the take: `samples`, `width`, a flag.
    pub fn setting(mut self, name: impl Into<String>, value: impl Into<ParamValue>) -> Take {
        self.settings.insert(name.into(), value.into());
        self
    }

    /// Left out of [`Takes::each`].
    pub fn unmarked(mut self) -> Take {
        self.marked = false;
        self
    }

    fn put(&mut self, path: String, value: TakeValue) {
        match self.overrides.iter_mut().find(|(p, _)| *p == path) {
            Some(o) => o.1 = value,
            None => self.overrides.push((path, value)),
        }
    }

    /// This take's own overrides, in the order they were made.
    pub fn overrides(&self) -> impl Iterator<Item = (&str, &TakeValue)> {
        self.overrides.iter().map(|(p, v)| (p.as_str(), v))
    }

    /// No longer overrides `path`; whether it did.
    pub fn clear(&mut self, path: &str) -> bool {
        let before = self.overrides.len();
        self.overrides.retain(|(p, _)| p != path);
        self.overrides.len() < before
    }
}

/// What takes are switched on: properties by path, and — where there are
/// any — materials by the name of the object drawn with them.
pub trait TakeTarget: ParamTarget {
    /// The material `object` is drawn with.
    fn material_of(&mut self, object: &str) -> Result<Arc<Material>, String> {
        Err(format!(
            "{object:?}: there are no materials here to replace"
        ))
    }

    /// Draws `object` with `material`.
    fn replace_material(&mut self, object: &str, material: Arc<Material>) -> Result<(), String> {
        let _ = material;
        Err(format!(
            "{object:?}: there are no materials here to replace"
        ))
    }
}

fn material_slot<'a>(scene: &'a mut Scene, object: &str) -> Result<&'a mut Arc<Material>, String> {
    let root = scene.root;
    let id = SceneHost::new(&mut scene.arena)
        .find_node(&root, Some(object))
        .ok_or_else(|| format!("the scene has no object {object:?}"))?;
    match &mut scene.arena.nodes[id].kind {
        ObjectKind::Mesh(m) => Ok(&mut m.material),
        ObjectKind::SkinnedMesh(m) => Ok(&mut m.material),
        ObjectKind::InstancedMesh(m) => Ok(&mut m.material),
        ObjectKind::LineSegments(m) => Ok(&mut m.material),
        ObjectKind::Points(m) => Ok(&mut m.material),
        ObjectKind::Sprite(m) => Ok(&mut m.material),
        _ => Err(format!("{object:?} has no material")),
    }
}

impl TakeTarget for Scene {
    fn material_of(&mut self, object: &str) -> Result<Arc<Material>, String> {
        material_slot(self, object).map(|m| m.clone())
    }

    fn replace_material(&mut self, object: &str, material: Arc<Material>) -> Result<(), String> {
        *material_slot(self, object)? = material;
        Ok(())
    }
}

impl TakeTarget for crate::cameras::PerspectiveCamera {}
impl TakeTarget for crate::cameras::OrthographicCamera {}
impl TakeTarget for crate::geometry_nodes::GeometryNodesModifier {}

/// A take as [`Takes::each`] hands it over.
#[derive(Debug, Clone, PartialEq)]
pub struct TakeInfo {
    pub name: String,
    /// The take it is under; none is the main take.
    pub parent: Option<String>,
    pub camera: Option<String>,
    pub settings: BTreeMap<String, ParamValue>,
}

fn fill(pattern: &str, take: &str, parent: &str, camera: &str, frame: u32) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_. ".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    pattern
        .replace("$take", &clean(take))
        .replace("$parent", &clean(parent))
        .replace("$camera", &clean(camera))
        .replace("$frame", &format!("{frame:04}"))
}

impl TakeInfo {
    /// As [`Takes::file_name`], for this take.
    pub fn file_name(&self, pattern: &str, frame: u32) -> String {
        fill(
            pattern,
            &self.name,
            self.parent.as_deref().unwrap_or(MAIN),
            self.camera.as_deref().unwrap_or("camera"),
            frame,
        )
    }
}

/// A scene's takes, and which of them it is in.
#[derive(Debug, Clone)]
pub struct Takes {
    /// The first is the main take.
    takes: Vec<Take>,
    current: usize,
    library: HashMap<String, Arc<Material>>,
    /// What the current take wrote over, to be put back: paths in the
    /// order they were written.
    saved: Vec<(String, ParamValue)>,
    saved_materials: Vec<(String, Arc<Material>)>,
    /// The animated overrides of the current take.
    moving: Vec<(String, Keys)>,
    errors: Vec<ParamError>,
}

impl Default for Takes {
    fn default() -> Self {
        Self::new()
    }
}

impl Takes {
    /// Only the main take.
    pub fn new() -> Takes {
        Takes {
            takes: vec![Take::new(MAIN)],
            current: 0,
            library: HashMap::new(),
            saved: Vec::new(),
            saved_materials: Vec::new(),
            moving: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.takes.iter().position(|t| t.name == name)
    }

    fn known(&self, name: &str) -> Result<usize, ParamError> {
        self.index(name)
            .ok_or_else(|| error(name, "there is no such take"))
    }

    /// Adds a take. Its name must be new and its parent there already, so
    /// no take can come to be under itself.
    pub fn add(&mut self, take: Take) -> Result<&mut Self, ParamError> {
        if take.name.is_empty() {
            return Err(error("", "a take needs a name"));
        }
        if self.index(&take.name).is_some() {
            return Err(error(&take.name, "there is a take of that name already"));
        }
        if let Some(p) = &take.parent
            && self.index(p).is_none()
        {
            return Err(error(&take.name, format!("its parent {p:?} is not a take")));
        }
        self.takes.push(take);
        Ok(self)
    }

    /// Removes a take and every take under it. The main take stays, and so
    /// does the current one and what it is under: switch away first.
    pub fn remove(&mut self, name: &str) -> Result<(), ParamError> {
        let at = self.known(name)?;
        if at == 0 {
            return Err(error(name, "the main take cannot be removed"));
        }
        let under = |takes: &Takes, mut i: usize| loop {
            if i == at {
                return true;
            }
            match takes.parent_of(i) {
                Some(p) => i = p,
                None => return false,
            }
        };
        if under(self, self.current) {
            return Err(error(name, "the scene is in that take, or one under it"));
        }
        let current = self.takes[self.current].name.clone();
        let gone: Vec<bool> = (0..self.takes.len()).map(|i| under(self, i)).collect();
        let mut i = 0;
        self.takes.retain(|_| {
            i += 1;
            !gone[i - 1]
        });
        self.current = self.index(&current).expect("the current take was kept");
        Ok(())
    }

    fn parent_of(&self, i: usize) -> Option<usize> {
        let p = self.takes[i].parent.as_deref()?;
        self.index(p).filter(|p| *p != 0)
    }

    /// A take and the takes it is under, the outermost first.
    fn chain(&self, i: usize) -> Vec<usize> {
        let mut chain = vec![i];
        let mut at = i;
        while let Some(p) = self.parent_of(at) {
            // Parents are added before their children, but a loaded file
            // could say otherwise.
            if chain.contains(&p) {
                break;
            }
            chain.push(p);
            at = p;
        }
        chain.reverse();
        chain
    }

    pub fn get(&self, name: &str) -> Option<&Take> {
        self.index(name).map(|i| &self.takes[i])
    }

    /// A take to change. What it changes shows at the next
    /// [`switch`](Self::switch) to it.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Take> {
        self.index(name).map(|i| &mut self.takes[i])
    }

    /// Every take's name, the main take first, each after its parent.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.takes.iter().map(|t| t.name.as_str())
    }

    /// The takes directly under `name`.
    pub fn children(&self, name: &str) -> Vec<&str> {
        let main = name == MAIN;
        self.takes
            .iter()
            .skip(1)
            .filter(|t| match t.parent.as_deref() {
                Some(p) => p == name,
                None => main,
            })
            .map(|t| t.name.as_str())
            .collect()
    }

    /// The take the scene is in.
    pub fn current(&self) -> &str {
        &self.takes[self.current].name
    }

    /// A material takes may call for by `name`.
    pub fn add_material(&mut self, name: impl Into<String>, material: impl Into<Arc<Material>>) {
        self.library.insert(name.into(), material.into());
    }

    /// Everything a take overrides, its parents' overrides included, a
    /// take's own winning over those above it.
    pub fn resolved(&self, name: &str) -> Vec<(&str, &TakeValue)> {
        let mut out: Vec<(&str, &TakeValue)> = Vec::new();
        let Some(i) = self.index(name) else {
            return out;
        };
        for t in self.chain(i) {
            for (path, value) in &self.takes[t].overrides {
                match out.iter_mut().find(|(p, _)| *p == path) {
                    Some(o) => o.1 = value,
                    None => out.push((path, value)),
                }
            }
        }
        out
    }

    /// The materials a take replaces: object and material name.
    pub fn resolved_materials(&self, name: &str) -> Vec<(&str, &str)> {
        let mut out: Vec<(&str, &str)> = Vec::new();
        let Some(i) = self.index(name) else {
            return out;
        };
        for t in self.chain(i) {
            for (object, material) in &self.takes[t].materials {
                match out.iter_mut().find(|(o, _)| *o == object) {
                    Some(o) => o.1 = material,
                    None => out.push((object, material)),
                }
            }
        }
        out
    }

    /// The camera a take is seen through: its own, or the nearest
    /// parent's. None is whichever the scene is seen through anyway.
    pub fn camera(&self, name: &str) -> Option<&str> {
        let i = self.index(name)?;
        self.chain(i)
            .into_iter()
            .rev()
            .find_map(|t| self.takes[t].camera.as_deref())
    }

    /// A take's settings, its parents' included.
    pub fn settings(&self, name: &str) -> BTreeMap<String, ParamValue> {
        let mut out = BTreeMap::new();
        if let Some(i) = self.index(name) {
            for t in self.chain(i) {
                out.extend(self.takes[t].settings.iter().map(|(k, v)| (k.clone(), *v)));
            }
        }
        out
    }

    /// One setting of a take.
    pub fn setting(&self, name: &str, setting: &str) -> Option<ParamValue> {
        self.settings(name).get(setting).copied()
    }

    /// Puts the target into a take at `time`: what the take before changed
    /// goes back as it was, then this take's materials are put on and its
    /// overrides written.
    ///
    /// An override that cannot be written (no such object, a value of the
    /// wrong type, a material nobody added) is left out and the rest are
    /// made all the same; the first such failure is returned and
    /// [`errors`](Self::errors) lists them all. The target is in the take
    /// either way.
    pub fn switch<T: TakeTarget + ?Sized>(
        &mut self,
        name: &str,
        time: f64,
        target: &mut T,
    ) -> Result<(), ParamError> {
        let to = self.known(name)?;
        self.errors.clear();
        self.restore(target);
        self.current = to;
        // Materials first, so that an override of a material's property is
        // of the material the take puts on.
        let materials: Vec<(String, String)> = self
            .resolved_materials(name)
            .into_iter()
            .map(|(o, m)| (o.to_string(), m.to_string()))
            .collect();
        for (object, material) in materials {
            let put = (|| {
                let new = (self.library.get(&material))
                    .ok_or_else(|| format!("no material {material:?} was added"))?
                    .clone();
                let was = target.material_of(&object)?;
                target.replace_material(&object, new)?;
                Ok::<_, String>(was)
            })();
            match put {
                Ok(was) => self.saved_materials.push((object, was)),
                Err(m) => self.errors.push(error(&format!("{object}.material"), m)),
            }
        }
        let overrides: Vec<(String, TakeValue)> = self
            .resolved(name)
            .into_iter()
            .map(|(p, v)| (p.to_string(), v.clone()))
            .collect();
        for (path, value) in overrides {
            let written = (|| {
                let was = target.get_param(&path)?;
                let now = value.at(time).ok_or("its keys are empty")?;
                target.set_param(&path, now)?;
                Ok::<_, String>(was)
            })();
            match written {
                Ok(was) => {
                    self.saved.push((path.clone(), was));
                    if let TakeValue::Keys(k) = value {
                        self.moving.push((path, k));
                    }
                }
                Err(m) => self.errors.push(error(&path, m)),
            }
        }
        self.errors.first().map_or(Ok(()), |e| Err(e.clone()))
    }

    fn restore<T: TakeTarget + ?Sized>(&mut self, target: &mut T) {
        self.moving.clear();
        // Properties first: a material's were changed on the one the take
        // put on, which is still there.
        for (path, was) in std::mem::take(&mut self.saved).into_iter().rev() {
            if let Err(m) = target.set_param(&path, was) {
                self.errors.push(error(&path, m));
            }
        }
        for (object, was) in std::mem::take(&mut self.saved_materials).into_iter().rev() {
            if let Err(m) = target.replace_material(&object, was) {
                self.errors.push(error(&format!("{object}.material"), m));
            }
        }
    }

    /// Moves the current take's animated overrides to `time`; how many
    /// there are.
    pub fn update<T: TakeTarget + ?Sized>(
        &mut self,
        time: f64,
        target: &mut T,
    ) -> Result<usize, ParamError> {
        self.errors.clear();
        for (path, keys) in &self.moving {
            let r = match keys.sample(time) {
                Some(v) => target.set_param(path, v),
                None => Ok(()),
            };
            if let Err(m) = r {
                self.errors.push(error(path, m));
            }
        }
        self.errors
            .first()
            .map_or(Ok(self.moving.len()), |e| Err(e.clone()))
    }

    /// What failed in the last [`switch`](Self::switch) or
    /// [`update`](Self::update), each under its path.
    pub fn errors(&self) -> &[ParamError] {
        &self.errors
    }

    /// Forgets what the current take wrote over, so the target stays as it
    /// is and that becomes what the main take is: for a target loaded
    /// afresh, or to make a take's look the scene's own.
    pub fn keep(&mut self) {
        self.saved.clear();
        self.saved_materials.clear();
        self.moving.clear();
        self.current = 0;
    }

    /// Every marked take in turn — all of them rendered in one go. The
    /// target is put into each at `time` and `run` is given it, with the
    /// take's name, camera and settings; afterwards the target is back in
    /// the take it was in. The main take is among them when it is marked.
    ///
    /// A take that cannot be switched to in full, or a `run` that fails,
    /// stops the round there.
    pub fn each<T, E>(
        &mut self,
        time: f64,
        target: &mut T,
        mut run: impl FnMut(&TakeInfo, &mut T) -> Result<(), E>,
    ) -> Result<usize, E>
    where
        T: TakeTarget + ?Sized,
        E: From<ParamError>,
    {
        let back = self.current().to_string();
        let names: Vec<String> = (self.takes.iter())
            .filter(|t| t.marked)
            .map(|t| t.name.clone())
            .collect();
        let mut done = 0;
        let mut result = Ok(());
        for name in &names {
            result = self
                .switch(name, time, target)
                .map_err(E::from)
                .and_then(|()| {
                    let info = TakeInfo {
                        name: name.clone(),
                        parent: self.get(name).and_then(|t| t.parent.clone()),
                        camera: self.camera(name).map(str::to_string),
                        settings: self.settings(name),
                    };
                    run(&info, target)
                });
            if result.is_err() {
                break;
            }
            done += 1;
        }
        let returned = self.switch(&back, time, target).map_err(E::from);
        result.and(returned).map(|()| done)
    }

    /// A file name for one take's frame, from a pattern with tokens:
    /// `$take` (the take's name), `$parent`, `$camera`, and `$frame` (four
    /// digits) — `"out/$take/$camera_$frame.png"`. What a name may not
    /// hold in a file name becomes `_`.
    pub fn file_name(&self, pattern: &str, take: &str, frame: u32) -> String {
        let parent = (self.get(take))
            .and_then(|t| t.parent.as_deref())
            .unwrap_or(MAIN);
        fill(
            pattern,
            take,
            parent,
            self.camera(take).unwrap_or("camera"),
            frame,
        )
    }

    /// The takes as JSON: `{"takes": [...]}`, each with its `name`,
    /// `parent`, `overrides` (a `path` with a `value` or `keys`),
    /// `materials`, `camera`, `settings`, and `marked` when it is not. The
    /// materials themselves are not in it: add them again by name.
    pub fn to_json(&self) -> String {
        let list = self.takes.iter().skip(1).map(|t| {
            let mut v = Value::object([("name", Value::string(&*t.name))]);
            let o = v.as_object_mut().expect("made as an object");
            if let Some(p) = &t.parent {
                o.insert("parent".into(), Value::string(&**p));
            }
            if !t.marked {
                o.insert("marked".into(), Value::Bool(false));
            }
            if let Some(c) = &t.camera {
                o.insert("camera".into(), Value::string(&**c));
            }
            let overrides = t.overrides.iter().map(|(path, value)| {
                let mut v = Value::object([("path", Value::string(&**path))]);
                let o = v.as_object_mut().expect("made as an object");
                match value {
                    TakeValue::Value(x) => {
                        o.insert("value".into(), value_to_json(*x));
                    }
                    TakeValue::Keys(k) => {
                        let keys = k.keys().iter().map(|k| {
                            Value::object([
                                ("time", Value::Number(k.time)),
                                ("value", value_to_json(k.value)),
                                ("ease", ease_to_json(k.ease)),
                            ])
                        });
                        o.insert("keys".into(), Value::Array(keys.collect()));
                        for (side, how) in [("before", k.before), ("after", k.after)] {
                            if how != Extrapolate::Hold {
                                o.insert(side.into(), Value::string(format!("{how:?}")));
                            }
                        }
                    }
                }
                v
            });
            o.insert("overrides".into(), Value::Array(overrides.collect()));
            if !t.materials.is_empty() {
                let list = t.materials.iter().map(|(object, material)| {
                    Value::object([
                        ("object", Value::string(&**object)),
                        ("material", Value::string(&**material)),
                    ])
                });
                o.insert("materials".into(), Value::Array(list.collect()));
            }
            if !t.settings.is_empty() {
                o.insert(
                    "settings".into(),
                    Value::Object(
                        (t.settings.iter())
                            .map(|(k, v)| (k.clone(), value_to_json(*v)))
                            .collect(),
                    ),
                );
            }
            v
        });
        Value::object([("takes", Value::Array(list.collect()))]).to_json()
    }

    /// Reads what [`to_json`](Self::to_json) writes. The scene is taken to
    /// be in the main take.
    pub fn from_json(src: &str) -> Result<Takes, ParamError> {
        let v = json::parse(src).map_err(|e| error("json", e))?;
        let list = v
            .get("takes")
            .and_then(Value::as_array)
            .ok_or_else(|| error("json", "there is no list of \"takes\""))?;
        let mut out = Takes::new();
        for t in list {
            let text = |key: &str| t.get(key).and_then(Value::as_str);
            let name = text("name").ok_or_else(|| error("json", "a take has no name"))?;
            let mut take = Take::new(name);
            take.parent = text("parent").map(str::to_string);
            take.camera = text("camera").map(str::to_string);
            take.marked = t.get("marked").and_then(Value::as_bool).unwrap_or(true);
            for o in t
                .get("overrides")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let path = (o.get("path").and_then(Value::as_str))
                    .ok_or_else(|| error(name, "an override has no path"))?;
                let value = if let Some(v) = o.get("value") {
                    TakeValue::Value(value_from_json(v).map_err(|m| error(path, m))?)
                } else if let Some(list) = o.get("keys") {
                    TakeValue::Keys(keys_from_json(o, list).map_err(|m| error(path, m))?)
                } else {
                    return Err(error(path, "it has no value or keys"));
                };
                take.put(path.to_string(), value);
            }
            for m in t
                .get("materials")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let part = |key: &str| {
                    (m.get(key).and_then(Value::as_str))
                        .ok_or_else(|| error(name, "a material has no object or no material"))
                };
                take = take.material(part("object")?, part("material")?);
            }
            if let Some(settings) = t.get("settings").and_then(Value::as_object) {
                for (k, v) in settings {
                    take.settings
                        .insert(k.to_string(), value_from_json(v).map_err(|m| error(k, m))?);
                }
            }
            out.add(take)?;
        }
        Ok(out)
    }
}
