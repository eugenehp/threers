//! Behaviour in Rhai scripts, attached to entities, reloaded while the game runs.
//!
//! [`Rhai`](https://rhai.rs) is a small scripting language written in Rust: no
//! interpreter to install, and it runs wherever the game does, a browser
//! included. A script is an entity's behaviour; the game keeps the systems.
//!
//! ```
//! use threers_ecs::prelude::*;
//! use threers_ecs::script::{Script, Scripting};
//!
//! #[derive(Default)]
//! struct Health { hp: f32 }
//! impl Component for Health {}
//! threers_ecs::reflect!(Health { hp });
//!
//! let mut app = App::new();
//! app.plugin(Scripting);
//! app.world.register::<Health>();
//! let crate_ = app.world.spawn(Object3D::group());
//! app.world.insert(crate_, (Health { hp: 3.0 }, Script::new(r#"
//!     fn start() { this.speed = 2.0; }          // own fields persist
//!     fn update(dt) {
//!         this.position.x += this.speed * dt;  // the node's transform
//!         this.Health.hp -= dt;                // registered components
//!         if this.Health.hp <= 0.0 { despawn(me()); }
//!     }
//! "#)));
//! app.frame(0.5);
//! assert_eq!(app.world.get::<Health>(crate_).unwrap().hp, 2.5);
//! assert_eq!(app.world.node(crate_).unwrap().position.x, 1.0);
//! ```
//!
//! # What a script sees
//!
//! | In a script | Is |
//! |---|---|
//! | `fn start()` | run once, the first frame the script runs |
//! | `fn update(dt)` | run every frame, `dt` in seconds of game time |
//! | `this.position`, `this.rotation`, `this.scale` | the node's transform: `Vec3`s, rotation as Euler angles in radians |
//! | `this.name`, `this.visible` | the node's |
//! | `this.Health.hp` | a field of a [registered](crate::registry) component |
//! | `this.anything` | the script's own, kept between frames and across reloads |
//! | `vec3(x, y, z)`, `v.x`, `+ - *`, `v.length()`, `v.normalized()`, `a.dot(b)`, `a.cross(b)` | vectors |
//! | `me()` | this entity |
//! | `find("name")` | the first entity with that name, or `()` |
//! | `position_of(e)` | another entity's position |
//! | `key_down("Space")`, `key_pressed("KeyE")` | keys, by `KeyboardEvent.code` |
//! | `action("jump")`, `action_pressed("jump")`, `axis("steer")` | [`Input`] actions and axes |
//! | `time()` | seconds of game time |
//! | `spawn_prefab("prefab", position)` | a copy of a prefab named with [`World::script_prefab`] |
//! | `despawn(e)` | removes an entity |
//! | `send("name")` | a [`ScriptEvent`] for the game's systems |
//! | `print(x)` | to the log and the console |
//!
//! # When changes land
//!
//! Every script sees the frame as it began, and what scripts change is applied
//! after all of them have run, so the order entities happen to run in never
//! changes the result. Only fields a script changed are written back, so a
//! script that reads the position does not undo what physics did to it.
//!
//! # Mistakes
//!
//! A script that fails to compile, throws, or runs a million operations in one
//! call (a loop that never ends) stops, and says why in [`ScriptErrors`] and
//! the console; the game goes on. It runs again once its file changes. Scripts
//! from files (`Script::file`) are reloaded when the file changes, keeping
//! their own fields.

use crate::app::{App, Plugin, Time};
use crate::input::{Input, Key};
use crate::registry::{FieldValue, Prefab};
use crate::world::{Component, Entity, World};
use rhai::{Dynamic, Engine, Map, AST};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use threers::math::{Euler, Quaternion, Vector3};
use threers::Scene;

/// Operations one call may take before it is stopped.
pub const MAX_OPERATIONS: u64 = 1_000_000;

/// Adds scripting: [`Script`] components run each frame, and the console's
/// `script` command runs a line on the selected entity.
#[derive(Default)]
pub struct Scripting;

/// An entity's behaviour, as Rhai source or a file of it.
#[derive(Debug, Clone)]
pub struct Script {
    from: Source,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    Text(String),
    File(PathBuf),
}

impl Component for Script {}

impl Script {
    /// A script from its source.
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            from: Source::Text(source.into()),
        }
    }

    /// A script from a file, read when it first runs and again whenever the
    /// file changes. Native only: in a browser there are no files to watch.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self {
            from: Source::File(path.into()),
        }
    }
}

/// Sent by a script's `send("name")`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptEvent {
    /// What the script called it.
    pub name: String,
    /// The entity whose script sent it.
    pub from: Entity,
}

/// Scripts that have stopped, and why. Cleared of an entity once its script
/// runs again.
#[derive(Debug, Default)]
pub struct ScriptErrors(pub Vec<(Entity, String)>);

/// A three-component vector, as scripts see one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec3 {
    /// x.
    pub x: f64,
    /// y.
    pub y: f64,
    /// z.
    pub z: f64,
}

impl From<Vector3> for Vec3 {
    fn from(v: Vector3) -> Self {
        Self {
            x: f64::from(v.x),
            y: f64::from(v.y),
            z: f64::from(v.z),
        }
    }
}

impl From<Vec3> for Vector3 {
    fn from(v: Vec3) -> Self {
        Vector3::new(v.x as f32, v.y as f32, v.z as f32)
    }
}

/// What the script functions read and add to while scripts run.
#[derive(Default)]
struct Frame {
    scene: Option<Scene>,
    input: Option<Input>,
    time: f64,
    me: Option<Entity>,
    commands: Vec<Command>,
    printed: Vec<String>,
}

enum Command {
    Spawn(String, Vec3),
    Despawn(Entity),
    Send(String, Entity),
}

struct Compiled {
    ast: Option<AST>,
    /// When the file was read, to see it change.
    modified: Option<std::time::SystemTime>,
    /// Real seconds when the file was last looked at.
    checked: f64,
}

/// The scripting engine and what it has compiled, as a resource.
pub struct ScriptHost {
    engine: Engine,
    frame: Rc<RefCell<Frame>>,
    compiled: HashMap<Source, Compiled>,
    /// Each entity's `this`.
    state: HashMap<Entity, Map>,
    started: HashMap<Entity, Source>,
    stopped: HashMap<Entity, String>,
    prefabs: HashMap<String, Rc<Prefab>>,
    /// What scripts printed, oldest first, for the console and tests.
    pub printed: Vec<String>,
}

impl Plugin for Scripting {
    fn build(self, app: &mut App) {
        if app.world.get_resource::<ScriptHost>().is_some() {
            return;
        }
        app.world.insert_resource(ScriptHost::new());
        app.world.insert_resource(ScriptErrors::default());
        app.system(run_scripts);
        app.world.console_command(
            "script",
            "script <code>: run Rhai on the selected entity, as its `this`",
            |w, args| {
                let id = w
                    .get_resource::<crate::dev::DevState>()
                    .and_then(|s| s.selected)
                    .ok_or("select something first")?;
                run_line(w, id, &args.join(" "))
            },
        );
    }
}

impl World {
    /// Name a prefab for scripts' `spawn_prefab("name", position)`.
    pub fn script_prefab(&mut self, name: &str, prefab: Prefab) {
        if self.get_resource::<ScriptHost>().is_none() {
            self.insert_resource(ScriptHost::new());
        }
        self.resource_mut::<ScriptHost>()
            .prefabs
            .insert(name.to_owned(), Rc::new(prefab));
    }
}

impl Default for ScriptHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptHost {
    /// An engine with the game's functions in it.
    pub fn new() -> Self {
        let frame = Rc::new(RefCell::new(Frame::default()));
        let mut engine = Engine::new();
        engine.set_max_operations(MAX_OPERATIONS);
        engine.set_max_call_levels(64);
        register_vectors(&mut engine);
        register_game(&mut engine, &frame);
        Self {
            engine,
            frame,
            compiled: HashMap::new(),
            state: HashMap::new(),
            started: HashMap::new(),
            stopped: HashMap::new(),
            prefabs: HashMap::new(),
            printed: Vec::new(),
        }
    }

    /// Compiles source as Rhai, for tools that check scripts before running
    /// them.
    ///
    /// # Errors
    ///
    /// Rhai's message, with the line and column.
    pub fn check(&self, source: &str) -> Result<(), String> {
        self.engine
            .compile(source)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The compiled script, recompiling a file that has changed. `None`, and
    /// the reason in `error`, if it does not compile or cannot be read.
    fn compiled(&mut self, from: &Source, now: f64) -> (Option<AST>, Option<String>, bool) {
        let fresh = !self.compiled.contains_key(from);
        let entry = self.compiled.entry(from.clone()).or_insert(Compiled {
            ast: None,
            modified: None,
            checked: f64::NEG_INFINITY,
        });
        let mut changed = fresh;
        let mut error = None;
        match from {
            Source::Text(text) if fresh => match self.engine.compile(text) {
                Ok(ast) => entry.ast = Some(ast),
                Err(e) => error = Some(format!("does not compile: {e}")),
            },
            Source::Text(_) => {}
            Source::File(path) if now - entry.checked >= 0.25 => {
                entry.checked = now;
                let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
                if fresh || modified != entry.modified {
                    entry.modified = modified;
                    changed = true;
                    match std::fs::read_to_string(path) {
                        Ok(text) => match self.engine.compile(&text) {
                            Ok(ast) => entry.ast = Some(ast),
                            Err(e) => {
                                entry.ast = None;
                                error = Some(format!("{}: {e}", path.display()));
                            }
                        },
                        Err(e) => {
                            entry.ast = None;
                            error = Some(format!("{}: {e}", path.display()));
                        }
                    }
                }
            }
            Source::File(_) => {}
        }
        (entry.ast.clone(), error, changed)
    }
}

fn register_vectors(engine: &mut Engine) {
    engine
        .register_type_with_name::<Vec3>("Vec3")
        .register_fn("vec3", |x: f64, y: f64, z: f64| Vec3 { x, y, z })
        .register_get_set("x", |v: &mut Vec3| v.x, |v: &mut Vec3, x: f64| v.x = x)
        .register_get_set("y", |v: &mut Vec3| v.y, |v: &mut Vec3, y: f64| v.y = y)
        .register_get_set("z", |v: &mut Vec3| v.z, |v: &mut Vec3, z: f64| v.z = z)
        .register_fn("+", |a: Vec3, b: Vec3| Vec3 {
            x: a.x + b.x,
            y: a.y + b.y,
            z: a.z + b.z,
        })
        .register_fn("-", |a: Vec3, b: Vec3| Vec3 {
            x: a.x - b.x,
            y: a.y - b.y,
            z: a.z - b.z,
        })
        .register_fn("-", |a: Vec3| Vec3 {
            x: -a.x,
            y: -a.y,
            z: -a.z,
        })
        .register_fn("*", |a: Vec3, s: f64| Vec3 {
            x: a.x * s,
            y: a.y * s,
            z: a.z * s,
        })
        .register_fn("*", |s: f64, a: Vec3| Vec3 {
            x: a.x * s,
            y: a.y * s,
            z: a.z * s,
        })
        .register_fn("==", |a: Vec3, b: Vec3| a == b)
        .register_fn("dot", |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z)
        .register_fn("cross", |a: Vec3, b: Vec3| Vec3 {
            x: a.y * b.z - a.z * b.y,
            y: a.z * b.x - a.x * b.z,
            z: a.x * b.y - a.y * b.x,
        })
        .register_fn("length", |a: Vec3| {
            (a.x * a.x + a.y * a.y + a.z * a.z).sqrt()
        })
        .register_fn("normalized", |a: Vec3| {
            let n = (a.x * a.x + a.y * a.y + a.z * a.z).sqrt();
            if n > 0.0 {
                Vec3 {
                    x: a.x / n,
                    y: a.y / n,
                    z: a.z / n,
                }
            } else {
                a
            }
        })
        .register_fn("to_string", |a: &mut Vec3| {
            format!("({}, {}, {})", a.x, a.y, a.z)
        })
        .register_fn("to_debug", |a: &mut Vec3| {
            format!("vec3({}, {}, {})", a.x, a.y, a.z)
        });
    engine.register_type_with_name::<Entity>("Entity");
}

fn register_game(engine: &mut Engine, frame: &Rc<RefCell<Frame>>) {
    let f = frame.clone();
    engine.register_fn("me", move || -> Dynamic {
        f.borrow().me.map_or(Dynamic::UNIT, Dynamic::from)
    });
    let f = frame.clone();
    engine.register_fn("time", move || f.borrow().time);
    let f = frame.clone();
    engine.register_fn("find", move |name: &str| -> Dynamic {
        let frame = f.borrow();
        let found = frame.scene.as_ref().and_then(|scene| {
            scene
                .arena
                .nodes
                .iter()
                .find(|(_, n)| n.name == name)
                .map(|(id, _)| id)
        });
        found.map_or(Dynamic::UNIT, Dynamic::from)
    });
    let f = frame.clone();
    engine.register_fn("position_of", move |id: Entity| -> Dynamic {
        let frame = f.borrow();
        let at = frame
            .scene
            .as_ref()
            .and_then(|s| s.get(id))
            .map(|n| n.position);
        at.map_or(Dynamic::UNIT, |p| Dynamic::from(Vec3::from(p)))
    });
    let input = |f: &Rc<RefCell<Frame>>, test: fn(&Input, &str) -> bool| {
        let f = f.clone();
        move |name: &str| f.borrow().input.as_ref().is_some_and(|i| test(i, name))
    };
    engine.register_fn(
        "key_down",
        input(frame, |i, code| {
            Key::from_code(code).is_some_and(|k| i.is_down(k))
        }),
    );
    engine.register_fn(
        "key_pressed",
        input(frame, |i, code| {
            Key::from_code(code).is_some_and(|k| i.was_pressed(k))
        }),
    );
    engine.register_fn("action", input(frame, |i, a| i.pressed(a)));
    engine.register_fn("action_pressed", input(frame, |i, a| i.just_pressed(a)));
    let f = frame.clone();
    engine.register_fn("axis", move |name: &str| {
        f.borrow()
            .input
            .as_ref()
            .map_or(0.0, |i| f64::from(i.axis(name)))
    });
    let f = frame.clone();
    engine.register_fn("spawn_prefab", move |prefab: &str, at: Vec3| {
        f.borrow_mut()
            .commands
            .push(Command::Spawn(prefab.to_owned(), at));
    });
    let f = frame.clone();
    engine.register_fn("despawn", move |id: Entity| {
        f.borrow_mut().commands.push(Command::Despawn(id));
    });
    let f = frame.clone();
    engine.register_fn("send", move |name: &str| {
        let mut frame = f.borrow_mut();
        if let Some(me) = frame.me {
            frame.commands.push(Command::Send(name.to_owned(), me));
        }
    });
    let f = frame.clone();
    engine.on_print(move |text| f.borrow_mut().printed.push(text.to_owned()));
}

fn to_dynamic(value: &FieldValue) -> Dynamic {
    match value {
        FieldValue::Bool(b) => Dynamic::from(*b),
        FieldValue::Number(n) => Dynamic::from(*n),
        FieldValue::Text(t) => Dynamic::from(t.clone()),
        FieldValue::Vector([x, y, z]) => Dynamic::from(Vec3::from(Vector3::new(*x, *y, *z))),
        FieldValue::Entity(id) => id.map_or(Dynamic::UNIT, Dynamic::from),
    }
}

fn from_dynamic(value: &Dynamic) -> Option<FieldValue> {
    if let Some(n) = value.clone().try_cast::<f64>() {
        return Some(FieldValue::Number(n));
    }
    if let Some(n) = value.clone().try_cast::<i64>() {
        return Some(FieldValue::Number(n as f64));
    }
    if let Some(b) = value.clone().try_cast::<bool>() {
        return Some(FieldValue::Bool(b));
    }
    if let Some(v) = value.clone().try_cast::<Vec3>() {
        let v = Vector3::from(v);
        return Some(FieldValue::Vector([v.x, v.y, v.z]));
    }
    if let Some(id) = value.clone().try_cast::<Entity>() {
        return Some(FieldValue::Entity(Some(id)));
    }
    if value.is_unit() {
        return Some(FieldValue::Entity(None));
    }
    value.clone().into_string().ok().map(FieldValue::Text)
}

/// What `this` is given from the world: each value, to see later which the
/// script changed.
type Given = Vec<(String, Option<String>, Dynamic)>;

fn same(a: &Dynamic, b: &Dynamic) -> bool {
    match (from_dynamic(a), from_dynamic(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// Puts the world's view of `id` into `this`, and returns what it put.
fn fill(w: &World, id: Entity, this: &mut Map) -> Given {
    let mut given = Given::new();
    if let Some(node) = w.scene.get(id) {
        let e = Euler::from_quaternion(node.quaternion, Default::default());
        let rotation = Vec3 {
            x: f64::from(e.x),
            y: f64::from(e.y),
            z: f64::from(e.z),
        };
        for (key, value) in [
            ("position", Dynamic::from(Vec3::from(node.position))),
            ("rotation", Dynamic::from(rotation)),
            ("scale", Dynamic::from(Vec3::from(node.scale))),
            ("name", Dynamic::from(node.name.clone())),
            ("visible", Dynamic::from(node.visible)),
        ] {
            this.insert(key.into(), value.clone());
            given.push((key.to_owned(), None, value));
        }
    }
    for (component, fields) in w.inspect(id) {
        let mut map = Map::new();
        for (field, value) in fields {
            let value = to_dynamic(&value);
            map.insert(field.into(), value.clone());
            given.push((component.to_owned(), Some(field.to_owned()), value));
        }
        this.insert(component.into(), Dynamic::from_map(map));
    }
    given
}

/// Writes back what the script changed.
fn apply(w: &mut World, id: Entity, this: &Map, given: &Given) {
    for (key, field, before) in given {
        let now = match field {
            None => this.get(key.as_str()).cloned(),
            Some(field) => this.get(key.as_str()).and_then(|m| {
                m.read_lock::<Map>()
                    .and_then(|m| m.get(field.as_str()).cloned())
            }),
        };
        let Some(now) = now else { continue };
        if same(&now, before) {
            continue;
        }
        match field {
            Some(field) => {
                if let Some(value) = from_dynamic(&now) {
                    w.set_field(id, key, field, &value);
                }
            }
            None => {
                let Some(node) = w.node_mut(id) else { continue };
                match (key.as_str(), now.clone().try_cast::<Vec3>()) {
                    ("position", Some(v)) => node.position = v.into(),
                    ("scale", Some(v)) => node.scale = v.into(),
                    ("rotation", Some(v)) => {
                        node.quaternion =
                            Quaternion::from_euler_xyz(v.x as f32, v.y as f32, v.z as f32);
                    }
                    ("name", _) => {
                        if let Ok(name) = now.into_string() {
                            node.name = name;
                        }
                    }
                    ("visible", _) => {
                        if let Ok(on) = now.as_bool() {
                            node.visible = on;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Runs one function of a script with `this` bound.
fn call(
    host: &mut ScriptHost,
    ast: &AST,
    this: &mut Map,
    name: &str,
    args: Vec<Dynamic>,
) -> Result<(), String> {
    let has = ast
        .iter_functions()
        .any(|f| f.name == name && f.params.len() == args.len());
    if !has {
        return Ok(());
    }
    let mut bound = Dynamic::from_map(std::mem::take(this));
    let mut scope = rhai::Scope::new();
    let options = rhai::CallFnOptions::new()
        .eval_ast(false)
        .bind_this_ptr(&mut bound);
    let outcome = host
        .engine
        .call_fn_with_options::<Dynamic>(options, &mut scope, ast, name, args)
        .map(|_| ())
        .map_err(|e| format!("{name}: {e}"));
    *this = bound.try_cast::<Map>().unwrap_or_default();
    outcome
}

/// Runs every [`Script`]. Added by [`Scripting`].
pub fn run_scripts(w: &mut World) {
    let time = *w.resource::<Time>();
    let mut scripted: Vec<(Entity, Script)> = w
        .iter::<(Entity, &Script)>()
        .map(|(id, s)| (id, s.clone()))
        .collect();
    scripted.sort_by_key(|(id, _)| *id);
    let Some(mut host) = w.remove_resource::<ScriptHost>() else {
        return;
    };
    let live: std::collections::HashSet<Entity> = scripted.iter().map(|(id, _)| *id).collect();
    host.state.retain(|id, _| live.contains(id));
    host.started.retain(|id, _| live.contains(id));
    host.stopped.retain(|id, _| live.contains(id));

    // Each script's world, then the scene and input lent to the functions.
    let mut runs = Vec::new();
    for (id, script) in scripted {
        let (ast, error, changed) = host.compiled(&script.from, time.real_elapsed);
        if changed {
            host.stopped.remove(&id);
        }
        if let Some(error) = error {
            host.stopped.insert(id, error);
        }
        if host.stopped.contains_key(&id) {
            continue;
        }
        let Some(ast) = ast else { continue };
        let mut this = host.state.remove(&id).unwrap_or_default();
        let given = fill(w, id, &mut this);
        let start = host.started.get(&id) != Some(&script.from);
        runs.push((id, script.from, ast, this, given, start));
    }
    {
        let mut frame = host.frame.borrow_mut();
        frame.scene = Some(std::mem::replace(&mut w.scene, Scene::new()));
        frame.input = w.remove_resource::<Input>();
        frame.time = time.elapsed;
    }
    let mut done = Vec::new();
    for (id, from, ast, mut this, given, start) in runs {
        host.frame.borrow_mut().me = Some(id);
        let mut outcome = Ok(());
        if start {
            outcome = call(&mut host, &ast, &mut this, "start", vec![]);
            host.started.insert(id, from);
        }
        if outcome.is_ok() {
            let dt = Dynamic::from(f64::from(time.delta));
            outcome = call(&mut host, &ast, &mut this, "update", vec![dt]);
        }
        if let Err(e) = outcome {
            host.stopped.insert(id, e);
        }
        done.push((id, this, given));
    }
    let (commands, printed) = {
        let mut frame = host.frame.borrow_mut();
        if let Some(scene) = frame.scene.take() {
            w.scene = scene;
        }
        if let Some(input) = frame.input.take() {
            w.insert_resource(input);
        }
        frame.me = None;
        (
            std::mem::take(&mut frame.commands),
            std::mem::take(&mut frame.printed),
        )
    };
    for (id, this, given) in done {
        apply(w, id, &this, &given);
        host.state.insert(id, this);
    }
    for command in commands {
        match command {
            Command::Spawn(name, at) => {
                if let Some(prefab) = host.prefabs.get(&name).cloned() {
                    let copy = w.spawn_prefab(&prefab);
                    if let Some(node) = w.node_mut(copy) {
                        node.position = at.into();
                    }
                } else {
                    host.printed
                        .push(format!("spawn_prefab: no prefab named {name:?}"));
                }
            }
            Command::Despawn(id) => {
                w.despawn(id);
            }
            Command::Send(name, from) => w.send(ScriptEvent { name, from }),
        }
    }
    host.printed.extend(printed);
    let excess = host.printed.len().saturating_sub(200);
    host.printed.drain(..excess);
    let errors: Vec<(Entity, String)> = {
        let mut all: Vec<_> = host
            .stopped
            .iter()
            .map(|(id, e)| (*id, e.clone()))
            .collect();
        all.sort_by_key(|(id, _)| *id);
        all
    };
    w.insert_resource(host);
    if let Some(list) = w.get_resource_mut::<ScriptErrors>() {
        list.0 = errors;
    } else {
        w.insert_resource(ScriptErrors(errors));
    }
}

/// Runs a line of Rhai on an entity, as its `this`, now: what the console's
/// `script` command does. Returns what the line printed, or its value.
///
/// # Errors
///
/// Rhai's message.
pub fn run_line(w: &mut World, id: Entity, line: &str) -> Result<String, String> {
    let mut host = w
        .remove_resource::<ScriptHost>()
        .ok_or("scripting is not on: add the Scripting plugin")?;
    let source = format!("fn __line() {{ {line} }}");
    let outcome = (|| {
        let ast = host.engine.compile(&source).map_err(|e| e.to_string())?;
        let mut this = host.state.remove(&id).unwrap_or_default();
        let given = fill(w, id, &mut this);
        {
            let mut frame = host.frame.borrow_mut();
            frame.scene = Some(std::mem::replace(&mut w.scene, Scene::new()));
            frame.input = w.remove_resource::<Input>();
            frame.me = Some(id);
        }
        let mut bound = Dynamic::from_map(std::mem::take(&mut this));
        let options = rhai::CallFnOptions::new()
            .eval_ast(false)
            .bind_this_ptr(&mut bound);
        let value = host.engine.call_fn_with_options::<Dynamic>(
            options,
            &mut rhai::Scope::new(),
            &ast,
            "__line",
            (),
        );
        let printed = {
            let mut frame = host.frame.borrow_mut();
            if let Some(scene) = frame.scene.take() {
                w.scene = scene;
            }
            if let Some(input) = frame.input.take() {
                w.insert_resource(input);
            }
            frame.me = None;
            frame.commands.clear();
            std::mem::take(&mut frame.printed)
        };
        let value = value.map_err(|e| e.to_string())?;
        let this = bound.try_cast::<Map>().unwrap_or_default();
        apply(w, id, &this, &given);
        host.state.insert(id, this);
        Ok(if printed.is_empty() {
            if value.is_unit() {
                String::new()
            } else {
                value.to_string()
            }
        } else {
            printed.join("\n")
        })
    })();
    w.insert_resource(host);
    outcome
}
