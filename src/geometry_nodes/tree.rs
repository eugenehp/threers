//! A node tree: nodes by Blender's names, wired socket to socket, evaluated
//! from its output back — and the same tree as JSON, so one can be saved,
//! loaded, or built by an editor.
//!
//! ```
//! use threers::geometry_nodes::NodeTree;
//! let tree = NodeTree::from_json(r#"{
//!   "nodes": [
//!     {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 4, "Size Y": 4, "Vertices X": 8, "Vertices Y": 8}},
//!     {"id": "pts", "type": "DistributePointsOnFaces", "inputs": {"Mesh": {"node": "grid"}, "Density": 6}},
//!     {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.1, 0.1, 0.1]}},
//!     {"id": "inst", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "pts"}, "Instance": {"node": "cube"}}}
//!   ],
//!   "output": {"node": "inst"}
//! }"#).unwrap();
//! let geometry = tree.evaluate().unwrap();
//! assert!(geometry.instances.unwrap().len() > 30);
//! ```

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::curve_types::{CurveType, HandleSide, HandleType};
use super::deform::{Axis, FalloffShape};
use super::field::{Binary, Compare, Field, RandomKind, Unary};
use super::fields_more::CurveSampleOutput;
use super::geometry::{Domain, Geometry, Instances, Value};
use super::mograph::{Change, ClonerMode};
use super::nodes;
use super::sample::{AccumulateMode, ProximityOutput, ProximityTarget, RaycastOutput};
use super::texture::{InputKind, RotateMode, TextureKind, TextureOutput};
use crate::loaders::json;
use crate::loaders::typeface::Font;
use crate::math::{Matrix4, Vector3};

mod cache;
mod layers;
mod parity;
mod solvers;

pub use cache::{EvalCache, NodeStats};

/// What flows along a link: geometry, or a field (a constant is a field
/// that is the same everywhere).
#[derive(Debug, Clone)]
pub enum Socket {
    /// Boxed: a geometry set is several hundred bytes and the other
    /// sockets a few dozen.
    Geometry(Box<Geometry>),
    Field(Field),
    /// An image (texture graphs): a square tile, linear RGBA.
    Image(Arc<crate::compositing::Plate>),
    /// Values in branches, as Grasshopper's (see [`super::data_tree`]).
    Data(Arc<super::data_tree::DataTree>),
}

/// What feeds a node's input.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A fixed value.
    Value(Value),
    /// A choice by name: a domain, an operation, a data type.
    Name(String),
    /// Another node's output socket (`None`: its first).
    Link {
        node: String,
        socket: Option<String>,
    },
    /// Several links (or group inputs), for Join Geometry.
    Links(Vec<Input>),
    /// One of the tree's own inputs.
    Group(String),
    /// A list of number rows: a Color Ramp's stops (`[position, r, g, b,
    /// a]`), a Float Curve's points (`[x, y]`).
    List(Vec<Vec<f32>>),
}

/// One node: its type by Blender's name (`"MeshGrid"`, `"SetPosition"` …),
/// and what each of its inputs is set to or linked from. Inputs left out
/// take Blender's defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub inputs: BTreeMap<String, Input>,
}

/// A geometry node tree: its nodes, the socket that is its result, and
/// values for its group inputs.
///
/// A tree can carry node groups — trees of their own, called by a `Group`
/// node (`"Group": name`, the other inputs becoming the group's) or run
/// over and over by a `Repeat` zone. A group reads what it is given with
/// `{"group": name}` and gives its named `outputs`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeTree {
    pub nodes: Vec<Node>,
    pub output: Option<(String, Option<String>)>,
    /// Defaults for the group inputs, used where a caller gives none.
    pub group_inputs: BTreeMap<String, Value>,
    /// A group's outputs, in order: its name for each and the socket it
    /// is. Without any, `output` is the one output, "Geometry".
    pub outputs: Vec<(String, (String, Option<String>))>,
    /// Node groups, by name, that `Group` and `Repeat` nodes call — here
    /// and in the groups themselves.
    pub groups: BTreeMap<String, NodeTree>,
    /// Fonts by name for String to Curves (three.js typeface fonts): in
    /// JSON, `"fonts": {name: typeface}`; in Rust, [`add_font`](Self::add_font).
    pub fonts: BTreeMap<String, Arc<Font>>,
    /// Bake nodes' frozen results, by node id: a baked node gives this and
    /// the nodes before it do not run. Made by [`bake`](Self::bake); kept
    /// as bytes or files with [`bake_bytes`](Self::bake_bytes) and
    /// [`save_bakes`](Self::save_bakes). Not part of the JSON.
    pub bakes: BTreeMap<String, Arc<Geometry>>,
    /// Material names, by the index faces carry in `material_index`: what
    /// Set Material and Material Selection name. In JSON, `"materials":
    /// [name, ...]`.
    pub materials: Vec<String>,
    /// The scene's other objects, by name, for Object Info. Filled by
    /// [`GeometryNodesModifier`](super::modifier::GeometryNodesModifier)
    /// from the scene each time it applies the tree; not part of the JSON.
    pub objects: BTreeMap<String, SceneObject>,
    /// The scene's collections — a group object's children — by name, for
    /// Collection Info; filled and kept as `objects` is.
    pub collections: BTreeMap<String, Vec<SceneObject>>,
}

/// Another object of the scene as Object Info and Collection Info read it.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneObject {
    pub name: String,
    /// Its geometry in its own space.
    pub geometry: Geometry,
    /// Its place in the world.
    pub world: Matrix4,
    /// Its place relative to the object the tree is applied to.
    pub relative: Matrix4,
}

/// How deep groups may call groups.
const MAX_GROUP_DEPTH: usize = 16;
/// How many times a Repeat zone may run, and how many passes a smoothing,
/// erosion or relaxation may make.
const MAX_ITERATIONS: i32 = 10_000;
/// The most elements a node may make from its inputs: points, faces,
/// clones, samples. Past it the inputs are refused, not allocated — a
/// million-by-million grid would end a browser tab.
pub const MAX_COUNT: u64 = 1 << 25;

/// Refuses `n` elements of `what` past [`MAX_COUNT`].
fn within(n: f64, what: &str) -> Result<(), String> {
    if n > MAX_COUNT as f64 {
        return Err(format!("{n} {what}: at most {MAX_COUNT}"));
    }
    Ok(())
}

/// The curve points in `g`, its instances' included.
fn curve_points(g: &Geometry) -> f64 {
    let own = g.curves.as_ref().map_or(0, |c| c.positions.len()) as f64;
    own + g.instances.as_ref().map_or(0.0, |i| {
        i.references.iter().map(|r| curve_points(r)).sum::<f64>()
    })
}

/// The faces `levels` of subdivision would make of `g`'s meshes, its
/// instances' included: each level quadruples them.
fn subdivided(g: &Geometry, levels: u32) -> Result<(), String> {
    fn faces(g: &Geometry) -> f64 {
        let own = g.mesh.as_ref().map_or(0, |m| m.faces_len()) as f64;
        let inst = g
            .instances
            .as_ref()
            .map_or(0.0, |i| i.references.iter().map(|r| faces(r)).sum::<f64>());
        own + inst
    }
    within(
        faces(g) * 4f64.powi(levels.min(64) as i32),
        "faces after subdivision",
    )
}

/// One evaluation of a tree: the groups it can call and the sockets its
/// group inputs were given.
struct Eval<'a> {
    tree: &'a NodeTree,
    groups: &'a BTreeMap<String, NodeTree>,
    given: &'a BTreeMap<String, Socket>,
    depth: usize,
    /// Simulation zones' state, when the tree is run by a [`Simulator`].
    sim: Option<&'a SimStore>,
    /// The outermost tree: its fonts for String to Curves, its scene
    /// objects for Object and Collection Info, its material names.
    root: &'a NodeTree,
    /// The group nodes this evaluation is inside, `a/b/`, so a simulation
    /// zone in a group called twice keeps two states.
    path: String,
    /// Where the outermost evaluation records each node's cost and the
    /// node that failed ([`EvalCache`]); `None` inside groups.
    report: Option<&'a std::cell::RefCell<cache::Report>>,
}

/// Simulation zones' state between frames, by zone path.
#[derive(Default)]
struct SimStore {
    states: std::cell::RefCell<HashMap<String, BTreeMap<String, Socket>>>,
    /// This frame's time step, number, and the time it starts at, while
    /// stepping.
    step: Option<(f32, i32, f32)>,
    /// Zones already stepped this frame (a zone in a Repeat zone steps
    /// once).
    stepped: std::cell::RefCell<std::collections::HashSet<String>>,
}

/// A tree run frame by frame: its Simulation zones carry their state from
/// one [`step`](Self::step) to the next, as Blender's do along the
/// timeline. Without a simulator a tree shows each zone's start.
pub struct Simulator {
    tree: NodeTree,
    store: SimStore,
    frame: i32,
    /// Seconds stepped since the start.
    time: f32,
}

impl Simulator {
    /// One frame `dt` seconds on: every Simulation zone's body run once on
    /// its state (its start, the first time), and the tree's result.
    pub fn step(&mut self, dt: f32) -> Result<Geometry, String> {
        self.frame += 1;
        self.store.step = Some((dt, self.frame, self.time));
        self.store.stepped.borrow_mut().clear();
        let out = self.tree.evaluate_in(&[], Some(&self.store));
        self.store.step = None;
        self.time += dt;
        out
    }

    /// The result at the current frame, without stepping.
    pub fn current(&self) -> Result<Geometry, String> {
        self.tree.evaluate_in(&[], Some(&self.store))
    }

    /// Back to the start: every zone's state dropped.
    pub fn reset(&mut self) {
        self.store.states.borrow_mut().clear();
        self.frame = 0;
        self.time = 0.0;
    }

    /// Frames stepped since the start.
    pub fn frame(&self) -> i32 {
        self.frame
    }
}

/// How many elements a For Each zone may run on.
const MAX_ELEMENTS: usize = 10_000;

impl NodeTree {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a node; its id for linking.
    pub fn add(&mut self, id: &str, kind: &str, inputs: &[(&str, Input)]) -> String {
        self.nodes.push(Node {
            id: id.into(),
            kind: kind.into(),
            inputs: inputs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        });
        id.into()
    }

    /// Bake node `id`: its input evaluated now and kept, so later
    /// evaluations take it as it is and skip the nodes before it.
    pub fn bake(&mut self, id: &str) -> Result<(), String> {
        let node = self.node(id)?;
        if node.kind != "Bake" {
            return Err(format!("{id} is a {} node, not a Bake node", node.kind));
        }
        self.bakes.remove(id);
        let mut probe = self.clone();
        probe.output = Some((id.into(), None));
        let g = probe.evaluate()?;
        self.bakes.insert(id.into(), Arc::new(g));
        Ok(())
    }

    /// Every Bake node baked.
    pub fn bake_all(&mut self) -> Result<(), String> {
        let ids: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| n.kind == "Bake")
            .map(|n| n.id.clone())
            .collect();
        for id in ids {
            self.bake(&id)?;
        }
        Ok(())
    }

    /// A bake dropped: the node evaluates its input again.
    pub fn clear_bake(&mut self, id: &str) {
        self.bakes.remove(id);
    }

    /// A bake as bytes ([`super::bake::encode`]).
    pub fn bake_bytes(&self, id: &str) -> Option<Vec<u8>> {
        self.bakes.get(id).map(|g| super::bake::encode(g))
    }

    /// A bake from bytes made by [`bake_bytes`](Self::bake_bytes).
    pub fn load_bake_bytes(&mut self, id: &str, bytes: &[u8]) -> Result<(), String> {
        self.bakes
            .insert(id.into(), Arc::new(super::bake::decode(bytes)?));
        Ok(())
    }

    /// Every bake written to `dir` as `<id>.gnbake`.
    pub fn save_bakes(&self, dir: &std::path::Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        for (id, g) in &self.bakes {
            std::fs::write(dir.join(format!("{id}.gnbake")), super::bake::encode(g))
                .map_err(|e| format!("{id}: {e}"))?;
        }
        Ok(())
    }

    /// The bakes in `dir` (written by [`save_bakes`](Self::save_bakes))
    /// for this tree's Bake nodes; ones with no file are left unbaked.
    pub fn load_bakes(&mut self, dir: &std::path::Path) -> Result<(), String> {
        let ids: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| n.kind == "Bake")
            .map(|n| n.id.clone())
            .collect();
        for id in ids {
            let path = dir.join(format!("{id}.gnbake"));
            if path.exists() {
                let bytes = std::fs::read(&path).map_err(|e| format!("{id}: {e}"))?;
                self.load_bake_bytes(&id, &bytes)
                    .map_err(|e| format!("{id}: {e}"))?;
            }
        }
        Ok(())
    }

    /// A font String to Curves can name.
    pub fn add_font(&mut self, name: &str, font: Font) {
        self.fonts.insert(name.into(), Arc::new(font));
    }

    pub fn set_output(&mut self, node: &str, socket: Option<&str>) {
        self.output = Some((node.into(), socket.map(String::from)));
    }

    /// The tree's result.
    pub fn evaluate(&self) -> Result<Geometry, String> {
        self.evaluate_with(&[])
    }

    /// The tree's result, with each `(id, geometry)` standing in as a node
    /// of that id whose output is the geometry — as Blender's Object Info
    /// brings another object's geometry into a tree. Links to the id read
    /// it.
    pub fn evaluate_with(&self, geometry: &[(String, Geometry)]) -> Result<Geometry, String> {
        self.evaluate_in(geometry, None)
    }

    /// A [`Simulator`] running this tree frame by frame.
    pub fn simulator(&self) -> Simulator {
        Simulator {
            tree: self.clone(),
            store: SimStore::default(),
            frame: 0,
            time: 0.0,
        }
    }

    fn evaluate_in(
        &self,
        geometry: &[(String, Geometry)],
        sim: Option<&SimStore>,
    ) -> Result<Geometry, String> {
        let (node, socket) = self.output.clone().ok_or("the tree has no output")?;
        let mut cache = HashMap::new();
        for (id, g) in &self.bakes {
            cache.insert(
                id.clone(),
                vec![(
                    "Geometry".to_string(),
                    Socket::Geometry(Box::new((**g).clone())),
                )],
            );
        }
        for (id, g) in geometry {
            cache.insert(
                id.clone(),
                vec![(
                    "Geometry".to_string(),
                    Socket::Geometry(Box::new(g.clone())),
                )],
            );
        }
        let given = BTreeMap::new();
        let eval = Eval {
            tree: self,
            groups: &self.groups,
            given: &given,
            depth: 0,
            sim,
            root: self,
            path: String::new(),
            report: None,
        };
        geometry_of(eval.socket(&node, socket.as_deref(), &mut cache)?, &node)
    }

    /// The tree run as a node group: its group inputs given `inputs`
    /// (geometry or fields; defaults for the rest), its outputs by name.
    /// `groups` are the groups it can call — its own are added.
    pub fn evaluate_group(
        &self,
        inputs: &BTreeMap<String, Socket>,
    ) -> Result<Vec<(String, Socket)>, String> {
        self.run_group(inputs, &self.groups, self, 0, None, "")
    }

    fn run_group(
        &self,
        inputs: &BTreeMap<String, Socket>,
        groups: &BTreeMap<String, NodeTree>,
        root: &NodeTree,
        depth: usize,
        sim: Option<&SimStore>,
        path: &str,
    ) -> Result<Outputs, String> {
        if depth > MAX_GROUP_DEPTH {
            return Err("node groups nested too deep (a group calling itself?)".into());
        }
        // A group sees the caller's groups and its own.
        let mut all;
        let groups = if self.groups.is_empty() {
            groups
        } else {
            all = groups.clone();
            all.extend(self.groups.iter().map(|(k, v)| (k.clone(), v.clone())));
            &all
        };
        let eval = Eval {
            tree: self,
            groups,
            given: inputs,
            depth,
            sim,
            root,
            path: path.to_string(),
            report: None,
        };
        let mut cache = HashMap::new();
        let wanted: Vec<(String, (String, Option<String>))> = if self.outputs.is_empty() {
            let o = self.output.clone().ok_or("the group has no output")?;
            vec![("Geometry".to_string(), o)]
        } else {
            self.outputs.clone()
        };
        let mut out = Vec::new();
        for (name, (node, socket)) in wanted {
            out.push((name, eval.socket(&node, socket.as_deref(), &mut cache)?));
        }
        Ok(out)
    }

    fn node(&self, id: &str) -> Result<&Node, String> {
        self.nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| format!("no node {id:?}"))
    }
}

impl Eval<'_> {
    /// One output socket of node `id`. The nodes it depends on are put in
    /// order first and evaluated one after another, so a long chain or a
    /// cycle cannot run the stack out (wasm's is small).
    fn socket(
        &self,
        id: &str,
        socket: Option<&str>,
        cache: &mut HashMap<String, Outputs>,
    ) -> Result<Socket, String> {
        for node in self.order(id, cache)? {
            let Some(report) = self.report else {
                self.evaluate(&node, cache)?;
                continue;
            };
            let start = web_time::Instant::now();
            let done = self.evaluate(&node, cache);
            let mut report = report.borrow_mut();
            match done {
                Ok(()) => report.stats.push(NodeStats {
                    id: node.id.clone(),
                    kind: node.kind.clone(),
                    seconds: start.elapsed().as_secs_f64(),
                    reused: false,
                }),
                Err(e) => {
                    report.failed = Some(node.id.clone());
                    return Err(e);
                }
            }
        }
        let outputs = &cache[id];
        match socket {
            Some(s) => outputs
                .iter()
                .find(|(n, _)| n == s)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| format!("{id} has no output {s:?}")),
            // A link that names no socket takes the first, as Blender's
            // primary output.
            None => outputs
                .first()
                .map(|(_, v)| v.clone())
                .ok_or_else(|| format!("{id} has no outputs")),
        }
    }

    /// The uncached nodes `id` needs, each after the nodes it links from:
    /// a depth-first walk on an explicit stack. A link back to a node still
    /// on the walk is a cycle.
    fn order(&self, id: &str, cache: &HashMap<String, Outputs>) -> Result<Vec<Node>, String> {
        fn links(node: &Node) -> Vec<String> {
            let mut out = Vec::new();
            for input in node.inputs.values() {
                match input {
                    Input::Link { node, .. } => out.push(node.clone()),
                    Input::Links(list) => out.extend(list.iter().filter_map(|i| match i {
                        Input::Link { node, .. } => Some(node.clone()),
                        _ => None,
                    })),
                    _ => {}
                }
            }
            out
        }
        let mut order = Vec::new();
        // 1: on the walk; 2: placed.
        let mut state: HashMap<String, u8> = HashMap::new();
        let mut stack: Vec<(String, bool)> = vec![(id.to_string(), false)];
        while let Some((n, done)) = stack.pop() {
            if done {
                state.insert(n.clone(), 2);
                order.push(self.tree.node(&n)?.clone());
                continue;
            }
            if cache.contains_key(&n) || state.get(&n) == Some(&2) {
                continue;
            }
            if state.get(&n) == Some(&1) {
                return Err(format!("a cycle through {n:?}"));
            }
            let node = self.tree.node(&n)?;
            state.insert(n.clone(), 1);
            stack.push((n.clone(), true));
            for dep in links(node) {
                match state.get(&dep) {
                    Some(1) => return Err(format!("a cycle through {dep:?}")),
                    Some(2) => {}
                    _ if cache.contains_key(&dep) => {}
                    _ => stack.push((dep, false)),
                }
            }
        }
        Ok(order)
    }

    /// One node, its inputs already evaluated.
    fn evaluate(&self, node: &Node, cache: &mut HashMap<String, Outputs>) -> Result<(), String> {
        if cache.contains_key(&node.id) {
            return Ok(());
        }
        let mut inputs: BTreeMap<String, Resolved> = BTreeMap::new();
        for (name, input) in &node.inputs {
            let r = match input {
                Input::Name(n) => Some(Resolved::Name(n.clone())),
                Input::List(rows) => Some(Resolved::List(rows.clone())),
                Input::Links(list) => {
                    let mut all = Vec::new();
                    for item in list {
                        all.extend(self.one(item, cache)?);
                    }
                    Some(Resolved::Many(all))
                }
                other => self.one(other, cache)?.map(Resolved::Socket),
            };
            // A group input nobody gave and with no default leaves the
            // node's own default, as an unlinked socket does.
            if let Some(r) = r {
                inputs.insert(name.clone(), r);
            }
        }
        // A Selection given as text is a Houdini group pattern.
        if let Some(Resolved::Name(pattern)) = inputs.get("Selection") {
            let f =
                Field::group(pattern).map_err(|e| format!("{} ({}): {e}", node.id, node.kind))?;
            inputs.insert("Selection".into(), Resolved::Socket(Socket::Field(f)));
        }
        let inputs = Inputs::new(inputs);
        let outputs = match node.kind.as_str() {
            "Group" => self.call_group(&inputs, &node.id),
            "Repeat" => self.repeat(&inputs, &node.id),
            "Simulation" => self.simulation(&inputs, &node.id),
            "ForEachElement" => self.for_each(&inputs, &node.id),
            "Partition" => self.partition(&inputs, &node.id),
            "StringToCurves" => self.string_to_curves(&inputs),
            "ObjectInfo" => self.object_info(&inputs),
            "CollectionInfo" => self.collection_info(&inputs),
            "SetMaterial" => self.set_material(&inputs),
            "MaterialSelection" => self.material(&inputs.name("Material", "")).map(|k| {
                field(
                    "Selection",
                    Field::compare(
                        Compare::Equal,
                        Field::attribute("material_index"),
                        Field::from(k as i32),
                    ),
                )
            }),
            // A wrangle stepped by a simulator reads its frame and time.
            "AttributeWrangle" | "Wrangle" | "PointWrangle" | "PrimitiveWrangle"
            | "VertexWrangle" | "DetailWrangle" => {
                wrangle(&node.kind, &inputs, self.sim.and_then(|s| s.step))
                    .map(|g| geo("Geometry", g))
            }
            kind => evaluate_node(kind, &inputs),
        }
        .and_then(|out| inputs.check().map(|()| out))
        .map_err(|e| format!("{} ({}): {e}", node.id, node.kind))?;
        cache.insert(node.id.clone(), outputs);
        Ok(())
    }

    /// A value, link or group input as a socket (`None`: a group input
    /// given nothing). Links read nodes already evaluated.
    fn one(
        &self,
        input: &Input,
        cache: &HashMap<String, Outputs>,
    ) -> Result<Option<Socket>, String> {
        Ok(match input {
            Input::Value(v) => Some(Socket::Field(Field::Constant(*v))),
            Input::Group(g) => match self.given.get(g) {
                Some(s) => Some(s.clone()),
                None => self
                    .tree
                    .group_inputs
                    .get(g)
                    .map(|v| Socket::Field(Field::Constant(*v))),
            },
            Input::Link { node: n, socket: s } => {
                let outputs = cache
                    .get(n)
                    .ok_or_else(|| format!("{n:?} was not evaluated"))?;
                Some(match s {
                    Some(s) => outputs
                        .iter()
                        .find(|(k, _)| k == s)
                        .map(|(_, v)| v.clone())
                        .ok_or_else(|| format!("{n} has no output {s:?}"))?,
                    None => outputs
                        .first()
                        .map(|(_, v)| v.clone())
                        .ok_or_else(|| format!("{n} has no outputs"))?,
                })
            }
            Input::Name(n) => return Err(format!("{n:?} where a socket was wanted")),
            Input::Links(_) | Input::List(_) => return Err("a list inside a list".into()),
        })
    }

    fn group(&self, i: &Inputs, key: &str) -> Result<&NodeTree, String> {
        let name = i.name(key, "");
        self.groups
            .get(&name)
            .ok_or_else(|| format!("no node group {name:?}"))
    }

    /// The inputs a group call passes on: every socket but the group's
    /// name (and a Repeat zone's own settings).
    fn passed(i: &Inputs, skip: &[&str]) -> BTreeMap<String, Socket> {
        i.0.iter()
            .filter(|(k, _)| !skip.contains(&k.as_str()))
            .filter_map(|(k, r)| match r {
                Resolved::Socket(s) => Some((k.clone(), s.clone())),
                Resolved::Many(list) => {
                    let gs: Vec<Geometry> = list
                        .iter()
                        .filter_map(|s| match s {
                            Socket::Geometry(g) => Some((**g).clone()),
                            _ => None,
                        })
                        .collect();
                    Some((k.clone(), Socket::Geometry(Box::new(nodes::join(&gs)))))
                }
                Resolved::Name(_) | Resolved::List(_) => None,
            })
            .collect()
    }

    /// A Group node: the named group run on the node's other inputs.
    fn call_group(&self, i: &Inputs, id: &str) -> Result<Outputs, String> {
        let group = self.group(i, "Group")?;
        group.run_group(
            &Self::passed(i, &["Group"]),
            self.groups,
            self.root,
            self.depth + 1,
            self.sim,
            &self.inner(id),
        )
    }

    /// String to Curves: `String` in the font named `Font` (the tree's
    /// only font when unnamed), `Size` high.
    /// Object Info: another object of the scene by name — its place, and
    /// its geometry in its own space (Original) or this object's
    /// (Relative), or as one instance of it.
    fn object_info(&self, i: &Inputs) -> Result<Outputs, String> {
        let name = i.name("Object", "");
        let o = self
            .root
            .objects
            .get(&name)
            .ok_or_else(|| format!("no object {name:?} in the scene"))?;
        let relative = i.name("Transform Space", "Original") == "Relative";
        let m = if relative { o.relative } else { o.world };
        let (t, q, s) = m.decompose();
        let geometry = if i.bool("As Instance", false) {
            Geometry::from_instances(Instances {
                references: vec![Arc::new(o.geometry.clone())],
                reference_index: vec![0].into(),
                transforms: vec![if relative {
                    o.relative
                } else {
                    Matrix4::identity()
                }]
                .into(),
                attributes: Default::default(),
            })
        } else if relative {
            nodes::transform_matrix(&o.geometry, &o.relative)
        } else {
            o.geometry.clone()
        };
        Ok(vec![
            ("Location".to_string(), Socket::Field(Field::from(t))),
            (
                "Rotation".to_string(),
                Socket::Field(Field::Constant(Value::Rotation(q))),
            ),
            ("Scale".to_string(), Socket::Field(Field::from(s))),
            ("Geometry".to_string(), Socket::Geometry(Box::new(geometry))),
        ])
    }

    /// Collection Info: a collection's objects as instances, each where it
    /// is (relative to this object with Relative), or all at the origin
    /// with Reset Children.
    fn collection_info(&self, i: &Inputs) -> Result<Outputs, String> {
        let name = i.name("Collection", "");
        let list = self
            .root
            .collections
            .get(&name)
            .ok_or_else(|| format!("no collection {name:?} in the scene"))?;
        let (relative, reset) = (
            i.name("Transform Space", "Original") == "Relative",
            i.bool("Reset Children", false),
        );
        let inst = Instances {
            references: list.iter().map(|o| Arc::new(o.geometry.clone())).collect(),
            reference_index: (0..list.len() as u32).collect(),
            transforms: list
                .iter()
                .map(|o| {
                    if reset {
                        Matrix4::identity()
                    } else if relative {
                        o.relative
                    } else {
                        o.world
                    }
                })
                .collect(),
            attributes: Default::default(),
        };
        Ok(geo("Instances", Geometry::from_instances(inst)))
    }

    /// A material's index among the tree's material names.
    fn material(&self, name: &str) -> Result<usize, String> {
        self.root
            .materials
            .iter()
            .position(|m| m == name)
            .ok_or_else(|| {
                format!(
                    "no material {name:?}: the tree's materials are {:?}",
                    self.root.materials
                )
            })
    }

    /// Set Material: the selected faces given a material by name.
    fn set_material(&self, i: &Inputs) -> Result<Outputs, String> {
        let k = self.material(&i.name("Material", ""))?;
        let g = nodes::set_material_index(
            &i.geometry("Geometry"),
            &i.field("Selection", Field::from(true)),
            &Field::from(k as i32),
        );
        Ok(geo("Geometry", g))
    }

    fn string_to_curves(&self, i: &Inputs) -> Result<Outputs, String> {
        let name = i.name("Font", "");
        let font = match self.root.fonts.get(&name) {
            Some(f) => f,
            None if name.is_empty() && self.root.fonts.len() == 1 => {
                self.root.fonts.values().next().unwrap()
            }
            None => return Err(format!("no font {name:?}")),
        };
        let align = match i.name("Align X", "Left").as_str() {
            "Center" => 0.0,
            "Right" => 1.0,
            _ => -1.0,
        };
        let layout = nodes::TextLayout {
            size: i.float("Size", 1.0),
            character_spacing: i.float("Character Spacing", 1.0),
            word_spacing: i.float("Word Spacing", 1.0),
            line_spacing: i.float("Line Spacing", 1.0),
            align,
            pivot: nodes::PivotPoint::from_name(&i.name("Pivot Point", "Bottom Left"))
                .ok_or("no such pivot point")?,
            resolution: i.count("Resolution", 8)?.max(1),
        };
        let g = nodes::string_to_curve_instances(font, &i.name("String", ""), &layout);
        Ok(vec![
            ("Curve Instances".to_string(), Socket::Geometry(Box::new(g))),
            ("Line".to_string(), Socket::Field(Field::attribute("line"))),
            (
                "Pivot Point".to_string(),
                Socket::Field(Field::attribute("pivot_point")),
            ),
        ])
    }

    fn inner(&self, id: &str) -> String {
        format!("{}{id}/", self.path)
    }

    /// A Simulation zone: its state (the node's other inputs, at the start)
    /// carried between frames. Each [`Simulator::step`] runs the `Body`
    /// group once on it, given "Delta Time" and "Frame", and its outputs
    /// become the state. Outside a simulator, or before the first step,
    /// the zone gives its start.
    fn simulation(&self, i: &Inputs, id: &str) -> Result<Outputs, String> {
        let body = self.group(i, "Body")?;
        let key = self.inner(id);
        let start = Self::passed(i, &["Body"]);
        let ordered = |m: &BTreeMap<String, Socket>| {
            let mut v: Outputs = m.iter().map(|(k, s)| (k.clone(), s.clone())).collect();
            v.sort_by_key(|(k, _)| k != "Geometry");
            v
        };
        let Some(store) = self.sim else {
            return Ok(ordered(&start));
        };
        let current = store.states.borrow().get(&key).cloned();
        let Some((dt, frame, _)) = store.step else {
            return Ok(ordered(current.as_ref().unwrap_or(&start)));
        };
        if !store.stepped.borrow_mut().insert(key.clone()) {
            return Ok(ordered(current.as_ref().unwrap_or(&start)));
        }
        let mut state = current.unwrap_or(start);
        state.insert("Delta Time".into(), Socket::Field(Field::from(dt)));
        state.insert("Frame".into(), Socket::Field(Field::from(frame)));
        let out = body.run_group(
            &state,
            self.groups,
            self.root,
            self.depth + 1,
            self.sim,
            &key,
        )?;
        for (k, v) in &out {
            state.insert(k.clone(), v.clone());
        }
        state.remove("Delta Time");
        state.remove("Frame");
        store.states.borrow_mut().insert(key, state);
        Ok(out)
    }

    /// A Partition zone, Unreal PCG's partitioned generation: `Points`
    /// split into square cells `Cell Size` across in X and Z, and the
    /// `Body` group run once per cell that has points, given them as
    /// "Points" with "Cell Min", "Cell Max", "Cell" (the cell's grid
    /// coordinates) and "Seed" — a hash of the cell and the zone's `Seed`,
    /// so a cell's result depends on its own points and place alone and
    /// changing one area leaves the rest as they were. Each run's geometry
    /// outputs are joined, by name.
    fn partition(&self, i: &Inputs, id: &str) -> Result<Outputs, String> {
        let body = self.group(i, "Body")?;
        let size = i.float("Cell Size", 1.0);
        if !(size > 0.0 && size.is_finite()) {
            return Err(format!("Cell Size {size} must be above zero"));
        }
        let seed = i.int("Seed", 0) as u32;
        let points = match nodes::duplicate_elements(
            &i.geometry("Points"),
            Domain::Point,
            &Field::from(true),
            &Field::from(1),
        )
        .points
        {
            Some(p) => p,
            None => return Ok(vec![("Geometry".into(), Socket::Geometry(Box::default()))]),
        };
        let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
        for (k, p) in points.positions.iter().enumerate() {
            cells
                .entry(((p.x / size).floor() as i64, (p.z / size).floor() as i64))
                .or_default()
                .push(k);
        }
        if cells.len() > MAX_ELEMENTS {
            return Err(format!("{} cells; at most {MAX_ELEMENTS}", cells.len()));
        }
        let passed = Self::passed(i, &["Body", "Points", "Cell Size", "Seed"]);
        let path = self.inner(id);
        let mut joined: Vec<(String, Vec<Geometry>)> = Vec::new();
        for ((cx, cz), members) in cells {
            let subset = super::geometry::PointCloud {
                positions: members.iter().map(|&k| points.positions[k]).collect(),
                attributes: points
                    .attributes
                    .iter()
                    .map(|(n, c)| (n.clone(), c.gather(&members)))
                    .collect(),
            };
            let cell_seed = super::field::hash01(
                (cx as u32).wrapping_mul(0x9E37_79B1) ^ (cz as u32).wrapping_mul(0x85EB_CA77),
                seed,
                9,
            );
            let mut inputs = passed.clone();
            inputs.insert(
                "Points".into(),
                Socket::Geometry(Box::new(Geometry::from_points(subset))),
            );
            inputs.insert(
                "Cell Min".into(),
                Socket::Field(Field::vector(cx as f32 * size, 0.0, cz as f32 * size)),
            );
            inputs.insert(
                "Cell Max".into(),
                Socket::Field(Field::vector(
                    (cx + 1) as f32 * size,
                    0.0,
                    (cz + 1) as f32 * size,
                )),
            );
            inputs.insert(
                "Cell".into(),
                Socket::Field(Field::vector(cx as f32, 0.0, cz as f32)),
            );
            inputs.insert(
                "Seed".into(),
                Socket::Field(Field::from((cell_seed * 16_777_216.0) as i32)),
            );
            for (name, s) in body.run_group(
                &inputs,
                self.groups,
                self.root,
                self.depth + 1,
                self.sim,
                &path,
            )? {
                if let Socket::Geometry(g) = s {
                    match joined.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, list)) => list.push(*g),
                        None => joined.push((name, vec![*g])),
                    }
                }
            }
        }
        let mut out: Outputs = joined
            .into_iter()
            .map(|(n, list)| (n, Socket::Geometry(Box::new(nodes::join(&list)))))
            .collect();
        out.sort_by_key(|(k, _)| k != "Geometry");
        if out.is_empty() {
            out.push(("Geometry".into(), Socket::Geometry(Box::default())));
        }
        Ok(out)
    }

    /// A For Each Element zone: the `Body` group run once per selected
    /// element of `Geometry` in `Domain` (points, faces or instances),
    /// given it alone as "Element" with its "Index"; each run's geometry
    /// outputs joined, by name ("Geometry" first) — Blender's Generation.
    fn for_each(&self, i: &Inputs, id: &str) -> Result<Outputs, String> {
        use super::field::{Compare, FieldContext, InstanceContext, MeshContext, PointContext};
        let body = self.group(i, "Body")?;
        let geometry = i.geometry("Geometry");
        let domain = i.domain(Domain::Point);
        let selection = i.field("Selection", Field::from(true));
        let sel: Vec<bool> = {
            let pts;
            let ctx: Box<dyn FieldContext + '_> = match domain {
                Domain::Face => match &geometry.mesh {
                    Some(m) => Box::new(MeshContext { mesh: m, domain }),
                    None => return Ok(vec![]),
                },
                Domain::Instance => match &geometry.instances {
                    Some(inst) => Box::new(InstanceContext(inst)),
                    None => return Ok(vec![]),
                },
                _ => {
                    pts = match nodes::duplicate_elements(
                        &geometry,
                        Domain::Point,
                        &Field::from(true),
                        &Field::from(1),
                    )
                    .points
                    {
                        Some(p) => p,
                        None => return Ok(vec![]),
                    };
                    Box::new(PointContext(&pts))
                }
            };
            selection
                .evaluate(ctx.as_ref())
                .iter()
                .map(|v| v.as_bool())
                .collect()
        };
        let chosen: Vec<usize> = (0..sel.len()).filter(|&k| sel[k]).collect();
        if chosen.len() > MAX_ELEMENTS {
            return Err(format!("{} elements; at most {MAX_ELEMENTS}", chosen.len()));
        }
        let passed = Self::passed(i, &["Body", "Geometry", "Domain", "Selection"]);
        let mut joined: Vec<(String, Vec<Geometry>)> = Vec::new();
        let path = self.inner(id);
        for &k in &chosen {
            let only = Field::compare(Compare::Equal, Field::Index, Field::from(k as i32));
            let element = nodes::duplicate_elements(&geometry, domain, &only, &Field::from(1));
            let mut inputs = passed.clone();
            inputs.insert("Element".into(), Socket::Geometry(Box::new(element)));
            inputs.insert("Index".into(), Socket::Field(Field::from(k as i32)));
            for (name, s) in body.run_group(
                &inputs,
                self.groups,
                self.root,
                self.depth + 1,
                self.sim,
                &path,
            )? {
                if let Socket::Geometry(g) = s {
                    match joined.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, list)) => list.push(*g),
                        None => joined.push((name, vec![*g])),
                    }
                }
            }
        }
        let mut out: Outputs = joined
            .into_iter()
            .map(|(n, list)| (n, Socket::Geometry(Box::new(nodes::join(&list)))))
            .collect();
        out.sort_by_key(|(k, _)| k != "Geometry");
        if out.is_empty() {
            out.push(("Geometry".into(), Socket::Geometry(Box::default())));
        }
        Ok(out)
    }

    /// A Repeat zone: the `Body` group run `Iterations` times, each run's
    /// outputs fed back into the inputs of the same name (the zone's
    /// state — "Geometry" and any others). Each run is also given its
    /// number as "Iteration". The outputs are the last run's.
    fn repeat(&self, i: &Inputs, id: &str) -> Result<Outputs, String> {
        let body = self.group(i, "Body")?;
        let n = i.int("Iterations", 1);
        if n > MAX_ITERATIONS {
            return Err(format!("{n} iterations; at most {MAX_ITERATIONS}"));
        }
        let mut state = Self::passed(i, &["Body", "Iterations"]);
        let mut last: Outputs = state.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        // The zone's state comes first, Geometry leading, as Blender's.
        last.sort_by_key(|(k, _)| k != "Geometry");
        for it in 0..n.max(0) {
            state.insert("Iteration".into(), Socket::Field(Field::from(it)));
            let out = body.run_group(
                &state,
                self.groups,
                self.root,
                self.depth + 1,
                self.sim,
                &self.inner(id),
            )?;
            for (k, v) in &out {
                state.insert(k.clone(), v.clone());
            }
            last = out;
        }
        Ok(last)
    }
}

impl NodeTree {
    /// A tree from JSON: `{"inputs": {...}, "nodes": [{"id", "type",
    /// "inputs": {name: value}}...], "output": {"node", "socket"}}`. An input
    /// is a number, a `[x, y, z]` vector, a boolean, a string (a choice by
    /// name), `{"node": id, "socket": name}` (a link), a list of links, or
    /// `{"group": name}`.
    pub fn from_json(src: &str) -> Result<Self, String> {
        let v = json::parse(src).map_err(|e| e.to_string())?;
        let mut tree = NodeTree::new();
        if let Some(obj) = v.get("inputs").and_then(|i| i.as_object()) {
            for (k, val) in obj {
                if let Some(Input::Value(x)) = input_from_json(val) {
                    tree.group_inputs.insert(k.clone(), x);
                }
            }
        }
        for n in v
            .get("nodes")
            .and_then(|n| n.as_array())
            .ok_or("no \"nodes\" array")?
        {
            let id = n
                .get("id")
                .and_then(|x| x.as_str())
                .ok_or("a node without an \"id\"")?;
            let kind = n
                .get("type")
                .and_then(|x| x.as_str())
                .ok_or("a node without a \"type\"")?;
            let mut inputs = BTreeMap::new();
            if let Some(obj) = n.get("inputs").and_then(|i| i.as_object()) {
                for (k, val) in obj {
                    let input = input_from_json(val)
                        .ok_or_else(|| format!("{id}: input {k:?} is not understood"))?;
                    inputs.insert(k.clone(), input);
                }
            }
            tree.nodes.push(Node {
                id: id.into(),
                kind: kind.into(),
                inputs,
            });
        }
        if let Some(o) = v.get("output") {
            let node = o
                .get("node")
                .and_then(|x| x.as_str())
                .ok_or("the output names no node")?;
            tree.output = Some((
                node.into(),
                o.get("socket").and_then(|x| x.as_str()).map(String::from),
            ));
        }
        // A group's outputs: a list, so their order holds.
        if let Some(list) = v.get("outputs").and_then(|o| o.as_array()) {
            for o in list {
                let name = o
                    .get("name")
                    .and_then(|x| x.as_str())
                    .ok_or("a group output without a \"name\"")?;
                let node = o
                    .get("node")
                    .and_then(|x| x.as_str())
                    .ok_or("a group output names no node")?;
                tree.outputs.push((
                    name.into(),
                    (
                        node.into(),
                        o.get("socket").and_then(|x| x.as_str()).map(String::from),
                    ),
                ));
            }
            if tree.output.is_none() {
                tree.output = tree.outputs.first().map(|(_, o)| o.clone());
            }
        }
        if let Some(obj) = v.get("fonts").and_then(|g| g.as_object()) {
            for (name, f) in obj {
                let font = Font::parse(&f.to_json()).map_err(|e| format!("font {name:?}: {e}"))?;
                tree.fonts.insert(name.clone(), Arc::new(font));
            }
        }
        if let Some(list) = v.get("materials").and_then(|m| m.as_array()) {
            tree.materials = list
                .iter()
                .map(|m| {
                    m.as_str()
                        .map(str::to_string)
                        .ok_or("a material name that is not a string")
                })
                .collect::<Result<_, _>>()?;
        }
        if let Some(obj) = v.get("groups").and_then(|g| g.as_object()) {
            for (name, g) in obj {
                let sub = NodeTree::from_json(&g.to_json())
                    .map_err(|e| format!("group {name:?}: {e}"))?;
                tree.groups.insert(name.clone(), sub);
            }
        }
        Ok(tree)
    }

    /// The tree as JSON, in the form [`from_json`](Self::from_json) reads.
    pub fn to_json(&self) -> String {
        let value_json = |v: &Value| match *v {
            Value::Float(f) => json::Value::number(f),
            Value::Int(i) => json::Value::number(i),
            Value::Bool(b) => json::Value::Bool(b),
            Value::Vector(v) => json::Value::Array(vec![
                json::Value::number(v.x),
                json::Value::number(v.y),
                json::Value::number(v.z),
            ]),
            Value::Color(c) => {
                json::Value::Array(c.iter().map(|&x| json::Value::number(x)).collect())
            }
            // As its Euler angles, which read back as a vector: the same
            // rotation wherever a rotation is wanted.
            Value::Rotation(_) => {
                let e = v.as_vector();
                json::Value::Array(vec![
                    json::Value::number(e.x),
                    json::Value::number(e.y),
                    json::Value::number(e.z),
                ])
            }
        };
        let link = |n: &str, s: &Option<String>| {
            let mut m = HashMap::new();
            m.insert("node".to_string(), json::Value::string(n));
            if let Some(s) = s {
                m.insert("socket".to_string(), json::Value::string(s.as_str()));
            }
            json::Value::Object(m)
        };
        let group = |g: &str| {
            let mut m = HashMap::new();
            m.insert("group".to_string(), json::Value::string(g));
            json::Value::Object(m)
        };
        let nodes = self
            .nodes
            .iter()
            .map(|n| {
                let inputs = n
                    .inputs
                    .iter()
                    .map(|(k, i)| {
                        let v = match i {
                            Input::Value(v) => value_json(v),
                            Input::Name(s) => json::Value::string(s.as_str()),
                            Input::Link { node, socket } => link(node, socket),
                            Input::Links(l) => json::Value::Array(
                                l.iter()
                                    .map(|i| match i {
                                        Input::Link { node, socket } => link(node, socket),
                                        Input::Group(g) => group(g),
                                        _ => json::Value::Null,
                                    })
                                    .collect(),
                            ),
                            Input::Group(g) => group(g),
                            Input::List(rows) => json::Value::Array(
                                rows.iter()
                                    .map(|r| {
                                        json::Value::Array(
                                            r.iter().map(|&x| json::Value::number(x)).collect(),
                                        )
                                    })
                                    .collect(),
                            ),
                        };
                        (k.clone(), v)
                    })
                    .collect();
                let mut m = HashMap::new();
                m.insert("id".to_string(), json::Value::string(n.id.as_str()));
                m.insert("type".to_string(), json::Value::string(n.kind.as_str()));
                m.insert("inputs".to_string(), json::Value::Object(inputs));
                json::Value::Object(m)
            })
            .collect();
        let mut root = HashMap::new();
        root.insert("nodes".to_string(), json::Value::Array(nodes));
        root.insert(
            "inputs".to_string(),
            json::Value::Object(
                self.group_inputs
                    .iter()
                    .map(|(k, v)| (k.clone(), value_json(v)))
                    .collect(),
            ),
        );
        if let Some((n, s)) = &self.output {
            root.insert("output".to_string(), link(n, s));
        }
        if !self.outputs.is_empty() {
            let list = self
                .outputs
                .iter()
                .map(|(name, (n, s))| {
                    let mut o = link(n, s);
                    if let json::Value::Object(m) = &mut o {
                        m.insert("name".to_string(), json::Value::string(name.as_str()));
                    }
                    o
                })
                .collect();
            root.insert("outputs".to_string(), json::Value::Array(list));
        }
        if !self.groups.is_empty() {
            let groups = self
                .groups
                .iter()
                .map(|(k, g)| {
                    (
                        k.clone(),
                        json::parse(&g.to_json()).expect("a group writes valid JSON"),
                    )
                })
                .collect();
            root.insert("groups".to_string(), json::Value::Object(groups));
        }
        if !self.materials.is_empty() {
            root.insert(
                "materials".to_string(),
                json::Value::Array(
                    self.materials
                        .iter()
                        .map(|m| json::Value::string(m.as_str()))
                        .collect(),
                ),
            );
        }
        json::Value::Object(root).to_json()
    }
}

fn input_from_json(v: &json::Value) -> Option<Input> {
    match v {
        json::Value::Number(n) => Some(Input::Value(Value::Float(*n as f32))),
        json::Value::Bool(b) => Some(Input::Value(Value::Bool(*b))),
        json::Value::String(s) => Some(Input::Name(s.clone())),
        json::Value::Array(a) if a.iter().all(|x| x.as_number().is_some()) => {
            let f: Vec<f32> = a.iter().map(|x| x.as_number().unwrap() as f32).collect();
            match f.len() {
                3 => Some(Input::Value(Value::Vector(Vector3::new(f[0], f[1], f[2])))),
                4 => Some(Input::Value(Value::Color([f[0], f[1], f[2], f[3]]))),
                _ => None,
            }
        }
        json::Value::Array(a)
            if !a.is_empty()
                && a.iter().all(|r| {
                    r.as_array()
                        .is_some_and(|r| r.iter().all(|x| x.as_number().is_some()))
                }) =>
        {
            Some(Input::List(
                a.iter()
                    .map(|r| {
                        r.as_array()
                            .unwrap()
                            .iter()
                            .map(|x| x.as_number().unwrap() as f32)
                            .collect()
                    })
                    .collect(),
            ))
        }
        json::Value::Array(a) => {
            let items: Option<Vec<Input>> = a
                .iter()
                .map(|x| match input_from_json(x)? {
                    i @ (Input::Link { .. } | Input::Group(_)) => Some(i),
                    _ => None,
                })
                .collect();
            items.map(Input::Links)
        }
        json::Value::Object(_) => {
            if let Some(g) = v.get("group").and_then(|g| g.as_str()) {
                return Some(Input::Group(g.into()));
            }
            Some(Input::Link {
                node: v.get("node")?.as_str()?.into(),
                socket: v.get("socket").and_then(|s| s.as_str()).map(String::from),
            })
        }
        json::Value::Null => None,
    }
}

enum Resolved {
    Socket(Socket),
    Name(String),
    Many(Vec<Socket>),
    List(Vec<Vec<f32>>),
}

/// A node's resolved inputs, read with Blender's defaults.
struct Inputs(BTreeMap<String, Resolved>, RefCell<Asked>);

/// What a node asked of its inputs that are fields.
#[derive(Default)]
struct Asked {
    /// Read as fields.
    fields: BTreeSet<String>,
    /// Read as one value, but varying from element to element.
    varying: BTreeSet<String>,
}

impl Inputs {
    fn new(inputs: BTreeMap<String, Resolved>) -> Self {
        Inputs(inputs, RefCell::default())
    }

    /// An error where a setting was given a field: it has no one value to
    /// use, and the node has gone on with its default.
    fn check(&self) -> Result<(), String> {
        let asked = self.1.borrow();
        match asked.varying.difference(&asked.fields).next() {
            Some(name) => Err(format!("{name:?} must be a value, not a field")),
            None => Ok(()),
        }
    }

    fn geometry(&self, name: &str) -> Geometry {
        match self.0.get(name) {
            Some(Resolved::Socket(Socket::Geometry(g))) => (**g).clone(),
            Some(Resolved::Many(list)) => nodes::join(
                &list
                    .iter()
                    .filter_map(|s| match s {
                        Socket::Geometry(g) => Some((**g).clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => Geometry::default(),
        }
    }

    fn field(&self, name: &str, default: Field) -> Field {
        match self.0.get(name) {
            Some(Resolved::Socket(Socket::Field(f))) => {
                self.1.borrow_mut().fields.insert(name.into());
                f.clone()
            }
            _ => default,
        }
    }

    /// An image linked into an input.
    fn image(&self, name: &str) -> Option<Arc<crate::compositing::Plate>> {
        match self.0.get(name) {
            Some(Resolved::Socket(Socket::Image(p))) => Some(p.clone()),
            _ => None,
        }
    }

    /// Every geometry linked into an input, unjoined.
    fn geometries(&self, name: &str) -> Vec<Geometry> {
        match self.0.get(name) {
            Some(Resolved::Socket(Socket::Geometry(g))) => vec![(**g).clone()],
            Some(Resolved::Many(list)) => list
                .iter()
                .filter_map(|s| match s {
                    Socket::Geometry(g) => Some((**g).clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    fn has(&self, name: &str) -> bool {
        matches!(self.0.get(name), Some(Resolved::Socket(_)))
    }

    /// The value of a node's own setting: a constant, or worked out by
    /// other nodes from nothing that varies between elements.
    fn value(&self, name: &str) -> Option<Value> {
        let Some(Resolved::Socket(Socket::Field(f))) = self.0.get(name) else {
            return None;
        };
        let v = super::eval::uniform(f);
        if v.is_none() {
            self.1.borrow_mut().varying.insert(name.into());
        }
        v
    }

    fn float(&self, name: &str, default: f32) -> f32 {
        self.value(name).map(|v| v.as_float()).unwrap_or(default)
    }

    fn int(&self, name: &str, default: i32) -> i32 {
        self.value(name).map(|v| v.as_int()).unwrap_or(default)
    }

    /// A number of elements to make: NaN, infinite and negative counts are
    /// none (each node then applies its own least), and more than
    /// [`MAX_COUNT`] is an error before anything is allocated — a cast
    /// would make −1 four billion.
    fn count(&self, name: &str, default: i32) -> Result<u32, String> {
        let Some(v) = self.value(name) else {
            return Ok(default.max(0) as u32);
        };
        let x = v.as_float();
        if x.is_nan() || x <= 0.0 {
            return Ok(0);
        }
        if x > MAX_COUNT as f32 {
            return Err(format!("{name} {x}: at most {MAX_COUNT}"));
        }
        Ok(v.as_int().max(0) as u32)
    }

    /// A number of passes: as [`count`](Self::count), at most
    /// [`MAX_ITERATIONS`].
    fn iterations(&self, name: &str, default: i32) -> Result<u32, String> {
        let n = self.count(name, default)?;
        if n > MAX_ITERATIONS as u32 {
            return Err(format!("{name} {n}: at most {MAX_ITERATIONS}"));
        }
        Ok(n)
    }

    fn bool(&self, name: &str, default: bool) -> bool {
        self.value(name).map(|v| v.as_bool()).unwrap_or(default)
    }

    fn vector(&self, name: &str, default: Vector3) -> Vector3 {
        self.value(name).map(|v| v.as_vector()).unwrap_or(default)
    }

    fn name(&self, name: &str, default: &str) -> String {
        match self.0.get(name) {
            Some(Resolved::Name(n)) => n.clone(),
            _ => default.into(),
        }
    }

    fn list(&self, name: &str) -> Option<&Vec<Vec<f32>>> {
        match self.0.get(name) {
            Some(Resolved::List(l)) => Some(l),
            _ => None,
        }
    }

    fn domain(&self, default: Domain) -> Domain {
        Domain::from_name(&self.name("Domain", "")).unwrap_or(default)
    }
}

/// An Attribute Wrangle (or Point, Primitive, Vertex or Detail Wrangle):
/// `Snippet` run over `Run Over` (Houdini's names or Blender's domains;
/// `Domain` too), with `Input 2` to `Input 4` read as inputs 1 to 3. Every
/// other input is a parameter `ch` reads by its name.
fn wrangle(kind: &str, i: &Inputs, step: Option<(f32, i32, f32)>) -> Result<Geometry, String> {
    use super::vex::{Channels, Program, RunOver};
    let default = match kind {
        "PrimitiveWrangle" => "Primitives",
        "VertexWrangle" => "Vertices",
        "DetailWrangle" => "Detail",
        _ => "Points",
    };
    let over_name = match (i.name("Run Over", ""), i.name("Domain", "")) {
        (r, _) if !r.is_empty() => r,
        (_, d) if !d.is_empty() => d,
        _ => default.to_string(),
    };
    let over = RunOver::from_name(&over_name).ok_or_else(|| {
        format!(
            "cannot run over {over_name:?}: use Points, Primitives, Vertices, Detail or Instances"
        )
    })?;
    let program = Program::parse(&i.name("Snippet", ""))?;
    let inputs: Vec<Geometry> = ["Input 2", "Input 3", "Input 4"]
        .iter()
        .map(|n| i.geometry(n))
        .collect();
    let mut channels = Channels::default();
    for (name, input) in &i.0 {
        if matches!(
            name.as_str(),
            "Geometry" | "Input 2" | "Input 3" | "Input 4" | "Snippet" | "Run Over" | "Domain"
        ) {
            continue;
        }
        match input {
            Resolved::Socket(Socket::Field(f)) => {
                let v = super::eval::uniform(f)
                    .ok_or_else(|| format!("parameter {name:?} must be a value, not a field"))?;
                channels.values.insert(name.clone(), v);
            }
            Resolved::Name(text) => {
                channels.strings.insert(name.clone(), text.clone());
            }
            _ => {}
        }
    }
    // Under a simulator, @Frame, @Time and @TimeInc are the step's, unless
    // the node sets them.
    if let Some((dt, frame, time)) = step {
        for (k, v) in [
            ("Frame", Value::Float(frame as f32)),
            ("Time", Value::Float(time)),
            ("TimeInc", Value::Float(dt)),
        ] {
            channels.values.entry(k.to_string()).or_insert(v);
        }
    }
    program.run(&i.geometry("Geometry"), over, &inputs, &channels)
}

/// A node's outputs in the order it declares them; the first is the one a
/// link naming no socket takes.
type Outputs = Vec<(String, Socket)>;

/// A tree's result as geometry: what its output socket gave, or why that
/// is not geometry.
fn geometry_of(socket: Socket, node: &str) -> Result<Geometry, String> {
    match socket {
        Socket::Geometry(g) => Ok(*g),
        Socket::Field(_) => Err(format!("the output {node} is a field, not geometry")),
        Socket::Image(_) => Err(format!("the output {node} is an image, not geometry")),
        Socket::Data(_) => Err(format!("the output {node} is a data tree, not geometry: Data to Points or Data to Curves draws one")),
    }
}

fn geo(name: &str, g: Geometry) -> Outputs {
    vec![(name.to_string(), Socket::Geometry(Box::new(g)))]
}

fn field(name: &str, f: Field) -> Outputs {
    vec![(name.to_string(), Socket::Field(f))]
}

fn arc(f: Field) -> Arc<Field> {
    Arc::new(f)
}

/// Seeds for Voronoi Fracture when none are given: `count` random points
/// inside the closed mesh (found by its volume), from `seed`.
fn fracture_seeds(g: &Geometry, count: usize, seed: u32) -> Result<Vec<Vector3>, String> {
    let pts = super::sample::all_positions(g);
    if pts.is_empty() {
        return Ok(Vec::new());
    }
    let lo = pts.iter().fold(pts[0], |a, p| a.min(*p));
    let hi = pts.iter().fold(pts[0], |a, p| a.max(*p));
    let size = hi - lo;
    let vol = super::volume::mesh_to_volume(g, size.x.max(size.y).max(size.z).max(1e-6) / 32.0)?;
    let inside = vol.volume.as_ref();
    let mut out = Vec::with_capacity(count);
    for k in 0..(count as u32 * 200) {
        if out.len() == count {
            break;
        }
        let r = |c: u32| super::field::hash01(k, seed, c);
        let p = lo + Vector3::new(r(0) * size.x, r(1) * size.y, r(2) * size.z);
        if inside.is_none_or(|v| v.sample(p) > 0.5) {
            out.push(p);
        }
    }
    Ok(out)
}

/// A handle node's `Mode`: Left (the default), Right or Both.
fn handle_side(i: &Inputs) -> HandleSide {
    match i.name("Mode", "Left").as_str() {
        "Right" => HandleSide::Right,
        "Both" => HandleSide::Both,
        _ => HandleSide::Left,
    }
}

/// One node, by Blender's name, on its inputs.
fn evaluate_node(kind: &str, i: &Inputs) -> Result<Outputs, String> {
    if let Some(outputs) = parity::evaluate(kind, i) {
        return outputs;
    }
    if let Some(outputs) = layers::evaluate(kind, i) {
        return outputs;
    }
    if let Some(outputs) = solvers::evaluate(kind, i) {
        return outputs;
    }
    let sel = || i.field("Selection", Field::from(true));
    let res = || {
        i.int("Resolution", 512)
            .clamp(1, super::image::MAX_SIZE as i32) as u32
    };
    let image = |name: &str| -> Result<Arc<crate::compositing::Plate>, String> {
        i.image(name).ok_or_else(|| format!("no image on {name:?}"))
    };
    let img =
        |p: crate::compositing::Plate| vec![("Image".to_string(), Socket::Image(Arc::new(p)))];
    let fv = |n: &str, d: f32| i.field(n, Field::from(d));
    Ok(match kind {
        // Mesh primitives.
        "MeshGrid" | "Grid" => geo("Mesh", {
            let (x, y) = (i.count("Vertices X", 3)?, i.count("Vertices Y", 3)?);
            within(x as f64 * y as f64, "grid vertices")?;
            nodes::mesh_grid(i.float("Size X", 1.0), i.float("Size Y", 1.0), x, y)
        }),
        "MeshCube" | "Cube" => geo("Mesh", nodes::mesh_cube(i.vector("Size", Vector3::ONE))),
        "UvSphere" => {
            let (s, r) = (i.count("Segments", 32)?, i.count("Rings", 16)?);
            within(s as f64 * r as f64, "sphere vertices")?;
            geo("Mesh", nodes::uv_sphere(s, r, i.float("Radius", 1.0)))
        }
        "IcoSphere" => {
            let n = i.count("Subdivisions", 1)?;
            within(20.0 * 4f64.powi(n.min(64) as i32), "icosphere faces")?;
            geo("Mesh", nodes::ico_sphere(i.float("Radius", 1.0), n))
        }
        "Cylinder" => geo(
            "Mesh",
            nodes::cylinder(
                i.count("Vertices", 32)?,
                i.float("Radius", 1.0),
                i.float("Depth", 2.0),
                i.bool("Fill", true),
            ),
        ),
        "Cone" => geo(
            "Mesh",
            nodes::cone(
                i.count("Vertices", 32)?,
                i.float("Radius Top", 0.0),
                i.float("Radius Bottom", 1.0),
                i.float("Depth", 2.0),
                i.bool("Fill", true),
            ),
        ),
        "MeshLine" => geo(
            "Mesh",
            nodes::mesh_line(
                i.count("Count", 10)?,
                i.vector("Start Location", Vector3::ZERO),
                i.vector("Offset", Vector3::new(0.0, 0.0, 1.0)),
            ),
        ),
        "MeshCircle" => geo(
            "Mesh",
            nodes::mesh_circle(
                i.count("Vertices", 32)?,
                i.float("Radius", 1.0),
                i.name("Fill Type", "None") != "None",
            ),
        ),
        // Curve primitives.
        "CurveLine" => geo(
            "Curve",
            nodes::curve_line(
                i.vector("Start", Vector3::ZERO),
                i.vector("End", Vector3::new(0.0, 1.0, 0.0)),
            ),
        ),
        "CurveCircle" => geo(
            "Curve",
            nodes::curve_circle(i.count("Resolution", 32)?, i.float("Radius", 1.0)),
        ),
        "CurveSpiral" | "Spiral" => geo(
            "Curve",
            nodes::curve_spiral(
                {
                    let r = i.count("Resolution", 32)?;
                    within(
                        r as f64 * i.float("Rotations", 2.0).abs() as f64,
                        "spiral points",
                    )?;
                    r
                },
                i.float("Rotations", 2.0),
                i.float("Start Radius", 1.0),
                i.float("End Radius", 2.0),
                i.float("Height", 2.0),
            ),
        ),
        "QuadraticBezier" => geo(
            "Curve",
            nodes::quadratic_bezier(
                i.count("Resolution", 16)?,
                i.vector("Start", Vector3::new(-1.0, 0.0, 0.0)),
                i.vector("Middle", Vector3::new(0.0, 2.0, 0.0)),
                i.vector("End", Vector3::new(1.0, 0.0, 0.0)),
            ),
        ),
        // Geometry.
        "SetPosition" => {
            let position = if i.has("Position") {
                Some(i.field("Position", Field::Position))
            } else {
                None
            };
            geo(
                "Geometry",
                nodes::set_position(
                    &i.geometry("Geometry"),
                    &sel(),
                    position.as_ref(),
                    &i.field("Offset", Field::vector(0.0, 0.0, 0.0)),
                ),
            )
        }
        "Transform" | "TransformGeometry" => geo(
            "Geometry",
            nodes::transform(
                &i.geometry("Geometry"),
                i.vector("Translation", Vector3::ZERO),
                i.vector("Rotation", Vector3::ZERO),
                i.vector("Scale", Vector3::ONE),
            ),
        ),
        "JoinGeometry" => geo("Geometry", i.geometry("Geometry")),
        "DeleteGeometry" => geo(
            "Geometry",
            nodes::delete_geometry(&i.geometry("Geometry"), i.domain(Domain::Point), &sel()),
        ),
        "SeparateGeometry" => {
            let (a, b) =
                nodes::separate_geometry(&i.geometry("Geometry"), i.domain(Domain::Point), &sel());
            vec![
                ("Selection".to_string(), Socket::Geometry(Box::new(a))),
                ("Inverted".to_string(), Socket::Geometry(Box::new(b))),
            ]
        }
        "MergeByDistance" => geo(
            "Geometry",
            nodes::merge_by_distance(&i.geometry("Geometry"), i.float("Distance", 0.001)),
        ),
        "SubdivideMesh" => {
            let (level, g) = (i.count("Level", 1)?, i.geometry("Mesh"));
            subdivided(&g, level)?;
            geo(
                "Mesh",
                nodes::on_instances(&g, &|g| nodes::subdivide_mesh(g, level)),
            )
        }
        "SubdivisionSurface" => {
            let (level, g) = (i.count("Level", 1)?, i.geometry("Mesh"));
            subdivided(&g, level)?;
            let edge = i.field("Edge Crease", 0.0.into());
            let vertex = i.field("Vertex Crease", 0.0.into());
            // Blender's menu, by label or by identifier.
            let keep_corners = matches!(
                i.name("Boundary Smooth", "All").as_str(),
                "Keep Corners" | "PRESERVE_CORNERS"
            );
            geo(
                "Mesh",
                nodes::on_instances(&g, &|g| {
                    nodes::subdivision_surface_with(g, level, &edge, &vertex, keep_corners)
                }),
            )
        }
        "Triangulate" => geo(
            "Mesh",
            nodes::on_instances(&i.geometry("Mesh"), &nodes::triangulate),
        ),
        "FlipFaces" => geo("Mesh", nodes::flip_faces(&i.geometry("Mesh"), &sel())),
        "ExtrudeMesh" => {
            let offset = if i.has("Offset") {
                Some(i.field("Offset", Field::Normal))
            } else {
                None
            };
            let (mesh, scale) = (i.geometry("Mesh"), i.float("Offset Scale", 1.0));
            let (selection, individual, mode) =
                (sel(), i.bool("Individual", false), i.name("Mode", "Faces"));
            let g = nodes::on_instances(&mesh, &|g| match mode.as_str() {
                "Vertices" | "Points" => {
                    nodes::extrude_points(g, &selection, offset.as_ref(), scale)
                }
                "Edges" => nodes::extrude_edges(g, &selection, offset.as_ref(), scale),
                _ => nodes::extrude_mesh(g, &selection, offset.as_ref(), scale, individual),
            });
            vec![
                ("Mesh".to_string(), Socket::Geometry(Box::new(g))),
                ("Top".to_string(), Socket::Field(Field::attribute("top"))),
                ("Side".to_string(), Socket::Field(Field::attribute("side"))),
            ]
        }
        "ConvexHull" => geo("Convex Hull", nodes::convex_hull(&i.geometry("Geometry"))),
        #[cfg(feature = "bvh-csg")]
        "MeshBoolean" => {
            let op = match i.name("Operation", "Difference").as_str() {
                "Union" => nodes::BooleanOperation::Union,
                "Intersect" => nodes::BooleanOperation::Intersect,
                _ => nodes::BooleanOperation::Difference,
            };
            geo(
                "Mesh",
                nodes::mesh_boolean(&i.geometry("Mesh 1"), &i.geometry("Mesh 2"), op),
            )
        }
        // Points and instances.
        "DistributePointsOnFaces" => {
            let factor = if i.has("Density Factor") {
                Some(i.field("Density Factor", Field::from(1.0)))
            } else {
                None
            };
            let (mesh, density) = (i.geometry("Mesh"), i.float("Density", 10.0));
            within(
                nodes::distribute_estimate(&mesh, density, factor.as_ref()),
                "points",
            )?;
            let g = nodes::distribute_points_on_faces(
                &mesh,
                density,
                factor.as_ref(),
                i.int("Seed", 0) as u32,
            );
            vec![
                ("Points".to_string(), Socket::Geometry(Box::new(g))),
                (
                    "Normal".to_string(),
                    Socket::Field(Field::attribute("normal")),
                ),
                (
                    "Rotation".to_string(),
                    Socket::Field(Field::align_to_normal(Field::attribute("normal"))),
                ),
            ]
        }
        "InstanceOnPoints" => {
            let (rot, scale) = (
                i.field("Rotation", Field::vector(0.0, 0.0, 0.0)),
                i.field("Scale", Field::vector(1.0, 1.0, 1.0)),
            );
            let g = if i.bool("Pick Instance", false) {
                nodes::instance_on_points_pick(
                    &i.geometry("Points"),
                    &sel(),
                    &i.geometry("Instance"),
                    &i.field("Instance Index", Field::Id),
                    &rot,
                    &scale,
                )
            } else {
                nodes::instance_on_points(
                    &i.geometry("Points"),
                    &sel(),
                    &i.geometry("Instance"),
                    &rot,
                    &scale,
                )
            };
            geo("Instances", g)
        }
        "GeometryToInstance" => geo(
            "Instances",
            nodes::geometry_to_instance(&i.geometries("Geometry")),
        ),
        "RealizeInstances" => geo(
            "Geometry",
            nodes::realize_instances(&i.geometry("Geometry")),
        ),
        "MeshToPoints" => geo(
            "Points",
            nodes::mesh_to_points(
                &i.geometry("Mesh"),
                i.domain(Domain::Point),
                &sel(),
                i.float("Radius", 0.05),
            ),
        ),
        "PointsToVertices" => geo("Mesh", nodes::points_to_vertices(&i.geometry("Points"))),
        // Curves.
        "ResampleCurve" => {
            let count = i.count("Count", 10)?;
            geo(
                "Curve",
                nodes::on_instances(&i.geometry("Curve"), &|g| nodes::resample_curve(g, count)),
            )
        }
        "CurveToMesh" => {
            let profile = i.geometry("Profile Curve");
            let p = if profile.is_empty() {
                None
            } else {
                Some(&profile)
            };
            let caps = i.bool("Fill Caps", false);
            geo(
                "Mesh",
                nodes::on_instances(&i.geometry("Curve"), &|g| nodes::curve_to_mesh(g, p, caps)),
            )
        }
        "FillCurve" => geo(
            "Mesh",
            nodes::on_instances(&i.geometry("Curve"), &nodes::fill_curve),
        ),
        // Attributes.
        "SetShadeSmooth" => geo(
            "Geometry",
            nodes::set_shade_smooth(
                &i.geometry("Geometry"),
                &sel(),
                i.bool("Shade Smooth", true),
            ),
        ),
        "StoreNamedAttribute" => geo(
            "Geometry",
            nodes::store_named_attribute(
                &i.geometry("Geometry"),
                i.domain(Domain::Point),
                &i.name("Name", "attribute"),
                &fv("Value", 0.0),
            ),
        ),
        "CaptureAttribute" => {
            let (g, f) = nodes::capture_attribute(
                &i.geometry("Geometry"),
                i.domain(Domain::Point),
                &fv("Value", 0.0),
            );
            vec![
                ("Geometry".to_string(), Socket::Geometry(Box::new(g))),
                ("Attribute".to_string(), Socket::Field(f)),
            ]
        }
        // A Bake node passes its input on; baked, the tree gives its bake
        // instead (see `NodeTree::bake`).
        "Bake" => geo("Geometry", i.geometry("Geometry")),
        // Field inputs.
        "Position" => field("Position", Field::Position),
        "Normal" => field("Normal", Field::Normal),
        "Index" => field("Index", Field::Index),
        "ID" => field("ID", Field::Id),
        "NamedAttribute" => field("Attribute", Field::Attribute(i.name("Name", ""))),
        "Value" => field("Value", Field::from(i.float("Value", 0.0))),
        "Integer" => field("Integer", Field::from(i.int("Integer", 0))),
        "Boolean" => field("Boolean", Field::from(i.bool("Boolean", false))),
        "Vector" => field("Vector", Field::from(i.vector("Vector", Vector3::ZERO))),
        // Field utilities.
        "Math" | "VectorMath" => {
            let op = i.name("Operation", "Add");
            let (a, b) = (fv("A", 0.0), fv("B", 0.0));
            let f = match op.as_str() {
                "Add" => Field::binary(Binary::Add, a, b),
                "Subtract" => Field::binary(Binary::Subtract, a, b),
                "Multiply" => Field::binary(Binary::Multiply, a, b),
                "Divide" => Field::binary(Binary::Divide, a, b),
                "Power" => Field::binary(Binary::Power, a, b),
                "Minimum" => Field::binary(Binary::Minimum, a, b),
                "Maximum" => Field::binary(Binary::Maximum, a, b),
                "Modulo" => Field::binary(Binary::Modulo, a, b),
                "Dot Product" | "Dot" => Field::binary(Binary::Dot, a, b),
                "Cross Product" | "Cross" => Field::binary(Binary::Cross, a, b),
                "Distance" => Field::binary(Binary::Distance, a, b),
                "Absolute" => Field::unary(Unary::Abs, a),
                "Floor" => Field::unary(Unary::Floor, a),
                "Ceil" => Field::unary(Unary::Ceil, a),
                "Fraction" => Field::unary(Unary::Fract, a),
                "Square Root" => Field::unary(Unary::Sqrt, a),
                "Sine" => Field::unary(Unary::Sin, a),
                "Cosine" => Field::unary(Unary::Cos, a),
                "Length" => Field::unary(Unary::Length, a),
                "Normalize" => Field::unary(Unary::Normalize, a),
                "Negate" => Field::unary(Unary::Negate, a),
                "Truncate" => Field::unary(Unary::Truncate, a),
                "Tangent" => Field::unary(Unary::Tan, a),
                "Arcsine" => Field::unary(Unary::Asin, a),
                "Arccosine" => Field::unary(Unary::Acos, a),
                "Arctangent" => Field::unary(Unary::Atan, a),
                "Arctan2" => Field::binary(Binary::Atan2, a, b),
                "Exponent" => Field::unary(Unary::Exp, a),
                "Logarithm" => Field::unary(Unary::Log, a),
                "Sign" => Field::unary(Unary::Sign, a),
                "Round" => Field::unary(Unary::Round, a),
                "Scale" => Field::binary(Binary::Multiply, a, i.field("Scale", Field::from(1.0))),
                other => return Err(format!("no math operation {other:?}")),
            };
            vec![
                ("Value".to_string(), Socket::Field(f.clone())),
                ("Vector".to_string(), Socket::Field(f)),
            ]
        }
        "BooleanMath" => {
            let (a, b) = (
                i.field("A", Field::from(false)),
                i.field("B", Field::from(false)),
            );
            let f = match i.name("Operation", "And").as_str() {
                "Or" => Field::binary(Binary::Or, a, b),
                "Not" => Field::unary(Unary::Not, a),
                _ => Field::binary(Binary::And, a, b),
            };
            field("Boolean", f)
        }
        "Compare" => {
            let op = match i.name("Operation", "Greater Than").as_str() {
                "Less Than" => Compare::Less,
                "Less Than or Equal" => Compare::LessEqual,
                "Greater Than or Equal" => Compare::GreaterEqual,
                "Equal" => Compare::Equal,
                "Not Equal" => Compare::NotEqual,
                _ => Compare::Greater,
            };
            field("Result", Field::compare(op, fv("A", 0.0), fv("B", 0.0)))
        }
        "Switch" => field(
            "Output",
            Field::switch(
                i.field("Switch", Field::from(false)),
                fv("True", 0.0),
                fv("False", 0.0),
            ),
        ),
        "Mix" => field(
            "Result",
            Field::Mix(arc(fv("Factor", 0.5)), arc(fv("A", 0.0)), arc(fv("B", 0.0))),
        ),
        "MapRange" => field(
            "Result",
            fv("Value", 1.0).map_range(
                i.float("From Min", 0.0),
                i.float("From Max", 1.0),
                i.float("To Min", 0.0),
                i.float("To Max", 1.0),
            ),
        ),
        "CombineXYZ" => field(
            "Vector",
            Field::combine(fv("X", 0.0), fv("Y", 0.0), fv("Z", 0.0)),
        ),
        "SeparateXYZ" => {
            let v = i.field("Vector", Field::vector(0.0, 0.0, 0.0));
            vec![
                ("X".to_string(), Socket::Field(v.clone().x())),
                ("Y".to_string(), Socket::Field(v.clone().y())),
                ("Z".to_string(), Socket::Field(v.z())),
            ]
        }
        "RandomValue" => {
            let seed = i.int("Seed", 0) as u32;
            let f = match i.name("Data Type", "Float").as_str() {
                "Vector" => Field::Random {
                    kind: RandomKind::Vector,
                    min: i.float("Min", 0.0),
                    max: i.float("Max", 1.0),
                    seed,
                },
                "Boolean" => Field::Random {
                    kind: RandomKind::Bool,
                    min: i.float("Probability", 0.5),
                    max: 0.0,
                    seed,
                },
                _ => Field::Random {
                    kind: RandomKind::Float,
                    min: i.float("Min", 0.0),
                    max: i.float("Max", 1.0),
                    seed,
                },
            };
            field("Value", f)
        }
        "NoiseTexture" => field(
            "Fac",
            Field::noise(i.field("Vector", Field::Position), i.float("Scale", 5.0)),
        ),
        "AlignEulerToVector" => field(
            "Rotation",
            Field::align_to_normal(i.field("Vector", Field::Normal)),
        ),
        // A reroute passes on what it is given: a bend in a wire.
        "Reroute" => vec![(
            "Output".to_string(),
            match i.0.get("Input") {
                Some(Resolved::Socket(s)) => s.clone(),
                Some(Resolved::Many(_)) => Socket::Geometry(Box::new(i.geometry("Input"))),
                _ => Socket::Field(Field::from(0.0)),
            },
        )],
        // Rotations (Blender 4's Rotation socket).
        "AxisAngleToRotation"
        | "EulerToRotation"
        | "QuaternionToRotation"
        | "InvertRotation"
        | "RotateRotation"
        | "RotateVector"
        | "AlignRotationToVector" => {
            use super::functions::{Function, RotationOp as R};
            let none = || Field::Constant(Value::Rotation(crate::math::Quaternion::IDENTITY));
            let axis = |name: &str, default: u8| match i
                .name(name, ["X", "Y", "Z"][default as usize])
                .as_str()
            {
                "X" => 0,
                "Y" => 1,
                _ => 2,
            };
            let (op, inputs, out) = match kind {
                "AxisAngleToRotation" => (
                    R::AxisAngleToRotation,
                    vec![
                        i.field("Axis", Field::vector(0.0, 1.0, 0.0)),
                        fv("Angle", 0.0),
                    ],
                    "Rotation",
                ),
                "EulerToRotation" => (
                    R::EulerToRotation,
                    vec![i.field("Euler", Field::vector(0.0, 0.0, 0.0))],
                    "Rotation",
                ),
                "QuaternionToRotation" => (
                    R::QuaternionToRotation,
                    vec![fv("W", 1.0), fv("X", 0.0), fv("Y", 0.0), fv("Z", 0.0)],
                    "Rotation",
                ),
                "InvertRotation" => (R::Invert, vec![i.field("Rotation", none())], "Rotation"),
                "RotateRotation" => (
                    R::Rotate {
                        local: i.name("Rotation Space", "Global") == "Local",
                    },
                    vec![i.field("Rotation", none()), i.field("Rotate By", none())],
                    "Rotation",
                ),
                "RotateVector" => (
                    R::RotateVector,
                    vec![
                        i.field("Vector", Field::vector(0.0, 0.0, 0.0)),
                        i.field("Rotation", none()),
                    ],
                    "Vector",
                ),
                _ => {
                    let pivot = match i.name("Pivot Axis", "Auto").as_str() {
                        "X" => Some(0),
                        "Y" => Some(1),
                        "Z" => Some(2),
                        _ => None,
                    };
                    (
                        R::Align {
                            axis: axis("Axis", 1),
                            pivot,
                        },
                        vec![
                            i.field("Rotation", none()),
                            fv("Factor", 1.0),
                            i.field("Vector", Field::vector(0.0, 1.0, 0.0)),
                        ],
                        "Rotation",
                    )
                }
            };
            field(
                out,
                Field::function(Function::Rotation {
                    op,
                    inputs: inputs.into_iter().map(Arc::new).collect(),
                }),
            )
        }
        "RotationToEuler" | "RotationToAxisAngle" | "RotationToQuaternion" => {
            use super::functions::{Function, RotationOp as R};
            let r = Arc::new(i.field(
                "Rotation",
                Field::Constant(Value::Rotation(crate::math::Quaternion::IDENTITY)),
            ));
            let of = |op| {
                Socket::Field(Field::function(Function::Rotation {
                    op,
                    inputs: vec![r.clone()],
                }))
            };
            match kind {
                "RotationToEuler" => vec![("Euler".to_string(), of(R::RotationToEuler))],
                "RotationToAxisAngle" => vec![
                    ("Axis".to_string(), of(R::RotationToAxis)),
                    ("Angle".to_string(), of(R::RotationToAngle)),
                ],
                _ => ["W", "X", "Y", "Z"]
                    .iter()
                    .enumerate()
                    .map(|(k, c)| (c.to_string(), of(R::RotationToQuaternion(k as u8))))
                    .collect(),
            }
        }
        // Sampling and queries.
        "SampleIndex" => field(
            "Value",
            Field::sample_index(
                &i.geometry("Geometry"),
                i.domain(Domain::Point),
                fv("Value", 0.0),
                i.field("Index", Field::from(0)),
                i.bool("Clamp", false),
            ),
        ),
        "SampleNearest" => field(
            "Value",
            Field::sample_nearest(
                &i.geometry("Geometry"),
                i.domain(Domain::Point),
                fv("Value", 0.0),
                i.field("Sample Position", Field::Position),
            ),
        ),
        "GeometryProximity" => {
            let target = match i.name("Target Element", "Faces").as_str() {
                "Points" => ProximityTarget::Points,
                "Edges" => ProximityTarget::Edges,
                _ => ProximityTarget::Faces,
            };
            let (g, p) = (
                i.geometry("Geometry"),
                i.field("Source Position", Field::Position),
            );
            vec![
                (
                    "Position".to_string(),
                    Socket::Field(Field::proximity(
                        &g,
                        target,
                        p.clone(),
                        ProximityOutput::Position,
                    )),
                ),
                (
                    "Distance".to_string(),
                    Socket::Field(Field::proximity(&g, target, p, ProximityOutput::Distance)),
                ),
            ]
        }
        "Raycast" => {
            let g = i.geometry("Target Geometry");
            let p = i.field("Source Position", Field::Position);
            let d = i.field("Ray Direction", Field::vector(0.0, -1.0, 0.0));
            let len = i.float("Ray Length", 100.0);
            let out = |o| Socket::Field(Field::raycast(&g, p.clone(), d.clone(), len, o));
            vec![
                ("Is Hit".to_string(), out(RaycastOutput::IsHit)),
                ("Hit Position".to_string(), out(RaycastOutput::HitPosition)),
                ("Hit Normal".to_string(), out(RaycastOutput::HitNormal)),
                ("Hit Distance".to_string(), out(RaycastOutput::HitDistance)),
            ]
        }
        "AccumulateField" => {
            let v = fv("Value", 1.0);
            let g = if i.has("Group ID") {
                Some(i.field("Group ID", Field::from(0)))
            } else {
                None
            };
            let f = |m| Socket::Field(Field::accumulate(v.clone(), g.clone(), m));
            vec![
                ("Leading".to_string(), f(AccumulateMode::Leading)),
                ("Trailing".to_string(), f(AccumulateMode::Trailing)),
                ("Total".to_string(), f(AccumulateMode::Total)),
            ]
        }
        "AttributeStatistic" => {
            let st = nodes::attribute_statistic(
                &i.geometry("Geometry"),
                i.domain(Domain::Point),
                &fv("Attribute", 0.0),
                &sel(),
            );
            let vector = i.name("Data Type", "Float") == "Vector";
            let out = |v: Vector3| {
                Socket::Field(if vector {
                    Field::from(v)
                } else {
                    Field::from(v.x)
                })
            };
            vec![
                ("Mean".to_string(), out(st.mean)),
                ("Median".to_string(), out(st.median)),
                ("Sum".to_string(), out(st.sum)),
                ("Min".to_string(), out(st.min)),
                ("Max".to_string(), out(st.max)),
                ("Range".to_string(), out(st.range)),
                ("Standard Deviation".to_string(), out(st.standard_deviation)),
                (
                    "Count".to_string(),
                    Socket::Field(Field::from(st.count as i32)),
                ),
            ]
        }
        "BoundingBox" => {
            let (b, min, max) = nodes::bounding_box(&i.geometry("Geometry"));
            vec![
                ("Bounding Box".to_string(), Socket::Geometry(Box::new(b))),
                ("Min".to_string(), Socket::Field(Field::from(min))),
                ("Max".to_string(), Socket::Field(Field::from(max))),
            ]
        }
        "DomainSize" => {
            let [points, edges, faces, corners, cloud, curves, instances] =
                nodes::domain_size(&i.geometry("Geometry"));
            let int = |n: usize| Socket::Field(Field::from(n as i32));
            match i.name("Component", "Mesh").as_str() {
                "Point Cloud" => vec![("Point Count".to_string(), int(cloud))],
                "Curve" => {
                    let c = i
                        .geometry("Geometry")
                        .curves
                        .map(|c| c.positions.len())
                        .unwrap_or(0);
                    vec![
                        ("Point Count".to_string(), int(c)),
                        ("Spline Count".to_string(), int(curves)),
                    ]
                }
                "Instances" => vec![("Instance Count".to_string(), int(instances))],
                _ => vec![
                    ("Point Count".to_string(), int(points)),
                    ("Edge Count".to_string(), int(edges)),
                    ("Face Count".to_string(), int(faces)),
                    ("Face Corner Count".to_string(), int(corners)),
                ],
            }
        }
        // Curves, elements and instances.
        "SetCurveRadius" => geo(
            "Curve",
            nodes::set_curve_radius(&i.geometry("Curve"), &sel(), &fv("Radius", 0.005)),
        ),
        "CurveToPoints" => {
            let g = nodes::curve_to_points(&i.geometry("Curve"), i.count("Count", 0)?);
            vec![
                ("Points".to_string(), Socket::Geometry(Box::new(g))),
                (
                    "Tangent".to_string(),
                    Socket::Field(Field::attribute("tangent")),
                ),
                (
                    "Normal".to_string(),
                    Socket::Field(Field::attribute("normal")),
                ),
                (
                    "Rotation".to_string(),
                    Socket::Field(Field::attribute("rotation")),
                ),
            ]
        }
        "MeshToCurve" => geo("Curve", nodes::mesh_to_curve(&i.geometry("Mesh"), &sel())),
        "Points" => geo(
            "Geometry",
            nodes::points(
                i.count("Count", 1)?,
                &i.field("Position", Field::vector(0.0, 0.0, 0.0)),
                &fv("Radius", 0.1),
            ),
        ),
        "DuplicateElements" => {
            let (g, domain, amount) = (
                i.geometry("Geometry"),
                i.domain(Domain::Point),
                i.field("Amount", Field::from(1)),
            );
            within(
                nodes::duplicate_estimate(&g, domain, &sel(), &amount),
                "duplicates",
            )?;
            let g = nodes::duplicate_elements(&g, domain, &sel(), &amount);
            vec![
                ("Geometry".to_string(), Socket::Geometry(Box::new(g))),
                (
                    "Duplicate Index".to_string(),
                    Socket::Field(Field::attribute("duplicate_index")),
                ),
            ]
        }
        "ScaleElements" => {
            let center = if i.has("Center") {
                Some(i.field("Center", Field::Position))
            } else {
                None
            };
            geo(
                "Geometry",
                nodes::scale_elements(
                    &i.geometry("Geometry"),
                    &sel(),
                    &fv("Scale", 1.0),
                    center.as_ref(),
                ),
            )
        }
        "SplitEdges" => geo("Mesh", nodes::split_edges(&i.geometry("Mesh"), &sel())),
        "TranslateInstances" => geo(
            "Instances",
            nodes::translate_instances(
                &i.geometry("Instances"),
                &sel(),
                &i.field("Translation", Field::vector(0.0, 0.0, 0.0)),
                i.bool("Local Space", true),
            ),
        ),
        "RotateInstances" => geo(
            "Instances",
            nodes::rotate_instances(
                &i.geometry("Instances"),
                &sel(),
                &i.field("Rotation", Field::vector(0.0, 0.0, 0.0)),
                i.bool("Local Space", true),
            ),
        ),
        "ScaleInstances" => geo(
            "Instances",
            nodes::scale_instances(
                &i.geometry("Instances"),
                &sel(),
                &i.field("Scale", Field::vector(1.0, 1.0, 1.0)),
            ),
        ),
        // Textures and utilities.
        "VoronoiTexture" => {
            let (v, s, r) = (
                i.field("Vector", Field::Position),
                i.float("Scale", 5.0),
                i.float("Randomness", 1.0),
            );
            vec![
                (
                    "Distance".to_string(),
                    Socket::Field(Field::texture(
                        TextureKind::Voronoi,
                        v.clone(),
                        s,
                        r,
                        TextureOutput::Fac,
                    )),
                ),
                (
                    "Color".to_string(),
                    Socket::Field(Field::texture(
                        TextureKind::Voronoi,
                        v,
                        s,
                        r,
                        TextureOutput::Color,
                    )),
                ),
            ]
        }
        "WaveTexture" | "GradientTexture" => {
            let kind = match (
                kind,
                i.name("Wave Type", "Bands").as_str(),
                i.name("Gradient Type", "Linear").as_str(),
            ) {
                ("WaveTexture", "Rings", _) => TextureKind::WaveRings,
                ("WaveTexture", _, _) => TextureKind::WaveBands,
                (_, _, "Radial") => TextureKind::GradientRadial,
                (_, _, "Spherical") => TextureKind::GradientSpherical,
                _ => TextureKind::GradientLinear,
            };
            let (v, s, d) = (
                i.field("Vector", Field::Position),
                i.float(
                    "Scale",
                    if kind == TextureKind::GradientLinear {
                        1.0
                    } else {
                        5.0
                    },
                ),
                i.float("Distortion", 0.0),
            );
            let s = if matches!(
                kind,
                TextureKind::GradientLinear
                    | TextureKind::GradientRadial
                    | TextureKind::GradientSpherical
            ) {
                1.0
            } else {
                s
            };
            vec![
                (
                    "Fac".to_string(),
                    Socket::Field(Field::texture(kind, v.clone(), s, d, TextureOutput::Fac)),
                ),
                (
                    "Color".to_string(),
                    Socket::Field(Field::texture(kind, v, s, d, TextureOutput::Color)),
                ),
            ]
        }
        "ColorRamp" => {
            let stops = match i.list("Stops") {
                Some(rows) => rows
                    .iter()
                    .filter(|r| r.len() >= 4)
                    .map(|r| (r[0], [r[1], r[2], r[3], r.get(4).copied().unwrap_or(1.0)]))
                    .collect(),
                None => vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 1.0])],
            };
            let f = Field::color_ramp(fv("Fac", 0.5), stops);
            vec![("Color".to_string(), Socket::Field(f))]
        }
        "FloatCurve" => {
            let points = match i.list("Points") {
                Some(rows) => rows
                    .iter()
                    .filter(|r| r.len() >= 2)
                    .map(|r| (r[0], r[1]))
                    .collect(),
                None => vec![(0.0, 0.0), (1.0, 1.0)],
            };
            field("Value", Field::float_curve(fv("Value", 1.0), points))
        }
        "Clamp" => field(
            "Result",
            fv("Value", 1.0).clamp(fv("Min", 0.0), fv("Max", 1.0)),
        ),
        "VectorRotate" => {
            let (v, c) = (
                i.field("Vector", Field::vector(0.0, 0.0, 0.0)),
                i.field("Center", Field::vector(0.0, 0.0, 0.0)),
            );
            let angle = fv("Angle", 0.0);
            let f = match i.name("Type", "Axis Angle").as_str() {
                "Euler XYZ" => Field::vector_rotate(
                    v,
                    c,
                    i.field("Rotation", Field::vector(0.0, 0.0, 0.0)),
                    angle,
                    RotateMode::Euler,
                ),
                "X Axis" => Field::vector_rotate(
                    v,
                    c,
                    Field::vector(1.0, 0.0, 0.0),
                    angle,
                    RotateMode::AxisAngle,
                ),
                "Y Axis" => Field::vector_rotate(
                    v,
                    c,
                    Field::vector(0.0, 1.0, 0.0),
                    angle,
                    RotateMode::AxisAngle,
                ),
                "Z Axis" => Field::vector_rotate(
                    v,
                    c,
                    Field::vector(0.0, 0.0, 1.0),
                    angle,
                    RotateMode::AxisAngle,
                ),
                _ => Field::vector_rotate(
                    v,
                    c,
                    i.field("Axis", Field::vector(0.0, 0.0, 1.0)),
                    angle,
                    RotateMode::AxisAngle,
                ),
            };
            field("Vector", f)
        }
        "IntegerMath" => {
            let int = |f: Field| Field::unary(Unary::Truncate, f);
            let (a, b) = (
                int(i.field("A", Field::from(0))),
                int(i.field("B", Field::from(0))),
            );
            let f = match i.name("Operation", "Add").as_str() {
                "Add" => Field::binary(Binary::Add, a, b),
                "Subtract" => Field::binary(Binary::Subtract, a, b),
                "Multiply" => Field::binary(Binary::Multiply, a, b),
                "Divide" => Field::binary(Binary::Divide, a, b),
                "Modulo" => Field::binary(Binary::Modulo, a, b),
                "Power" => Field::binary(Binary::Power, a, b),
                "Minimum" => Field::binary(Binary::Minimum, a, b),
                "Maximum" => Field::binary(Binary::Maximum, a, b),
                "Absolute" => Field::unary(Unary::Abs, a),
                "Negate" => Field::unary(Unary::Negate, a),
                other => return Err(format!("no integer operation {other:?}")),
            };
            field("Value", Field::unary(Unary::Truncate, f))
        }
        // Inputs the geometry knows.
        "SplineParameter" => vec![
            (
                "Factor".to_string(),
                Socket::Field(Field::input(InputKind::SplineFactor)),
            ),
            (
                "Length".to_string(),
                Socket::Field(Field::input(InputKind::SplineLength)),
            ),
            (
                "Index".to_string(),
                Socket::Field(Field::input(InputKind::SplineIndex)),
            ),
        ],
        "SplineLength" => vec![(
            "Length".to_string(),
            Socket::Field(Field::input(InputKind::CurveLength)),
        )],
        "FaceArea" => field("Area", Field::input(InputKind::FaceArea)),
        "EdgeLength" => field("Length", Field::input(InputKind::EdgeLength)),
        "MeshIsland" => field("Island Index", Field::input(InputKind::MeshIsland)),
        "MaterialIndex" => field("Material Index", Field::attribute("material_index")),
        "CurveTilt" => field("Tilt", Field::attribute("tilt")),
        "Radius" => field("Radius", Field::attribute("radius")),
        "InstanceRotation" => field("Rotation", Field::input(InputKind::InstanceRotation)),
        "InstanceScale" => field("Scale", Field::input(InputKind::InstanceScale)),
        // More curves.
        "BezierSegment" => geo(
            "Curve",
            nodes::bezier_segment(
                i.count("Resolution", 16)?,
                i.vector("Start", Vector3::new(-1.0, 0.0, 0.0)),
                i.vector("Start Handle", Vector3::new(-0.5, 0.5, 0.0)),
                i.vector("End Handle", Vector3::ZERO),
                i.vector("End", Vector3::new(1.0, 0.0, 0.0)),
            ),
        ),
        "CurveArc" | "Arc" => geo(
            "Curve",
            nodes::curve_arc(
                i.count("Resolution", 16)?,
                i.float("Radius", 1.0),
                i.float("Start Angle", 0.0),
                i.float("Sweep Angle", 1.75 * std::f32::consts::PI),
            ),
        ),
        "Star" | "CurveStar" => vec![
            (
                "Curve".to_string(),
                Socket::Geometry(Box::new(nodes::curve_star(
                    i.count("Points", 8)?,
                    i.float("Inner Radius", 1.0),
                    i.float("Outer Radius", 2.0),
                    i.float("Twist", 0.0),
                ))),
            ),
            (
                "Outer Points".to_string(),
                Socket::Field(Field::attribute("outer_points")),
            ),
        ],
        "Quadrilateral" => geo(
            "Curve",
            nodes::curve_quadrilateral(i.float("Width", 2.0), i.float("Height", 2.0)),
        ),
        "ReverseCurve" => geo("Curve", nodes::reverse_curve(&i.geometry("Curve"), &sel())),
        "SubdivideCurve" => {
            let (cuts, g) = (i.count("Cuts", 1)?, i.geometry("Curve"));
            within(curve_points(&g) * (cuts as f64 + 1.0), "curve points")?;
            geo(
                "Curve",
                nodes::on_instances(&g, &|g| nodes::subdivide_curve(g, cuts)),
            )
        }
        "TrimCurve" => geo(
            "Curve",
            nodes::trim_curve(
                &i.geometry("Curve"),
                i.float("Start", 0.0),
                i.float("End", 1.0),
            ),
        ),
        "FilletCurve" => {
            let (r, n, g) = (
                i.float("Radius", 0.25),
                i.count("Count", 1)?.max(1),
                i.geometry("Curve"),
            );
            within(curve_points(&g) * (n as f64 + 1.0), "curve points")?;
            geo(
                "Curve",
                nodes::on_instances(&g, &|g| nodes::fillet_curve(g, r, n)),
            )
        }
        "CurveLength" => field(
            "Length",
            Field::from(nodes::curve_length(&i.geometry("Curve"))),
        ),
        "SetCurveTilt" => geo(
            "Curve",
            nodes::set_curve_tilt(&i.geometry("Curve"), &sel(), &fv("Tilt", 0.0)),
        ),
        // More mesh.
        "DualMesh" => geo("Dual Mesh", nodes::dual_mesh(&i.geometry("Mesh"))),
        "SetMaterialIndex" => geo(
            "Geometry",
            nodes::set_material_index(
                &i.geometry("Geometry"),
                &sel(),
                &i.field("Material Index", Field::from(0)),
            ),
        ),
        // Volumes.
        "VolumeCube" => geo(
            "Volume",
            nodes::volume_cube(
                &fv("Density", 1.0),
                i.vector("Min", Vector3::new(-1.0, -1.0, -1.0)),
                i.vector("Max", Vector3::ONE),
                i.count("Resolution", 32)?.max(1),
            )?,
        ),
        "PointsToVolume" => geo(
            "Volume",
            nodes::points_to_volume(
                &i.geometry("Points"),
                i.float("Voxel Size", 0.1),
                &fv("Radius", 0.5),
            )?,
        ),
        "MeshToVolume" => geo(
            "Volume",
            nodes::mesh_to_volume(&i.geometry("Mesh"), i.float("Voxel Size", 0.1))?,
        ),
        "VolumeToMesh" => {
            let v = i.geometry("Volume");
            let sdf = v
                .volume
                .as_ref()
                .is_some_and(|x| x.kind == super::volume::GridKind::Sdf);
            geo(
                "Mesh",
                nodes::volume_to_mesh(&v, i.float("Threshold", if sdf { 0.0 } else { 0.1 })),
            )
        }
        "DistributePointsInVolume" => geo(
            "Points",
            nodes::distribute_points_in_volume(
                &i.geometry("Volume"),
                i.float("Density", 1.0),
                i.int("Seed", 0) as u32,
                i.float("Threshold", 0.1),
            ),
        ),
        "UVUnwrap" | "UvUnwrap" => field(
            "UV",
            Field::uv_unwrap(
                sel(),
                i.field("Seam", Field::from(false)),
                i.float("Margin", 0.001),
            ),
        ),
        "PackUVIslands" | "PackUvIslands" => field(
            "UV",
            Field::pack_uv_islands(
                i.field("UV", Field::attribute("uv")),
                sel(),
                i.float("Margin", 0.001),
                i.bool("Rotate", true),
            ),
        ),
        "SampleVolume" => field(
            "Value",
            Field::sample_volume(&i.geometry("Volume"), i.field("Position", Field::Position)),
        ),
        // Curve types.
        "SetSplineType" => {
            let kind = CurveType::from_name(&i.name("Spline Type", "Poly"))
                .ok_or("no such spline type")?;
            geo(
                "Curve",
                nodes::set_spline_type(&i.geometry("Curve"), &sel(), kind),
            )
        }
        "SetSplineResolution" => geo(
            "Geometry",
            nodes::set_spline_resolution(
                &i.geometry("Geometry"),
                &sel(),
                &i.field("Resolution", Field::from(12)),
            ),
        ),
        "SetSplineCyclic" => geo(
            "Geometry",
            nodes::set_spline_cyclic(
                &i.geometry("Geometry"),
                &sel(),
                &i.field("Cyclic", Field::from(false)),
            ),
        ),
        "SetHandlePositions" => {
            let side = handle_side(i);
            let position = if i.has("Position") {
                Some(i.field("Position", Field::Position))
            } else {
                None
            };
            geo(
                "Curve",
                nodes::set_handle_positions(
                    &i.geometry("Curve"),
                    &sel(),
                    side,
                    position.as_ref(),
                    &i.field("Offset", Field::vector(0.0, 0.0, 0.0)),
                ),
            )
        }
        "SetHandleType" => {
            let kind = HandleType::from_name(&i.name("Handle Type", "Auto"))
                .ok_or("no such handle type")?;
            geo(
                "Curve",
                nodes::set_handle_type(&i.geometry("Curve"), &sel(), handle_side(i), kind),
            )
        }
        "HandleTypeSelection" => {
            let kind = HandleType::from_name(&i.name("Handle Type", "Auto"))
                .ok_or("no such handle type")?;
            field(
                "Selection",
                nodes::handle_type_selection(kind, handle_side(i)),
            )
        }
        "CurveHandlePositions" => vec![
            (
                "Left".to_string(),
                Socket::Field(Field::attribute("handle_left")),
            ),
            (
                "Right".to_string(),
                Socket::Field(Field::attribute("handle_right")),
            ),
        ],
        // Topology.
        "EdgeAngle" => vec![
            (
                "Unsigned Angle".to_string(),
                Socket::Field(Field::input(InputKind::EdgeAngleUnsigned)),
            ),
            (
                "Signed Angle".to_string(),
                Socket::Field(Field::input(InputKind::EdgeAngleSigned)),
            ),
        ],
        "EdgeNeighbors" => field("Face Count", Field::input(InputKind::EdgeFaceCount)),
        "FaceNeighbors" => vec![
            (
                "Vertex Count".to_string(),
                Socket::Field(Field::input(InputKind::FaceVertexCount)),
            ),
            (
                "Face Count".to_string(),
                Socket::Field(Field::input(InputKind::FaceNeighborCount)),
            ),
        ],
        "VertexNeighbors" => vec![
            (
                "Vertex Count".to_string(),
                Socket::Field(Field::input(InputKind::VertexEdgeCount)),
            ),
            (
                "Face Count".to_string(),
                Socket::Field(Field::input(InputKind::VertexFaceCount)),
            ),
        ],
        "IsFacePlanar" => field(
            "Planar",
            Field::compare(
                Compare::LessEqual,
                Field::input(InputKind::FacePlanarity),
                fv("Threshold", 0.01),
            ),
        ),
        // Deformers (C4D, Blender's Simple Deform), each limited by Factor.
        "Bend" | "Twist" | "Taper" | "Bulge" | "Shear" => {
            let axis = Axis::from_name(&i.name("Axis", "Y")).ok_or("no such axis")?;
            let (g, factor) = (i.geometry("Geometry"), fv("Factor", 1.0));
            let out = match kind {
                "Bend" => nodes::bend(
                    &g,
                    axis,
                    i.float("Angle", std::f32::consts::FRAC_PI_2),
                    &factor,
                ),
                "Twist" => nodes::twist(
                    &g,
                    axis,
                    i.float("Angle", std::f32::consts::FRAC_PI_2),
                    &factor,
                ),
                "Taper" => nodes::taper(&g, axis, i.float("Amount", -0.5), &factor),
                "Bulge" => nodes::bulge(&g, axis, i.float("Amount", 0.5), &factor),
                _ => nodes::shear(&g, axis, i.float("Amount", 0.5), &factor),
            };
            geo("Geometry", out)
        }
        "Wave" => geo(
            "Geometry",
            nodes::wave(
                &i.geometry("Geometry"),
                i.vector("Direction", Vector3::UP),
                i.float("Amplitude", 0.1),
                i.float("Wavelength", 1.0),
                i.float("Phase", 0.0),
                i.name("Mode", "Radial") != "Linear",
                i.vector("Origin", Vector3::ZERO),
                &fv("Factor", 1.0),
            ),
        ),
        "Spherify" => geo(
            "Geometry",
            nodes::spherify(&i.geometry("Geometry"), &fv("Factor", 1.0)),
        ),
        "Lattice" | "FFD" => {
            let r = i.count("Resolution", 3)?.max(2) as i32;
            let res = [
                i.count("Resolution X", r)?,
                i.count("Resolution Y", r)?,
                i.count("Resolution Z", r)?,
            ];
            within(res.iter().map(|&n| n as f64).product(), "lattice points")?;
            geo(
                "Geometry",
                nodes::lattice(
                    &i.geometry("Geometry"),
                    res,
                    &i.field("Offset", Field::vector(0.0, 0.0, 0.0)),
                    &fv("Factor", 1.0),
                ),
            )
        }
        "Smooth" | "SmoothGeometry" => geo(
            "Geometry",
            nodes::smooth(
                &i.geometry("Geometry"),
                i.iterations("Iterations", 5)?,
                i.float("Strength", 0.5),
                &fv("Factor", 1.0),
            ),
        ),
        "Displace" => {
            let dir = if i.has("Direction") {
                Some(i.vector("Direction", Vector3::UP))
            } else {
                None
            };
            geo(
                "Geometry",
                nodes::displace(
                    &i.geometry("Geometry"),
                    &fv("Height", 1.0),
                    i.float("Strength", 0.1),
                    dir,
                ),
            )
        }
        "SplineWrap" | "CurveDeform" => geo(
            "Geometry",
            nodes::spline_wrap(
                &i.geometry("Geometry"),
                &i.geometry("Curve"),
                Axis::from_name(&i.name("Axis", "X")).ok_or("no such axis")?,
                i.float("Offset", 0.0),
                i.float("Size", 1.0),
                &fv("Factor", 1.0),
            ),
        ),
        "Jiggle" => geo(
            "Geometry",
            nodes::jiggle(
                &i.geometry("Geometry"),
                &i.geometry("Previous"),
                i.float("Stiffness", 60.0),
                i.float("Damping", 4.0),
                i.float("Delta Time", 1.0 / 24.0),
                &fv("Factor", 1.0),
            ),
        ),
        "Collision" | "CollisionDeformer" => geo(
            "Geometry",
            nodes::collision(
                &i.geometry("Geometry"),
                &i.geometry("Collider"),
                i.float("Offset", 0.0),
                &fv("Factor", 1.0),
            ),
        ),
        "Wind" => geo(
            "Geometry",
            nodes::wind(
                &i.geometry("Geometry"),
                i.vector("Direction", Vector3::new(0.0, 0.0, 1.0)),
                Axis::from_name(&i.name("Axis", "X")).ok_or("no such axis")?,
                i.float("Amplitude", 0.1),
                i.float("Wavelength", 1.0),
                i.float("Speed", 1.0),
                i.float("Time", 0.0),
                i.float("Turbulence", 0.0),
                i.bool("Flag", true),
                &fv("Factor", 1.0),
            ),
        ),
        "Explode" => geo(
            "Mesh",
            nodes::explode(
                &i.geometry("Mesh"),
                i.float("Distance", 0.3),
                i.float("Rotation", 1.0),
                i.int("Seed", 0) as u32,
                &fv("Factor", 1.0),
            ),
        ),
        // Falloff fields (C4D's Fields).
        "SphericalField" | "SphericalFalloff" => field(
            "Value",
            Field::falloff(
                FalloffShape::Spherical,
                i.vector("Center", Vector3::ZERO),
                Vector3::ZERO,
                i.float("Radius", 1.0),
                i.float("Softness", 0.5),
                i.bool("Invert", false),
            ),
        ),
        "RadialField" | "RadialFalloff" => field(
            "Value",
            Field::falloff(
                FalloffShape::Radial,
                i.vector("Center", Vector3::ZERO),
                i.vector("Axis", Vector3::UP),
                i.float("Radius", 1.0),
                i.float("Softness", 0.5),
                i.bool("Invert", false),
            ),
        ),
        "LinearField" | "LinearFalloff" => field(
            "Value",
            Field::falloff(
                FalloffShape::Linear,
                i.vector("Origin", Vector3::ZERO),
                i.vector("Direction", Vector3::new(1.0, 0.0, 0.0)),
                0.0,
                0.0,
                i.bool("Invert", false),
            ),
        ),
        "BoxField" | "BoxFalloff" => field(
            "Value",
            Field::falloff(
                FalloffShape::Box,
                i.vector("Center", Vector3::ZERO),
                i.vector("Size", Vector3::ONE * 2.0),
                0.0,
                i.float("Softness", 0.5),
                i.bool("Invert", false),
            ),
        ),
        "Formula" | "Expression" => {
            field("Value", super::expr::parse(&i.name("Formula", "0"), &[])?)
        }
        // MoGraph.
        "Cloner" => {
            let mut clones = i.geometries("Clones");
            if clones.is_empty() {
                clones = i.geometries("Geometry");
            }
            let mode = i.name("Mode", "Linear");
            let g = match mode.as_str() {
                "Object" => nodes::clone_onto(&i.geometry("Points"), &clones),
                _ => {
                    let m = match mode.as_str() {
                        "Radial" => ClonerMode::Radial {
                            count: i.count("Count", 8)?,
                            radius: i.float("Radius", 1.0),
                            start: i.float("Start Angle", 0.0),
                            end: i.float("End Angle", std::f32::consts::TAU),
                            align: i.bool("Align", true),
                        },
                        "Grid" => ClonerMode::Grid {
                            count: {
                                let c = [
                                    i.count("Count X", 3)?,
                                    i.count("Count Y", 3)?,
                                    i.count("Count Z", 3)?,
                                ];
                                within(c.iter().map(|&n| n as f64).product(), "clones")?;
                                c
                            },
                            spacing: i.vector("Spacing", Vector3::ONE),
                        },
                        "Curve" => ClonerMode::Curve {
                            curve: Arc::new(i.geometry("Curve")),
                            count: i.count("Count", 10)?,
                            align: i.bool("Align", true),
                        },
                        "Honeycomb" => {
                            let c = [i.count("Count X", 5)?, i.count("Count Z", 5)?];
                            within(c[0] as f64 * c[1] as f64, "clones")?;
                            ClonerMode::Honeycomb {
                                count: c,
                                spacing: i.float("Spacing", 1.0),
                            }
                        }
                        _ => ClonerMode::Linear {
                            count: i.count("Count", 5)?,
                            offset: i.vector("Offset", Vector3::new(1.0, 0.0, 0.0)),
                            rotation: i.vector("Rotation", Vector3::ZERO),
                            scale: i.vector("Scale", Vector3::ONE),
                        },
                    };
                    nodes::cloner(&clones, &m)
                }
            };
            vec![
                ("Instances".to_string(), Socket::Geometry(Box::new(g))),
                (
                    "Clone Index".to_string(),
                    Socket::Field(Field::attribute("clone_index")),
                ),
                (
                    "Clone Factor".to_string(),
                    Socket::Field(Field::attribute("clone_factor")),
                ),
            ]
        }
        "PlainEffector" | "RandomEffector" | "StepEffector" | "ShaderEffector"
        | "FormulaEffector" => {
            let change = Change {
                position: i.vector("Position", Vector3::ZERO),
                rotation: i.vector("Rotation", Vector3::ZERO),
                scale: i.vector("Scale", Vector3::ONE),
            };
            let g = i.geometry("Instances");
            let count = g.instances.as_ref().map(|x| x.len()).unwrap_or(0);
            let strength = match kind {
                "ShaderEffector" => i.field("Shader", Field::from(1.0)),
                "FormulaEffector" => super::expr::parse(
                    &i.name("Formula", "1"),
                    &[("count", Field::from(count as i32))],
                )?,
                _ => fv("Strength", 1.0),
            };
            let out = match kind {
                "RandomEffector" => nodes::random_effector(
                    &g,
                    &change,
                    i.int("Seed", 0) as u32,
                    i.bool("Uniform Scale", true),
                    &strength,
                ),
                "StepEffector" => nodes::step_effector(&g, &change, &strength),
                _ => nodes::plain_effector(&g, &change, &strength),
            };
            geo("Instances", out)
        }
        "TimeEffector" | "InheritanceEffector" | "SoundEffector" | "DelayEffector" => {
            let change = Change {
                position: i.vector("Position", Vector3::ZERO),
                rotation: i.vector("Rotation", Vector3::ZERO),
                scale: i.vector("Scale", Vector3::ONE),
            };
            let (g, strength) = (i.geometry("Instances"), fv("Strength", 1.0));
            let out = match kind {
                "TimeEffector" => {
                    nodes::time_effector(&g, &change, i.float("Time", 0.0), &strength)
                }
                "InheritanceEffector" => {
                    nodes::inheritance_effector(&g, &i.geometry("Source"), &strength)
                }
                "SoundEffector" => {
                    // The bands: the points' `level`, or their heights.
                    let spectrum = i.geometry("Spectrum");
                    let bands: Vec<f32> = match spectrum.points.as_ref() {
                        Some(p) => match p.attributes.get("level") {
                            Some(super::geometry::Column::Float(l)) => l.to_vec(),
                            _ => p.positions.iter().map(|p| p.y).collect(),
                        },
                        None => Vec::new(),
                    };
                    nodes::sound_effector(&g, &change, &bands, &strength)
                }
                _ => nodes::delay_effector(
                    &g,
                    &i.geometry("Previous"),
                    if i.name("Mode", "Blend") == "Spring" {
                        super::mograph::DelayMode::Spring
                    } else {
                        super::mograph::DelayMode::Blend
                    },
                    i.float("Amount", 0.25),
                    i.float("Delta Time", 1.0 / 24.0),
                    &strength,
                ),
            };
            geo("Instances", out)
        }
        "Tracer" => geo(
            "Curves",
            nodes::tracer(
                &i.geometry("Geometry"),
                &i.geometry("Previous"),
                i.count("Length", 48)?,
            ),
        ),
        "TargetEffector" => geo(
            "Instances",
            nodes::target_effector(
                &i.geometry("Instances"),
                i.vector("Target", Vector3::ZERO),
                &fv("Strength", 1.0),
            ),
        ),
        "PushApartEffector" => geo(
            "Instances",
            nodes::push_apart(
                &i.geometry("Instances"),
                i.float("Radius", 0.5),
                i.iterations("Iterations", 10)?,
                &fv("Strength", 1.0),
            ),
        ),
        // Modeling.
        "Clip" | "Bisect" => {
            let n = i.vector("Normal", Vector3::UP);
            let n = if i.bool("Invert", false) { -n } else { n };
            geo(
                "Geometry",
                nodes::clip(
                    &i.geometry("Geometry"),
                    i.vector("Origin", Vector3::ZERO),
                    n,
                    i.bool("Cap", true),
                ),
            )
        }
        "VoronoiFracture" => {
            let g = i.geometry("Geometry");
            let seeds = if i.has("Points") || matches!(i.0.get("Points"), Some(Resolved::Many(_))) {
                super::sample::all_positions(&i.geometry("Points"))
            } else {
                fracture_seeds(
                    &g,
                    i.count("Count", 12)?.max(1) as usize,
                    i.int("Seed", 0) as u32,
                )?
            };
            vec![
                (
                    "Instances".to_string(),
                    Socket::Geometry(Box::new(nodes::voronoi_fracture(&g, &seeds))),
                ),
                (
                    "Piece".to_string(),
                    Socket::Field(Field::attribute("piece")),
                ),
                ("Inner".to_string(), Socket::Field(Field::attribute("cap"))),
            ]
        }
        "Solidify" => vec![
            (
                "Mesh".to_string(),
                Socket::Geometry(Box::new(nodes::solidify(
                    &i.geometry("Mesh"),
                    i.float("Thickness", 0.05),
                    i.float("Offset", -1.0),
                ))),
            ),
            ("Rim".to_string(), Socket::Field(Field::attribute("rim"))),
        ],
        "Mirror" => {
            let axis = Axis::from_name(&i.name("Axis", "X")).ok_or("no such axis")?;
            geo(
                "Geometry",
                nodes::mirror(
                    &i.geometry("Geometry"),
                    axis,
                    i.float("Merge Distance", 0.001),
                ),
            )
        }
        "Wireframe" => {
            let (g, res) = (i.geometry("Mesh"), i.count("Resolution", 6)?.max(3));
            within(
                g.mesh.as_ref().map_or(0, |m| m.edges().len()) as f64 * res as f64 * 2.0,
                "wireframe vertices",
            )?;
            geo(
                "Mesh",
                nodes::wireframe(&g, i.float("Thickness", 0.02), res, i.bool("Joints", true)),
            )
        }
        "VoxelRemesh" | "Remesh" => geo(
            "Mesh",
            nodes::voxel_remesh(
                &i.geometry("Mesh"),
                i.float("Voxel Size", 0.05),
                i.iterations("Smooth", 2)?,
            )?,
        ),
        // More fields.
        "CheckerTexture" | "BrickTexture" => {
            let k = if kind == "CheckerTexture" {
                TextureKind::Checker
            } else {
                TextureKind::Brick
            };
            let (v, s, m) = (
                i.field("Vector", Field::Position),
                i.float("Scale", 5.0),
                i.float("Mortar Size", 0.05),
            );
            vec![
                (
                    "Fac".to_string(),
                    Socket::Field(Field::texture(k, v.clone(), s, m, TextureOutput::Fac)),
                ),
                (
                    "Color".to_string(),
                    Socket::Field(Field::texture(k, v, s, m, TextureOutput::Color)),
                ),
            ]
        }
        "HashValue" => field(
            "Hash",
            Field::hash(fv("Value", 0.0), i.int("Seed", 0) as u32),
        ),
        "BlurAttribute" => field(
            "Value",
            Field::blur(
                fv("Value", 0.0),
                i.iterations("Iterations", 1)?,
                fv("Weight", 1.0),
            ),
        ),
        "EvaluateAtIndex" => field(
            "Value",
            Field::at_index(fv("Value", 0.0), i.field("Index", Field::from(0))),
        ),
        "EvaluateOnDomain" => field(
            "Value",
            Field::on_domain(fv("Value", 0.0), i.domain(Domain::Point)),
        ),
        "SampleCurve" => {
            let g = i.geometry("Curves");
            let by_length = i.name("Mode", "Factor") == "Length";
            let at = if by_length {
                fv("Length", 0.0)
            } else {
                fv("Factor", 0.0)
            };
            let curve = i.field("Curve Index", Field::from(0));
            let value = if i.has("Value") {
                Some(i.field("Value", Field::from(0.0)))
            } else {
                None
            };
            let out = |o| {
                Socket::Field(Field::sample_curve(
                    &g,
                    at.clone(),
                    curve.clone(),
                    by_length,
                    value.clone(),
                    o,
                ))
            };
            vec![
                ("Value".to_string(), out(CurveSampleOutput::Value)),
                ("Position".to_string(), out(CurveSampleOutput::Position)),
                ("Tangent".to_string(), out(CurveSampleOutput::Tangent)),
                ("Normal".to_string(), out(CurveSampleOutput::Normal)),
            ]
        }
        // Components.
        "SeparateComponents" => {
            let [mesh, curve, points, instances, volume] =
                nodes::separate_components(&i.geometry("Geometry"));
            vec![
                ("Mesh".to_string(), Socket::Geometry(Box::new(mesh))),
                ("Curve".to_string(), Socket::Geometry(Box::new(curve))),
                (
                    "Point Cloud".to_string(),
                    Socket::Geometry(Box::new(points)),
                ),
                (
                    "Instances".to_string(),
                    Socket::Geometry(Box::new(instances)),
                ),
                ("Volume".to_string(), Socket::Geometry(Box::new(volume))),
            ]
        }
        "SplitToInstances" => vec![
            (
                "Instances".to_string(),
                Socket::Geometry(Box::new(nodes::split_to_instances(
                    &i.geometry("Geometry"),
                    i.domain(Domain::Point),
                    &sel(),
                    &i.field("Group ID", Field::from(0)),
                ))),
            ),
            (
                "Group ID".to_string(),
                Socket::Field(Field::attribute("group_id")),
            ),
        ],
        "InstancesToPoints" => geo(
            "Points",
            nodes::instances_to_points(&i.geometry("Instances"), &sel(), &fv("Radius", 0.05)),
        ),
        "PointsToCurves" => geo(
            "Curves",
            nodes::points_to_curves(
                &i.geometry("Points"),
                &i.field("Curve Group ID", Field::from(0)),
                &i.field("Weight", Field::Index),
            ),
        ),
        // Signed-distance modelling (nTop, Womp, C4D's Volume Builder).
        "MeshToSDF" | "MeshToSDFGrid" => geo(
            "Grid",
            super::sdf::mesh_to_sdf(
                &i.geometry("Mesh"),
                i.float("Voxel Size", 0.05),
                i.count("Band Width", 3)?.max(1),
            )?,
        ),
        "PointsToSDF" | "PointsToSDFGrid" => geo(
            "Grid",
            super::sdf::points_to_sdf(
                &i.geometry("Points"),
                &fv("Radius", 0.5),
                i.float("Voxel Size", 0.05),
                i.count("Band Width", 3)?.max(1),
            )?,
        ),
        "SDFBoolean" | "SDFGridBoolean" => {
            let op = super::sdf::SdfOp::from_name(&i.name("Operation", "Union"))
                .ok_or("no such operation")?;
            let first = i.geometry("Grid 1");
            let mut acc = super::sdf::grid(&first)?.clone();
            for other in i.geometries("Grid 2") {
                acc = super::sdf::boolean(
                    &acc,
                    super::sdf::grid(&other)?,
                    op,
                    i.float("Smooth", 0.0),
                )?;
            }
            geo(
                "Grid",
                Geometry {
                    volume: Some(acc),
                    ..Default::default()
                },
            )
        }
        "SDFOffset" | "SDFGridOffset" => {
            let g = i.geometry("Grid");
            geo(
                "Grid",
                Geometry {
                    volume: Some(super::sdf::offset(
                        super::sdf::grid(&g)?,
                        i.float("Distance", 0.05),
                    )),
                    ..Default::default()
                },
            )
        }
        "SDFSmooth" | "SDFGridSmooth" => {
            let g = i.geometry("Grid");
            geo(
                "Grid",
                Geometry {
                    volume: Some(super::sdf::smooth(
                        super::sdf::grid(&g)?,
                        i.iterations("Iterations", 2)?,
                    )),
                    ..Default::default()
                },
            )
        }
        "FieldToSDF" | "ImplicitToSDF" => geo(
            "Grid",
            super::sdf::field_to_sdf(
                &fv("Value", 1.0),
                i.vector("Min", Vector3::ONE * -1.0),
                i.vector("Max", Vector3::ONE),
                i.count("Resolution", 64)?.max(1),
                i.float("Scale", 1.0),
                i.count("Band Width", 3)?.max(1),
            )?,
        ),
        "StrutsToSDF" | "LatticeStruts" => geo(
            "Grid",
            super::sdf::struts_to_sdf(
                &i.geometry("Geometry"),
                i.float("Thickness", 0.05),
                i.float("Smooth", 0.02),
                i.float("Voxel Size", 0.02),
                i.count("Band Width", 3)?.max(1),
            )?,
        ),
        // Mesh operations (Modo, Houdini).
        "Decimate" | "PolyReduce" => geo(
            "Mesh",
            super::modeling::decimate(&i.geometry("Mesh"), i.float("Ratio", 0.5)),
        ),
        "InsetFaces" | "Inset" => {
            let (mesh, t, d) = (
                i.geometry("Mesh"),
                i.float("Thickness", 0.05),
                i.float("Depth", 0.0),
            );
            let g = if i.bool("Individual", true) {
                super::modeling::inset(&mesh, &sel(), t, d)
            } else {
                super::modeling::inset_region(&mesh, &sel(), t, d)
            };
            vec![
                ("Mesh".to_string(), Socket::Geometry(Box::new(g))),
                ("Top".to_string(), Socket::Field(Field::attribute("top"))),
                ("Side".to_string(), Socket::Field(Field::attribute("side"))),
            ]
        }
        "SmoothByAngle" => geo(
            "Mesh",
            super::modeling::smooth_by_angle(
                &i.geometry("Mesh"),
                i.float("Angle", 30f32.to_radians()),
            ),
        ),
        // Houdini's Attribute Wrangle.
        "RemoveNamedAttribute" => geo(
            "Geometry",
            nodes::remove_named_attribute(&i.geometry("Geometry"), &i.name("Name", "")),
        ),
        "AttributeWrangle" | "Wrangle" | "PointWrangle" | "PrimitiveWrangle" | "VertexWrangle"
        | "DetailWrangle" => geo("Geometry", wrangle(kind, i, None)?),
        // Houdini's Copy to Points: copies placed by the points' attributes.
        "CopyToPoints" => geo(
            "Geometry",
            super::houdini::copy_to_points(
                &i.geometry("Geometry"),
                &i.geometry("Points"),
                i.bool("Pack and Instance", false),
            ),
        ),
        // Terrain (Gaea, World Machine).
        "RidgedNoiseTexture" | "TerrainNoise" => {
            let (v, s) = (i.field("Vector", Field::Position), i.float("Scale", 1.0));
            field(
                "Fac",
                Field::texture(TextureKind::Ridged, v, s, 0.0, TextureOutput::Fac),
            )
        }
        "ThermalErosion" => geo(
            "Mesh",
            super::terrain::thermal_erosion(
                &i.geometry("Mesh"),
                i.iterations("Iterations", 50)?,
                i.float("Talus Angle", 35f32.to_radians()),
                i.float("Strength", 0.5),
                &fv("Mask", 1.0),
            ),
        ),
        "HydraulicErosion" => {
            let g = super::terrain::hydraulic_erosion(
                &i.geometry("Mesh"),
                i.count("Droplets", 20000)?,
                i.float("Erosion", 0.3),
                i.float("Deposition", 0.3),
                i.float("Evaporation", 0.02),
                i.int("Seed", 0) as u32,
            );
            vec![
                ("Mesh".to_string(), Socket::Geometry(Box::new(g))),
                ("Flow".to_string(), Socket::Field(Field::attribute("flow"))),
                (
                    "Deposit".to_string(),
                    Socket::Field(Field::attribute("deposit")),
                ),
            ]
        }
        "Terrace" | "Terraces" => geo(
            "Geometry",
            super::terrain::terrace(
                &i.geometry("Geometry"),
                i.float("Steps", 8.0),
                i.float("Smoothness", 0.2),
                &fv("Mask", 1.0),
            ),
        ),
        // Point tools (Unreal PCG).
        "SelfPruning" => geo(
            "Points",
            super::pcg::self_prune(
                &i.geometry("Points"),
                &fv("Radius", 0.1),
                &fv("Priority", 0.0),
            ),
        ),
        "DensityFilter" => geo(
            "Points",
            super::pcg::density_filter(
                &i.geometry("Points"),
                &fv("Density", 1.0),
                i.float("Lower", 0.5),
                i.float("Upper", 1.0),
            ),
        ),
        "PointsDifference" | "Difference" => geo(
            "Points",
            super::pcg::difference(
                &i.geometry("Points"),
                &i.geometry("Geometry"),
                i.float("Distance", 0.0),
            ),
        ),
        "WeightedRandom" => {
            let weights: Vec<f32> = match i.list("Weights") {
                Some(rows) => rows.iter().filter_map(|r| r.first().copied()).collect(),
                None => vec![1.0],
            };
            field(
                "Index",
                super::pcg::weighted_index(&weights, i.int("Seed", 0) as u32),
            )
        }
        // Texture graphs (Substance Designer): images made, filtered, used.
        "FieldToImage" | "ImageFromField" => {
            img(super::image::from_field(&fv("Value", 0.0), res()))
        }
        "ImageNoise" => img(super::image::noise(
            res(),
            i.float("Scale", 8.0),
            i.int("Seed", 0) as u32,
        )),
        "ImageCells" => img(super::image::cells(
            res(),
            i.count("Count", 8)?.max(1),
            i.int("Seed", 0) as u32,
            i.bool("Colors", false),
        )),
        "TileGenerator" => img(super::image::tiles(
            res(),
            i.count("X Amount", 8)?.max(1),
            i.count("Y Amount", 8)?.max(1),
            i.float("Gap", 0.05),
            i.float("Offset", 0.5),
            i.float("Bevel", 0.1),
            i.float("Height Variation", 0.3),
            i.int("Seed", 0) as u32,
        )),
        "ImageGradient" => img(super::image::gradient(res(), i.bool("Radial", false))),
        "ImageShape" => img(super::image::shape(
            res(),
            &i.name("Shape", "Disc"),
            i.float("Size", 0.6),
            i.float("Softness", 0.2),
        )),
        "Levels" => img(super::image::levels(
            &*image("Image")?,
            i.float("In Low", 0.0),
            i.float("In High", 1.0),
            i.float("Gamma", 1.0),
            i.float("Out Low", 0.0),
            i.float("Out High", 1.0),
        )),
        "ImageBlur" => img(super::image::blur(
            &*image("Image")?,
            i.float("Radius", 2.0),
        )),
        "InvertImage" => img(super::image::invert(&*image("Image")?)),
        "Warp" => img(super::image::warp(
            &*image("Image")?,
            &*image("Warp Image")?,
            i.float("Intensity", 0.05),
        )),
        "Blend" => {
            let mode = super::image::BlendMode::from_name(&i.name("Mode", "Copy"))
                .ok_or("no such blend mode")?;
            let mask = i.image("Mask");
            img(super::image::blend(
                &*image("Foreground")?,
                &*image("Background")?,
                mode,
                i.float("Opacity", 1.0),
                mask.as_deref(),
            ))
        }
        "GradientMap" => {
            let stops = match i.list("Stops") {
                Some(rows) => rows
                    .iter()
                    .filter(|r| r.len() >= 4)
                    .map(|r| (r[0], [r[1], r[2], r[3], r.get(4).copied().unwrap_or(1.0)]))
                    .collect(),
                None => vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 1.0])],
            };
            img(super::image::gradient_map(&*image("Image")?, &stops))
        }
        "HeightToNormal" => img(super::image::height_to_normal(
            &*image("Height")?,
            i.float("Strength", 1.0),
        )),
        "Curvature" => img(super::image::curvature(
            &*image("Height")?,
            i.float("Strength", 1.0),
        )),
        "ImageTexture" | "SampleImage" => field(
            "Color",
            Field::image(image("Image")?, i.field("Vector", Field::attribute("uv"))),
        ),
        // Particles (Niagara, VFX Graph, Tyflow).
        "EmitParticles" => {
            let e = super::particles::Emission {
                rate: i.float("Rate", 100.0),
                velocity: i.vector("Velocity", Vector3::ZERO),
                normal_speed: i.float("Normal Speed", 1.0),
                spread: i.float("Spread", 0.2),
                lifetime: (i.float("Lifetime Min", 1.0), i.float("Lifetime Max", 2.0)),
                seed: i.int("Seed", 0) as u32,
            };
            geo(
                "Particles",
                super::particles::emit(
                    &i.geometry("Particles"),
                    &i.geometry("Source"),
                    &e,
                    i.float("Delta Time", 1.0 / 24.0),
                    i.int("Frame", 0),
                ),
            )
        }
        "ParticleForces" => {
            let f = super::particles::Forces {
                gravity: i.vector("Gravity", Vector3::new(0.0, -9.8, 0.0)),
                drag: i.float("Drag", 0.1),
                turbulence: i.float("Turbulence", 0.0),
                turbulence_scale: i.float("Turbulence Scale", 1.0),
                attractor: i.vector("Attractor", Vector3::ZERO),
                attractor_strength: i.float("Attractor Strength", 0.0),
                vortex: i.float("Vortex", 0.0),
            };
            geo(
                "Particles",
                super::particles::apply_forces(
                    &i.geometry("Particles"),
                    &f,
                    i.float("Delta Time", 1.0 / 24.0),
                    i.float("Time", 0.0),
                    &fv("Strength", 1.0),
                ),
            )
        }
        "ParticleCollide" => {
            let ground = if i.bool("Ground", true) {
                Some(i.float("Ground Height", 0.0))
            } else {
                None
            };
            geo(
                "Particles",
                super::particles::collide(
                    &i.geometry("Particles"),
                    ground,
                    &i.geometry("Collider"),
                    i.float("Bounce", 0.4),
                    i.float("Friction", 0.1),
                ),
            )
        }
        "ParticleIntegrate" => geo(
            "Particles",
            super::particles::integrate(
                &i.geometry("Particles"),
                i.float("Delta Time", 1.0 / 24.0),
            ),
        ),
        "ParticleInteract" => {
            let how = match i.name("Mode", "Flock").as_str() {
                "Fluid" => super::particles::Interaction::Fluid {
                    radius: i.float("Radius", 0.2),
                    // Unit-mass particles about half a radius apart at the
                    // default radius; it goes with radius⁻³.
                    rest_density: i.float("Rest Density", 2000.0),
                    stiffness: i.float("Stiffness", 1.0),
                    viscosity: i.float("Viscosity", 0.05),
                },
                "Repel" => super::particles::Interaction::Repel {
                    radius: i.float("Radius", 0.2),
                    strength: i.float("Strength", 5.0),
                },
                _ => super::particles::Interaction::Flock {
                    radius: i.float("Radius", 0.5),
                    separation: i.float("Separation", 1.0),
                    alignment: i.float("Alignment", 1.0),
                    cohesion: i.float("Cohesion", 0.5),
                    max_speed: i.float("Max Speed", 2.0),
                },
            };
            geo(
                "Particles",
                super::particles::interact(
                    &i.geometry("Particles"),
                    &how,
                    i.float("Delta Time", 1.0 / 24.0),
                    &fv("Factor", 1.0),
                ),
            )
        }
        "ParticleTrails" => geo(
            "Trails",
            super::particles::trails(
                &i.geometry("Particles"),
                &i.geometry("Trails"),
                i.count("Length", 12)?.max(2) as usize,
            ),
        ),
        // More mesh operations.
        "Knife" | "LoopCut" => {
            let mesh = i.geometry("Mesh");
            let out = if kind == "Knife" {
                nodes::knife(
                    &mesh,
                    i.vector("Origin", Vector3::ZERO),
                    i.vector("Normal", Vector3::UP),
                    &sel(),
                )
            } else {
                nodes::loop_cut(&mesh, &sel(), i.count("Cuts", 1)?, i.float("Position", 0.5))
            };
            vec![
                ("Mesh".to_string(), Socket::Geometry(Box::new(out))),
                ("Cut".to_string(), Socket::Field(Field::attribute("cut"))),
            ]
        }
        "EdgeSlide" => geo(
            "Mesh",
            nodes::edge_slide(&i.geometry("Mesh"), &sel(), i.float("Amount", 0.5)),
        ),
        "Bridge" => vec![
            (
                "Mesh".to_string(),
                Socket::Geometry(Box::new(nodes::bridge(
                    &i.geometry("Mesh"),
                    &sel(),
                    i.count("Segments", 1)?,
                    i.int("Twist", 0),
                )?)),
            ),
            (
                "Bridge".to_string(),
                Socket::Field(Field::attribute("bridge")),
            ),
        ],
        "Bevel" => vec![
            (
                "Mesh".to_string(),
                Socket::Geometry(Box::new(super::modeling::bevel_edges(
                    &i.geometry("Mesh"),
                    &sel(),
                    i.float("Width", 0.05),
                    i.count("Segments", 1)?.max(1),
                ))),
            ),
            (
                "Bevel".to_string(),
                Socket::Field(Field::attribute("bevel")),
            ),
        ],
        "SignalEffector" => {
            let change = Change {
                position: i.vector("Position", Vector3::ZERO),
                rotation: i.vector("Rotation", Vector3::ZERO),
                scale: i.vector("Scale", Vector3::ONE),
            };
            geo(
                "Instances",
                nodes::signal_effector(
                    &i.geometry("Instances"),
                    &change,
                    i.float("Time", 0.0),
                    i.float("Frequency", 1.0),
                    i.float("Speed", 1.0),
                    &fv("Strength", 1.0),
                ),
            )
        }
        // Grasshopper's data trees.
        kind if DATA_NODES.contains(&kind) => data_node(kind, i)?,
        other => return Err(format!("no node type {other:?}")),
    })
}

/// The data-tree nodes (Grasshopper's), run by [`data_node`].
const DATA_NODES: [&str; 18] = [
    "Series",
    "DataRange",
    "ConstructPoint",
    "DeconstructPoint",
    "GraftTree",
    "FlattenTree",
    "SimplifyTree",
    "ListItem",
    "ListLength",
    "CrossReference",
    "PartitionList",
    "ShiftList",
    "ReverseList",
    "DataMath",
    "PointsToData",
    "DataToPoints",
    "DataToCurves",
    "DataToAttribute",
];

/// A data-tree node. A tree input takes a data tree, or a single value
/// (a tree of one item); a missing one is empty.
fn data_node(kind: &str, i: &Inputs) -> Result<Outputs, String> {
    use super::data_tree::{self as dt, DataTree};
    let tree = |name: &str, default: Option<Value>| -> DataTree {
        match i.0.get(name) {
            Some(Resolved::Socket(Socket::Data(t))) => (**t).clone(),
            Some(Resolved::Socket(Socket::Field(_))) => match i.value(name) {
                Some(v) => DataTree::item(v),
                None => DataTree::default(),
            },
            _ => default.map(DataTree::item).unwrap_or_default(),
        }
    };
    let data = |name: &str, t: DataTree| vec![(name.to_string(), Socket::Data(Arc::new(t)))];
    Ok(match kind {
        "Series" => data(
            "Series",
            dt::series(
                &tree("Start", Some(Value::Float(0.0))),
                &tree("Step", Some(Value::Float(1.0))),
                &tree("Count", Some(Value::Int(10))),
            )?,
        ),
        "DataRange" => data(
            "Range",
            dt::range(
                &tree("Start", Some(Value::Float(0.0))),
                &tree("End", Some(Value::Float(1.0))),
                &tree("Steps", Some(Value::Int(10))),
            )?,
        ),
        "ConstructPoint" => data(
            "Point",
            dt::construct_point(
                &tree("X", Some(Value::Float(0.0))),
                &tree("Y", Some(Value::Float(0.0))),
                &tree("Z", Some(Value::Float(0.0))),
            )?,
        ),
        "DeconstructPoint" => {
            let [x, y, z] = dt::deconstruct_point(&tree("Point", None));
            vec![
                ("X".into(), Socket::Data(Arc::new(x))),
                ("Y".into(), Socket::Data(Arc::new(y))),
                ("Z".into(), Socket::Data(Arc::new(z))),
            ]
        }
        "GraftTree" => data("Tree", dt::graft(&tree("Tree", None))),
        "FlattenTree" => data("Tree", dt::flatten(&tree("Tree", None))),
        "SimplifyTree" => data("Tree", dt::simplify(&tree("Tree", None))),
        "ListItem" => data(
            "Item",
            dt::list_item(
                &tree("List", None),
                &tree("Index", Some(Value::Int(0))),
                i.bool("Wrap", true),
            )?,
        ),
        "ListLength" => data(
            "Length",
            dt::zip_branches(&[&tree("List", None)], |l| {
                Ok(vec![Value::Int(l[0].len() as i32)])
            })?,
        ),
        "CrossReference" => {
            let (a, b) = dt::cross_reference(&tree("A", None), &tree("B", None))?;
            vec![
                ("A".into(), Socket::Data(Arc::new(a))),
                ("B".into(), Socket::Data(Arc::new(b))),
            ]
        }
        "PartitionList" => data(
            "Chunks",
            dt::partition(&tree("List", None), i.count("Size", 1)?.max(1) as usize),
        ),
        "ShiftList" => data(
            "List",
            dt::shift(
                &tree("List", None),
                i.int("Shift", 1) as i64,
                i.bool("Wrap", true),
            ),
        ),
        "ReverseList" => data("List", dt::reverse(&tree("List", None))),
        "DataMath" => data(
            "Result",
            dt::math(
                &i.name("Operation", "Add"),
                &tree("A", Some(Value::Float(0.0))),
                &tree("B", Some(Value::Float(0.0))),
            )?,
        ),
        "PointsToData" => data("Points", dt::points_to_data(&i.geometry("Geometry"))),
        "DataToPoints" => geo("Points", dt::data_to_points(&tree("Points", None))),
        "DataToCurves" => geo(
            "Curves",
            dt::data_to_curves(&tree("Points", None), i.bool("Closed", false)),
        ),
        "DataToAttribute" => geo(
            "Geometry",
            dt::data_to_attribute(
                &i.geometry("Geometry"),
                &tree("Data", None),
                &i.name("Name", "data"),
                i.domain(Domain::Point),
            ),
        ),
        other => return Err(format!("no data node {other:?}")),
    })
}
