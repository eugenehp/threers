//! The node editor, once for every platform: a tree's nodes on a canvas,
//! wired output to input, edited by pointer, touch and keyboard, the tree
//! evaluated as it changes — through threers-ui, so the same editor runs in
//! an iOS, iPadOS or visionOS app (`threers-ios` hosts threers-ui on Metal),
//! a native window (wgpu) and a browser (WebGPU, WebGL2 or the page's 2D
//! canvas).
//!
//! [`NodeEditor`] is the editor's state and what it does with input; it
//! knows nothing of windows. A host feeds it pointer, wheel, pinch and key
//! events in its own pixels ([`NodeEditor::pointer_down`] and the rest),
//! draws it with [`NodeEditor::build`] into a [`Ui`](crate::ui::Ui) when
//! [`NodeEditor::needs_redraw`], and applies its
//! [`modifier`](NodeEditor::modifier) to the scene object being edited
//! when [`NodeEditor::take_changed`] says the tree changed.
//!
//! What it does:
//!
//! - nodes from a searchable palette (⇧A, or a double click on the
//!   canvas): the editor catalogue, every node type, by name or group;
//! - wires dragged from an output to an input (several into Join
//!   Geometry); dragged off an input, a wire comes loose to go elsewhere;
//! - an input's value typed in place — a number, `[x, y, z]`, `true`, a
//!   choice by name, `@name` for a group input;
//! - selection, moving, deleting (⌫), copy and paste (⌘C, ⌘V), duplicate
//!   (⌘D), undo and redo (⌘Z, ⇧⌘Z), frames round selected nodes (⌘J) and
//!   reroutes from the palette;
//! - node groups edited where they are called: Tab into a Group, Repeat,
//!   For Each, Simulation or Partition node's group, Tab back out;
//! - the result: the node that is the tree's output (O), a viewer on any
//!   node (V) whose geometry the spreadsheet lists, per domain; a summary
//!   of whatever a socket gives under the pointer; each node's time from
//!   the last evaluation and the failing node outlined; and the tree's
//!   group inputs as the modifier's parameters, editable in a panel.
//!
//! Trees save and load as the JSON [`NodeTree::from_json`] reads, with each
//! node's place under an `"editor"` key in its tree, as the browser editor
//! (`web/geometry-nodes/editor.html`) keeps it — either opens the other's.

mod view;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::geometry::{Domain, Geometry, Value};
use super::modifier::GeometryNodesModifier;
use super::tree::{Input, Node, NodeTree, Socket};
use crate::loaders::json;
use crate::math::Vector3;

/// A tree to start from: a hill of noise, rocks scattered over it, its
/// tops in snow; Height, Density and Snow Line its parameters, `ground`
/// and `snow` its materials. Every host's demo.
pub const DEMO: &str = include_str!("demo.json");

/// A node's width on the canvas, at zoom 1.
pub const NODE_WIDTH: f32 = 172.0;
/// Its title bar.
pub const HEADER: f32 = 22.0;
/// One socket's row.
pub const ROW: f32 = 18.0;
/// How near a socket the pointer must be to take it.
const SOCKET_REACH: f32 = 9.0;
/// Undo steps kept.
const UNDO_DEPTH: usize = 200;
/// Spreadsheet rows shown.
pub const SHEET_ROWS: usize = 64;
/// The parameter panel's width, down the right.
pub const PANEL_WIDTH: f32 = 220.0;
/// Its title, then a row per parameter.
pub const PANEL_TITLE: f32 = 30.0;
pub const PANEL_ROW: f32 = 22.0;
/// The spreadsheet's height, along the bottom, while a viewer is set.
pub const SHEET_HEIGHT: f32 = 220.0;
/// Its domain tabs: a row of them.
pub const SHEET_TAB: [f32; 2] = [78.0, 22.0];
/// The domains the spreadsheet can list, in tab order.
pub const SHEET_DOMAINS: [Domain; 5] = [
    Domain::Point,
    Domain::Face,
    Domain::Corner,
    Domain::Curve,
    Domain::Instance,
];

/// One node type as the palette and the canvas know it.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeType {
    pub kind: String,
    pub group: String,
    /// Inputs and whether each takes geometry.
    pub inputs: Vec<(String, bool)>,
    pub outputs: Vec<String>,
}

/// The editor catalogue: every node type, from `catalog.json`.
pub fn catalogue() -> Vec<NodeType> {
    let all = json::parse(include_str!("../catalog.json")).expect("the node catalogue");
    let out: Vec<NodeType> = all
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| {
            let kind = n.get("type")?.as_str()?.to_string();
            let group = n
                .get("group")
                .and_then(|g| g.as_str())
                .unwrap_or("")
                .to_string();
            let inputs = n
                .get("inputs")
                .and_then(|i| i.as_array())
                .into_iter()
                .flatten()
                .filter_map(|i| {
                    Some((
                        i.get("name")?.as_str()?.to_string(),
                        i.get("kind").and_then(|k| k.as_str()) == Some("geometry"),
                    ))
                })
                .collect();
            let outputs = n
                .get("outputs")
                .and_then(|o| o.as_array())
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str().map(str::to_string))
                .collect();
            Some(NodeType {
                kind,
                group,
                inputs,
                outputs,
            })
        })
        .collect();
    out
}

/// Keyboard modifiers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// ⌘ on a Mac.
    pub meta: bool,
}

impl Mods {
    /// ⌘ on a Mac, Ctrl elsewhere: either.
    fn command(&self) -> bool {
        self.meta || self.ctrl
    }
}

/// What lies under a point of the canvas.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Canvas,
    /// A node's title bar.
    Header(String),
    /// A node's body, not on a socket or a value.
    Body(String),
    /// Output socket `k` of a node.
    Output(String, usize),
    /// Input socket `k` of a node.
    Input(String, usize),
    /// The value of input `k` of a node, to type into.
    Value(String, usize),
}

/// A wire between two sockets, as drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Wire {
    pub from: (String, usize),
    pub to: (String, usize),
}

/// A box drawn behind nodes, labelled: layout only.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub label: String,
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Drag {
    /// Moving the selected nodes; where each started and where the pointer
    /// did.
    Move {
        start: [f32; 2],
        from: Vec<(String, [f32; 2])>,
        moved: bool,
    },
    /// A wire from an output, its loose end at `to`.
    Wire { from: (String, usize), to: [f32; 2] },
    /// The canvas, by the pointer.
    Pan { last: [f32; 2] },
    /// A box selecting what it covers.
    Select { start: [f32; 2], to: [f32; 2] },
}

/// The palette: open where it was asked for, filtered by what is typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub query: String,
    /// Where a node picked will go, on the canvas.
    pub at: [f32; 2],
    /// The highlighted entry among the matches.
    pub chosen: usize,
}

/// Typing into a value: which node and input, and the text so far.
#[derive(Debug, Clone, PartialEq)]
pub struct Editing {
    /// The node, or [`PARAMETER`] for one of the modifier's parameters.
    pub node: String,
    pub input: String,
    pub text: String,
}

/// The node id [`Editing`] gives a modifier parameter.
pub const PARAMETER: &str = "\u{0}parameter";

#[derive(Clone)]
struct Snapshot {
    tree: NodeTree,
    places: HashMap<String, HashMap<String, [f32; 2]>>,
    frames: HashMap<String, Vec<Frame>>,
}

/// The editor (see the [module docs](self)).
pub struct NodeEditor {
    /// The tree being edited, applied to the scene object by the host. Its
    /// cache and stats are what the editor shows.
    pub modifier: GeometryNodesModifier,
    pub catalogue: Vec<NodeType>,
    /// The group being edited, innermost last; empty for the tree itself.
    pub path: Vec<String>,
    /// Pan (pixels) and zoom of the canvas.
    pub pan: [f32; 2],
    pub zoom: f32,
    pub selection: BTreeSet<String>,
    pub palette: Option<Palette>,
    pub editing: Option<Editing>,
    /// The node and output the viewer shows, in the tree itself.
    pub viewer: Option<(String, usize)>,
    /// The domain the spreadsheet lists.
    pub sheet_domain: Domain,
    /// The canvas point under the pointer.
    pub pointer: [f32; 2],
    /// The editor's size on the screen, as the host last gave it.
    pub viewport: [f32; 2],
    /// Each scope's node places on the canvas ("" the tree, else a group).
    places: HashMap<String, HashMap<String, [f32; 2]>>,
    frames: HashMap<String, Vec<Frame>>,
    drag: Option<Drag>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    clipboard: Option<String>,
    changed: bool,
    redraw: bool,
    /// Fit the canvas to its nodes once the viewport is known.
    fit_pending: bool,
}

impl NodeEditor {
    /// An editor for `tree`, laid out from its `"editor"` places where it
    /// has them (see [`load`](Self::load)) and by its links where not.
    pub fn new(tree: NodeTree) -> Self {
        let mut e = Self {
            modifier: GeometryNodesModifier::new(tree),
            catalogue: catalogue(),
            path: Vec::new(),
            pan: [40.0, 40.0],
            zoom: 1.0,
            selection: BTreeSet::new(),
            palette: None,
            editing: None,
            viewer: None,
            sheet_domain: Domain::Point,
            pointer: [0.0, 0.0],
            viewport: [1200.0, 800.0],
            places: HashMap::new(),
            frames: HashMap::new(),
            drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
            clipboard: None,
            changed: true,
            redraw: true,
            fit_pending: true,
        };
        e.place_missing();
        e
    }

    /// An editor for a tree saved as JSON, its places and frames with it.
    pub fn load(src: &str) -> Result<Self, String> {
        let tree = NodeTree::from_json(src)?;
        let mut e = Self::new(tree);
        let v = json::parse(src).map_err(|e| e.to_string())?;
        let read = |v: &json::Value| -> HashMap<String, [f32; 2]> {
            v.get("editor")
                .and_then(|p| p.as_object())
                .into_iter()
                .flatten()
                .filter_map(|(id, p)| {
                    let a = p.as_array()?;
                    Some((id.clone(), [a.first()?.as_f32()?, a.get(1)?.as_f32()?]))
                })
                .collect()
        };
        e.places.insert(String::new(), read(&v));
        if let Some(groups) = v.get("groups").and_then(|g| g.as_object()) {
            for (name, g) in groups {
                e.places.insert(name.clone(), read(g));
            }
        }
        if let Some(frames) = v.get("editor_frames").and_then(|f| f.as_object()) {
            for (scope, list) in frames {
                let fs = list
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|f| {
                        Some(Frame {
                            label: f.get("label")?.as_str()?.to_string(),
                            nodes: f
                                .get("nodes")?
                                .as_array()?
                                .iter()
                                .filter_map(|n| n.as_str().map(str::to_string))
                                .collect(),
                        })
                    })
                    .collect();
                e.frames.insert(scope.clone(), fs);
            }
        }
        e.place_missing();
        Ok(e)
    }

    /// The tree as JSON, each tree's node places under its `"editor"` key
    /// and frames under `"editor_frames"`.
    pub fn save(&self) -> String {
        let mut v = json::parse(&self.modifier.tree.to_json()).expect("the tree's own JSON");
        let places = |scope: &str| -> json::Value {
            let mut m = HashMap::new();
            for (id, p) in self.places.get(scope).into_iter().flatten() {
                m.insert(
                    id.clone(),
                    json::Value::Array(vec![
                        json::Value::number(p[0].round()),
                        json::Value::number(p[1].round()),
                    ]),
                );
            }
            json::Value::Object(m)
        };
        if let Some(root) = v.as_object_mut() {
            root.insert("editor".into(), places(""));
            if let Some(groups) = root.get_mut("groups").and_then(|g| g.as_object_mut()) {
                for (name, g) in groups.iter_mut() {
                    if let Some(g) = g.as_object_mut() {
                        g.insert("editor".into(), places(name));
                    }
                }
            }
            let mut frames = HashMap::new();
            for (scope, list) in &self.frames {
                if !list.is_empty() {
                    let fs = list
                        .iter()
                        .map(|f| {
                            json::Value::object([
                                ("label", json::Value::string(f.label.as_str())),
                                (
                                    "nodes",
                                    json::Value::Array(
                                        f.nodes
                                            .iter()
                                            .map(|n| json::Value::string(n.as_str()))
                                            .collect(),
                                    ),
                                ),
                            ])
                        })
                        .collect();
                    frames.insert(scope.clone(), json::Value::Array(fs));
                }
            }
            if !frames.is_empty() {
                root.insert("editor_frames".into(), json::Value::Object(frames));
            }
        }
        v.to_json()
    }

    // ---- what is being edited --------------------------------------------

    fn scope(&self) -> String {
        self.path.last().cloned().unwrap_or_default()
    }

    /// The tree on the canvas: the tree itself, or the group being edited.
    pub fn current(&self) -> &NodeTree {
        match self.path.last() {
            Some(g) => self
                .modifier
                .tree
                .groups
                .get(g)
                .unwrap_or(&self.modifier.tree),
            None => &self.modifier.tree,
        }
    }

    fn current_mut(&mut self) -> &mut NodeTree {
        match self.path.last().cloned() {
            Some(g) => self.modifier.tree.groups.entry(g).or_default(),
            None => &mut self.modifier.tree,
        }
    }

    /// A node type, from the catalogue (a type it lacks: the node's own
    /// inputs, one output).
    pub fn node_type(&self, node: &Node) -> NodeType {
        if let Some(t) = self.catalogue.iter().find(|t| t.kind == node.kind) {
            let mut t = t.clone();
            for k in node.inputs.keys() {
                if !t.inputs.iter().any(|(n, _)| n == k) {
                    t.inputs.push((k.clone(), false));
                }
            }
            return t;
        }
        NodeType {
            kind: node.kind.clone(),
            group: String::new(),
            inputs: node.inputs.keys().map(|k| (k.clone(), false)).collect(),
            outputs: vec!["Output".into()],
        }
    }

    /// A node's place on the canvas.
    pub fn place(&self, id: &str) -> [f32; 2] {
        self.places
            .get(&self.scope())
            .and_then(|p| p.get(id))
            .copied()
            .unwrap_or([0.0, 0.0])
    }

    /// A node's height on the canvas.
    pub fn height(&self, node: &Node) -> f32 {
        let t = self.node_type(node);
        HEADER + ROW * (t.outputs.len() + t.inputs.len()) as f32 + 6.0
    }

    /// The frames of the scope on the canvas.
    pub fn frames(&self) -> &[Frame] {
        self.frames.get(&self.scope()).map_or(&[], |f| f.as_slice())
    }

    /// Nodes without a place, placed: in columns by how many links lead to
    /// them, in the order they are listed.
    fn place_missing(&mut self) {
        let scopes: Vec<String> = std::iter::once(String::new())
            .chain(self.modifier.tree.groups.keys().cloned())
            .collect();
        for scope in scopes {
            let tree = if scope.is_empty() {
                &self.modifier.tree
            } else {
                &self.modifier.tree.groups[&scope]
            };
            let heights: HashMap<&str, f32> = tree
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), self.height(n)))
                .collect();
            let mut depth: HashMap<&str, usize> = HashMap::new();
            // Longest chain of links into each node; a cycle stops at the
            // node count.
            for _ in 0..tree.nodes.len() {
                for n in &tree.nodes {
                    let d = links_of(n)
                        .iter()
                        .map(|(src, _, _)| depth.get(src.as_str()).map_or(1, |d| d + 1))
                        .max()
                        .unwrap_or(0);
                    depth.insert(&n.id, d.min(tree.nodes.len()));
                }
            }
            let mut placed: Vec<(String, [f32; 2])> = Vec::new();
            let mut rows: HashMap<usize, f32> = HashMap::new();
            let have = self.places.get(&scope);
            for n in &tree.nodes {
                if have.is_some_and(|p| p.contains_key(&n.id)) {
                    continue;
                }
                let d = depth.get(n.id.as_str()).copied().unwrap_or(0);
                let y = rows.entry(d).or_insert(0.0);
                placed.push((n.id.clone(), [d as f32 * (NODE_WIDTH + 60.0), *y]));
                *y += heights[n.id.as_str()] + 24.0;
            }
            if !placed.is_empty() {
                self.fit_pending = true;
            }
            self.places.entry(scope.clone()).or_default().extend(placed);
        }
    }

    // ---- geometry of the canvas --------------------------------------------

    /// A screen point on the canvas.
    pub fn to_canvas(&self, p: [f32; 2]) -> [f32; 2] {
        [
            (p[0] - self.pan[0]) / self.zoom,
            (p[1] - self.pan[1]) / self.zoom,
        ]
    }

    /// A canvas point on the screen.
    pub fn to_screen(&self, p: [f32; 2]) -> [f32; 2] {
        [
            p[0] * self.zoom + self.pan[0],
            p[1] * self.zoom + self.pan[1],
        ]
    }

    /// Where output `k` of a node is, on the canvas.
    pub fn output_at(&self, id: &str, k: usize) -> [f32; 2] {
        let p = self.place(id);
        [p[0] + NODE_WIDTH, p[1] + HEADER + ROW * (k as f32 + 0.5)]
    }

    /// Where input `k` of a node is, on the canvas.
    pub fn input_at(&self, id: &str, k: usize) -> [f32; 2] {
        let p = self.place(id);
        let outs = self
            .current()
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map_or(0, |n| self.node_type(n).outputs.len());
        [p[0], p[1] + HEADER + ROW * ((outs + k) as f32 + 0.5)]
    }

    /// What lies under canvas point `p`: the topmost node's socket, value,
    /// title or body, or the canvas.
    pub fn hit(&self, p: [f32; 2]) -> Hit {
        let near = |a: [f32; 2]| (a[0] - p[0]).hypot(a[1] - p[1]) <= SOCKET_REACH;
        // Later nodes draw over earlier ones.
        for n in self.current().nodes.iter().rev() {
            let t = self.node_type(n);
            for k in 0..t.outputs.len() {
                if near(self.output_at(&n.id, k)) {
                    return Hit::Output(n.id.clone(), k);
                }
            }
            for k in 0..t.inputs.len() {
                if near(self.input_at(&n.id, k)) {
                    return Hit::Input(n.id.clone(), k);
                }
            }
            let o = self.place(&n.id);
            if p[0] < o[0]
                || p[0] > o[0] + NODE_WIDTH
                || p[1] < o[1]
                || p[1] > o[1] + self.height(n)
            {
                continue;
            }
            if p[1] < o[1] + HEADER {
                return Hit::Header(n.id.clone());
            }
            let row = ((p[1] - o[1] - HEADER) / ROW) as usize;
            if row >= t.outputs.len()
                && row - t.outputs.len() < t.inputs.len()
                && p[0] > o[0] + NODE_WIDTH * 0.45
            {
                let k = row - t.outputs.len();
                // Linked inputs have no value to type.
                if !matches!(
                    n.inputs.get(&t.inputs[k].0),
                    Some(Input::Link { .. } | Input::Links(_))
                ) {
                    return Hit::Value(n.id.clone(), k);
                }
            }
            return Hit::Body(n.id.clone());
        }
        Hit::Canvas
    }

    /// Every wire on the canvas.
    pub fn wires(&self) -> Vec<Wire> {
        let tree = self.current();
        let mut out = Vec::new();
        for n in &tree.nodes {
            let t = self.node_type(n);
            for (k, (name, _)) in t.inputs.iter().enumerate() {
                for (src, socket) in links_in(n.inputs.get(name)) {
                    let Some(s) = tree.nodes.iter().find(|m| m.id == src) else {
                        continue;
                    };
                    let outs = self.node_type(s).outputs;
                    let j = socket
                        .and_then(|x| outs.iter().position(|o| *o == x))
                        .unwrap_or(0);
                    out.push(Wire {
                        from: (src, j),
                        to: (n.id.clone(), k),
                    });
                }
            }
        }
        out
    }

    /// The wire being dragged, from its socket to the pointer, on the
    /// canvas.
    pub fn loose_wire(&self) -> Option<([f32; 2], [f32; 2])> {
        match &self.drag {
            Some(Drag::Wire { from, to }) => Some((self.output_at(&from.0, from.1), *to)),
            _ => None,
        }
    }

    /// The box being dragged to select, on the canvas.
    pub fn selecting(&self) -> Option<([f32; 2], [f32; 2])> {
        match &self.drag {
            Some(Drag::Select { start, to }) => Some((*start, *to)),
            _ => None,
        }
    }

    // ---- what the host asks --------------------------------------------------

    /// Whether the tree changed since the last call: the host applies the
    /// modifier when it did.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Whether the editor needs drawing again since the last call.
    pub fn needs_redraw(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    /// Evaluates the tree without a scene: for a host that only previews
    /// (the result is also the viewer's, when no viewer is set).
    pub fn evaluate(&mut self) -> Result<Geometry, String> {
        self.redraw = true;
        self.modifier.evaluate()
    }

    /// What the viewer shows: the geometry the viewed output gave in the
    /// last evaluation.
    pub fn viewed(&self) -> Option<Geometry> {
        let (id, k) = self.viewer.as_ref()?;
        let n = self.modifier.tree.nodes.iter().find(|n| &n.id == id)?;
        let socket = self.node_type(n).outputs.get(*k).cloned();
        match self.modifier.cache().output(id, socket.as_deref())? {
            Socket::Geometry(g) => Some((**g).clone()),
            _ => None,
        }
    }

    /// A line about what output `k` of a node gave in the last evaluation:
    /// its geometry's sizes, or its value.
    pub fn summary(&self, id: &str, k: usize) -> Option<String> {
        if !self.path.is_empty() {
            return None;
        }
        let n = self.modifier.tree.nodes.iter().find(|n| n.id == id)?;
        let socket = self.node_type(n).outputs.get(k).cloned();
        Some(match self.modifier.cache().output(id, socket.as_deref())? {
            Socket::Geometry(g) => geometry_summary(g),
            Socket::Field(super::Field::Constant(v)) => value_text(v),
            Socket::Field(_) => "a field: a value per element".into(),
            Socket::Image(p) => format!("an image, {}×{}", p.width, p.height),
            Socket::Data(_) => "a data tree".into(),
        })
    }

    /// The spreadsheet: column names and rows of text for the viewed
    /// geometry's `sheet_domain`, the first [`SHEET_ROWS`].
    pub fn sheet(&self) -> Option<(Vec<String>, Vec<Vec<String>>)> {
        let g = self.viewed()?;
        sheet(&g, self.sheet_domain)
    }

    /// Each node's seconds in the last evaluation, and whether it was
    /// reused; the tree itself only.
    pub fn time_of(&self, id: &str) -> Option<(f64, bool)> {
        if !self.path.is_empty() {
            return None;
        }
        self.modifier
            .stats()
            .iter()
            .find(|s| s.id == id)
            .map(|s| (s.seconds, s.reused))
    }

    /// The node the last evaluation failed at, on the canvas.
    pub fn failed(&self) -> Option<&str> {
        if self.path.is_empty() {
            self.modifier.failed()
        } else {
            None
        }
    }

    // ---- editing --------------------------------------------------------------

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            tree: self.modifier.tree.clone(),
            places: self.places.clone(),
            frames: self.frames.clone(),
        }
    }

    /// Keeps the state before an edit, for undo.
    fn remember(&mut self) {
        let s = self.snapshot();
        self.undo.push(s);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn restore(&mut self, s: Snapshot) {
        // Scene data and materials are the modifier's, not the edit's.
        let (objects, collections) = (
            std::mem::take(&mut self.modifier.tree.objects),
            std::mem::take(&mut self.modifier.tree.collections),
        );
        self.modifier.tree = s.tree;
        self.modifier.tree.objects = objects;
        self.modifier.tree.collections = collections;
        self.places = s.places;
        self.frames = s.frames;
        let nodes: BTreeSet<String> = self.current().nodes.iter().map(|n| n.id.clone()).collect();
        self.selection.retain(|id| nodes.contains(id));
        self.touch();
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            let now = self.snapshot();
            self.redo.push(now);
            self.restore(s);
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            let now = self.snapshot();
            self.undo.push(now);
            self.restore(s);
        }
    }

    fn touch(&mut self) {
        self.changed = true;
        self.redraw = true;
    }

    /// A node of type `kind` at canvas point `at`; its id.
    pub fn add_node(&mut self, kind: &str, at: [f32; 2]) -> String {
        self.remember();
        let id = self.fresh_id(kind);
        self.current_mut().nodes.push(Node {
            id: id.clone(),
            kind: kind.to_string(),
            inputs: BTreeMap::new(),
        });
        let scope = self.scope();
        self.places.entry(scope).or_default().insert(id.clone(), at);
        if self.current().output.is_none() {
            self.current_mut().output = Some((id.clone(), None));
        }
        self.selection = [id.clone()].into();
        self.touch();
        id
    }

    fn fresh_id(&self, kind: &str) -> String {
        let base: String = kind
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        let taken: BTreeSet<&str> = self.current().nodes.iter().map(|n| n.id.as_str()).collect();
        (1..)
            .map(|k| format!("{base}{k}"))
            .find(|id| !taken.contains(id.as_str()))
            .unwrap()
    }

    /// Wires output `k` of `from` into input `j` of `to` — beside the
    /// wires already there for Join Geometry's geometry, instead of the
    /// wire there for any other.
    pub fn connect(&mut self, from: (&str, usize), to: (&str, usize)) -> Result<(), String> {
        if from.0 == to.0 {
            return Err("a node cannot feed itself".into());
        }
        // A cycle: the source already depends on where the wire would go.
        if self.reaches(from.0, to.0) {
            return Err(format!(
                "{} already depends on {}: that wire would make a cycle",
                from.0, to.0
            ));
        }
        let src = self
            .current()
            .nodes
            .iter()
            .find(|n| n.id == from.0)
            .ok_or("no such node")?;
        let socket = self.node_type(src).outputs.get(from.1).cloned();
        let dst = self
            .current()
            .nodes
            .iter()
            .find(|n| n.id == to.0)
            .ok_or("no such node")?;
        let t = self.node_type(dst);
        let (name, _) = t.inputs.get(to.1).cloned().ok_or("no such input")?;
        let many =
            matches!(t.kind.as_str(), "JoinGeometry" | "GeometryToInstance") && name == "Geometry";
        self.remember();
        let link = Input::Link {
            node: from.0.to_string(),
            socket,
        };
        let node = self
            .current_mut()
            .nodes
            .iter_mut()
            .find(|n| n.id == to.0)
            .unwrap();
        let new = match (many, node.inputs.remove(&name)) {
            (true, Some(Input::Links(mut list))) => {
                list.push(link);
                Input::Links(list)
            }
            (true, Some(old @ Input::Link { .. })) => Input::Links(vec![old, link]),
            _ => link,
        };
        node.inputs.insert(name, new);
        self.touch();
        Ok(())
    }

    /// Whether `a` depends on `b` through links.
    fn reaches(&self, a: &str, b: &str) -> bool {
        let tree = self.current();
        let mut stack = vec![a.to_string()];
        let mut seen = BTreeSet::new();
        while let Some(id) = stack.pop() {
            if id == b {
                return true;
            }
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(n) = tree.nodes.iter().find(|n| n.id == id) {
                stack.extend(links_of(n).into_iter().map(|(src, _, _)| src));
            }
        }
        false
    }

    /// Takes the wires off input `k` of a node: the last one, for an input
    /// that has several. Gives where the one taken came from.
    pub fn disconnect(&mut self, id: &str, k: usize) -> Option<(String, usize)> {
        let n = self.current().nodes.iter().find(|n| n.id == id)?;
        let (name, _) = self.node_type(n).inputs.get(k).cloned()?;
        let taken = links_in(n.inputs.get(&name)).pop()?;
        let outs = self
            .current()
            .nodes
            .iter()
            .find(|m| m.id == taken.0)
            .map(|m| self.node_type(m).outputs)
            .unwrap_or_default();
        let j = taken
            .1
            .as_ref()
            .and_then(|s| outs.iter().position(|o| o == s))
            .unwrap_or(0);
        self.remember();
        let node = self
            .current_mut()
            .nodes
            .iter_mut()
            .find(|n| n.id == id)
            .unwrap();
        match node.inputs.remove(&name) {
            Some(Input::Links(mut list)) if list.len() > 1 => {
                list.pop();
                node.inputs.insert(
                    name,
                    if list.len() == 1 {
                        list.pop().unwrap()
                    } else {
                        Input::Links(list)
                    },
                );
            }
            _ => {}
        }
        self.touch();
        Some((taken.0, j))
    }

    /// Sets an input to the value `text` reads as: a number, `[x, y, z]`,
    /// `true`/`false`, `@name` for a group input, a choice by name; empty
    /// for the node's default.
    pub fn set_value(&mut self, id: &str, input: &str, text: &str) {
        self.remember();
        let parsed = parse_input(text);
        if id == PARAMETER {
            match parsed {
                Some(Input::Value(v)) => {
                    self.modifier.tree.group_inputs.insert(input.to_string(), v);
                }
                _ => {
                    self.modifier.tree.group_inputs.remove(input);
                }
            }
        } else if let Some(n) = self.current_mut().nodes.iter_mut().find(|n| n.id == id) {
            match parsed {
                Some(i) => n.inputs.insert(input.to_string(), i),
                None => n.inputs.remove(input),
            };
        }
        self.touch();
    }

    /// Deletes the selected nodes and the wires into them.
    pub fn delete_selected(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.remember();
        let gone = std::mem::take(&mut self.selection);
        let tree = self.current_mut();
        tree.nodes.retain(|n| !gone.contains(&n.id));
        for n in &mut tree.nodes {
            let names: Vec<String> = n.inputs.keys().cloned().collect();
            for name in names {
                let keep = match n.inputs.remove(&name) {
                    Some(Input::Link { node, .. }) if gone.contains(&node) => None,
                    Some(Input::Links(list)) => {
                        let list: Vec<Input> = list
                            .into_iter()
                            .filter(
                                |i| !matches!(i, Input::Link { node, .. } if gone.contains(node)),
                            )
                            .collect();
                        (!list.is_empty()).then_some(Input::Links(list))
                    }
                    other => other,
                };
                if let Some(k) = keep {
                    n.inputs.insert(name, k);
                }
            }
        }
        if tree.output.as_ref().is_some_and(|(o, _)| gone.contains(o)) {
            tree.output = tree.nodes.last().map(|n| (n.id.clone(), None));
        }
        if self.viewer.as_ref().is_some_and(|(v, _)| gone.contains(v)) {
            self.viewer = None;
        }
        let scope = self.scope();
        if let Some(f) = self.frames.get_mut(&scope) {
            for frame in f.iter_mut() {
                frame.nodes.retain(|n| !gone.contains(n));
            }
            f.retain(|frame| !frame.nodes.is_empty());
        }
        self.touch();
    }

    /// The selected nodes as JSON, for [`paste`](Self::paste): a tree of
    /// them, the wires among them, and their places.
    pub fn copy(&mut self) -> Option<String> {
        if self.selection.is_empty() {
            return None;
        }
        let mut t = NodeTree::new();
        t.nodes = self
            .current()
            .nodes
            .iter()
            .filter(|n| self.selection.contains(&n.id))
            .cloned()
            .collect();
        let mut v = json::parse(&t.to_json()).ok()?;
        let mut places = HashMap::new();
        for id in &self.selection {
            let p = self.place(id);
            places.insert(
                id.clone(),
                json::Value::Array(vec![json::Value::number(p[0]), json::Value::number(p[1])]),
            );
        }
        v.as_object_mut()?
            .insert("editor".into(), json::Value::Object(places));
        let text = v.to_json();
        self.clipboard = Some(text.clone());
        Some(text)
    }

    /// Nodes copied (as JSON, or the last copy), new ids given, wires among
    /// them kept, wires to nodes not pasted dropped; placed near the
    /// pointer and selected.
    pub fn paste(&mut self, text: Option<&str>) -> Result<(), String> {
        let text = text
            .map(str::to_string)
            .or_else(|| self.clipboard.clone())
            .ok_or("nothing copied")?;
        let pasted = NodeTree::from_json(&text)?;
        let v = json::parse(&text).map_err(|e| e.to_string())?;
        self.remember();
        let mut rename: HashMap<String, String> = HashMap::new();
        for n in &pasted.nodes {
            let id = self.fresh_id(&n.kind);
            // Reserve it before the next.
            self.current_mut().nodes.push(Node {
                id: id.clone(),
                kind: n.kind.clone(),
                inputs: BTreeMap::new(),
            });
            rename.insert(n.id.clone(), id);
        }
        let origin = pasted
            .nodes
            .iter()
            .filter_map(|n| place_in(&v, &n.id))
            .fold([f32::MAX, f32::MAX], |a, p| {
                [a[0].min(p[0]), a[1].min(p[1])]
            });
        let scope = self.scope();
        let at = self.pointer;
        self.selection.clear();
        for n in &pasted.nodes {
            let id = rename[&n.id].clone();
            let inputs = n
                .inputs
                .iter()
                .filter_map(|(k, i)| Some((k.clone(), relink(i, &rename)?)))
                .collect();
            if let Some(m) = self.current_mut().nodes.iter_mut().find(|m| m.id == id) {
                m.inputs = inputs;
            }
            let p = place_in(&v, &n.id).map_or(at, |p| {
                if origin[0] == f32::MAX {
                    at
                } else {
                    [at[0] + p[0] - origin[0], at[1] + p[1] - origin[1]]
                }
            });
            self.places
                .entry(scope.clone())
                .or_default()
                .insert(id.clone(), p);
            self.selection.insert(id);
        }
        self.touch();
        Ok(())
    }

    /// The selected nodes once more, beside themselves.
    pub fn duplicate(&mut self) {
        if let Some(text) = self.copy() {
            let first = self
                .selection
                .iter()
                .next()
                .map(|id| self.place(id))
                .unwrap_or(self.pointer);
            self.pointer = [first[0] + 30.0, first[1] + 30.0];
            let _ = self.paste(Some(&text));
        }
    }

    /// A frame round the selected nodes, labelled.
    pub fn frame_selected(&mut self, label: &str) {
        if self.selection.is_empty() {
            return;
        }
        self.remember();
        let scope = self.scope();
        self.frames.entry(scope).or_default().push(Frame {
            label: label.to_string(),
            nodes: self.selection.iter().cloned().collect(),
        });
        self.redraw = true;
    }

    /// Makes node `id` the tree's output (its first output).
    pub fn set_output(&mut self, id: &str) {
        self.remember();
        self.current_mut().output = Some((id.to_string(), None));
        self.touch();
    }

    /// Shows output `k` of node `id` in the viewer and spreadsheet.
    pub fn set_viewer(&mut self, id: &str, k: usize) {
        self.viewer = Some((id.to_string(), k));
        self.redraw = true;
    }

    /// Into the group the selected node calls (made if it has none yet).
    pub fn enter_group(&mut self) -> bool {
        let Some(id) = self.selection.iter().next().cloned() else {
            return false;
        };
        let Some(n) = self.current().nodes.iter().find(|n| n.id == id) else {
            return false;
        };
        let key = if n.kind == "Group" { "Group" } else { "Body" };
        if !matches!(
            n.kind.as_str(),
            "Group" | "Repeat" | "ForEachElement" | "Simulation" | "Partition"
        ) {
            return false;
        }
        let name = match n.inputs.get(key) {
            Some(Input::Name(s)) if !s.is_empty() => s.clone(),
            _ => {
                let name = format!("{id}_group");
                self.remember();
                if let Some(m) = self.current_mut().nodes.iter_mut().find(|m| m.id == id) {
                    m.inputs.insert(key.into(), Input::Name(name.clone()));
                }
                name
            }
        };
        self.modifier.tree.groups.entry(name.clone()).or_default();
        self.path.push(name);
        self.selection.clear();
        self.place_missing();
        self.fit_pending = true;
        self.touch();
        true
    }

    /// Out of the group being edited.
    pub fn leave_group(&mut self) -> bool {
        let left = self.path.pop().is_some();
        if left {
            self.selection.clear();
            self.fit_pending = true;
            self.redraw = true;
        }
        left
    }

    /// The palette's matches for what is typed: by name first, then group.
    pub fn palette_matches(&self) -> Vec<&NodeType> {
        let q = self
            .palette
            .as_ref()
            .map(|p| p.query.to_lowercase())
            .unwrap_or_default();
        let mut hits: Vec<(u8, &NodeType)> = self
            .catalogue
            .iter()
            .filter_map(|t| {
                let (k, g) = (t.kind.to_lowercase(), t.group.to_lowercase());
                if q.is_empty() || k.starts_with(&q) {
                    Some((0, t))
                } else if k.contains(&q) {
                    Some((1, t))
                } else if g.contains(&q) {
                    Some((2, t))
                } else {
                    None
                }
            })
            .collect();
        hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.kind.cmp(&b.1.kind)));
        hits.into_iter().map(|(_, t)| t).collect()
    }

    /// Opens the palette at canvas point `at`.
    pub fn open_palette(&mut self, at: [f32; 2]) {
        self.palette = Some(Palette {
            query: String::new(),
            at,
            chosen: 0,
        });
        self.editing = None;
        self.redraw = true;
    }

    // ---- input ----------------------------------------------------------------

    /// The editor's size on the screen: the host's, each time it changes.
    pub fn resize(&mut self, width: f32, height: f32) {
        if self.viewport != [width, height] {
            self.viewport = [width, height];
            self.redraw = true;
        }
        if self.fit_pending {
            self.fit_pending = false;
            self.fit();
        }
    }

    /// Pans and zooms so every node on the canvas shows, beside the panel
    /// and above the spreadsheet; no closer than full size.
    pub fn fit(&mut self) {
        let tree = self.current();
        if tree.nodes.is_empty() {
            return;
        }
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for n in &tree.nodes {
            let p = self.place(&n.id);
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [
                hi[0].max(p[0] + NODE_WIDTH),
                hi[1].max(p[1] + self.height(n)),
            ];
        }
        let margin = 28.0;
        let room = [
            self.viewport[0] - PANEL_WIDTH - 2.0 * margin,
            self.viewport[1]
                - if self.viewer.is_some() {
                    SHEET_HEIGHT
                } else {
                    0.0
                }
                - 2.0 * margin
                - 12.0,
        ];
        let z = (room[0] / (hi[0] - lo[0]))
            .min(room[1] / (hi[1] - lo[1]))
            .clamp(0.25, 1.0);
        self.zoom = z;
        self.pan = [margin - lo[0] * z, margin + 12.0 - lo[1] * z];
        self.redraw = true;
    }

    /// The modifier's parameters as the panel lists them: name and value.
    pub fn parameters(&self) -> Vec<(String, String)> {
        self.modifier
            .inputs()
            .into_iter()
            .map(|i| {
                (
                    i.name,
                    i.value
                        .as_ref()
                        .map(value_text)
                        .unwrap_or_else(|| "—".into()),
                )
            })
            .collect()
    }

    /// A press on the panel or the spreadsheet, not the canvas: what it
    /// does. Gives whether it was there.
    fn press_chrome(&mut self, x: f32, y: f32) -> bool {
        let [w, h] = self.viewport;
        if x >= w - PANEL_WIDTH {
            let row = ((y - PANEL_TITLE) / PANEL_ROW).floor();
            if row >= 0.0
                && let Some((name, _)) = self.parameters().get(row as usize)
            {
                let name = name.clone();
                self.edit_parameter(&name);
            }
            return true;
        }
        if self.viewer.is_some() && y >= h - SHEET_HEIGHT {
            if y < h - SHEET_HEIGHT + SHEET_TAB[1]
                && let Some(&d) = SHEET_DOMAINS.get((x / SHEET_TAB[0]) as usize)
            {
                self.sheet_domain = d;
            }
            return true;
        }
        false
    }

    /// A press at screen point `(x, y)`; `clicks` 2 for a double click.
    pub fn pointer_down(&mut self, x: f32, y: f32, clicks: u32, mods: Mods) {
        let p = self.to_canvas([x, y]);
        self.pointer = p;
        self.redraw = true;
        if let Some(e) = self.editing.take() {
            self.set_value(&e.node, &e.input, &e.text);
        }
        if self.press_chrome(x, y) {
            return;
        }
        if self.palette.is_some() {
            self.palette = None;
            return;
        }
        match self.hit(p) {
            Hit::Output(id, k) => {
                self.drag = Some(Drag::Wire {
                    from: (id, k),
                    to: p,
                })
            }
            Hit::Input(id, k) => {
                // A wire taken off an input goes where the pointer takes it.
                if let Some(from) = self.disconnect(&id, k) {
                    self.drag = Some(Drag::Wire { from, to: p });
                }
            }
            Hit::Value(id, k) => {
                let n = self.current().nodes.iter().find(|n| n.id == id).cloned();
                if let Some(n) = n {
                    let name = self.node_type(&n).inputs[k].0.clone();
                    let text = n.inputs.get(&name).map(input_text).unwrap_or_default();
                    self.editing = Some(Editing {
                        node: id,
                        input: name,
                        text,
                    });
                }
            }
            Hit::Header(id) | Hit::Body(id) => {
                if clicks >= 2
                    && matches!(
                        self.current()
                            .nodes
                            .iter()
                            .find(|n| n.id == id)
                            .map(|n| n.kind.as_str()),
                        Some("Group" | "Repeat" | "ForEachElement" | "Simulation" | "Partition")
                    )
                {
                    self.selection = [id].into();
                    self.enter_group();
                    return;
                }
                if mods.shift {
                    if !self.selection.remove(&id) {
                        self.selection.insert(id.clone());
                    }
                } else if !self.selection.contains(&id) {
                    self.selection = [id.clone()].into();
                }
                let from = self
                    .selection
                    .iter()
                    .map(|s| (s.clone(), self.place(s)))
                    .collect();
                self.drag = Some(Drag::Move {
                    start: p,
                    from,
                    moved: false,
                });
            }
            Hit::Canvas => {
                if clicks >= 2 {
                    self.open_palette(p);
                } else if mods.shift || mods.command() {
                    self.drag = Some(Drag::Select { start: p, to: p });
                } else {
                    self.selection.clear();
                    self.drag = Some(Drag::Pan { last: [x, y] });
                }
            }
        }
    }

    /// The pointer at screen point `(x, y)`, pressed or not.
    pub fn pointer_move(&mut self, x: f32, y: f32) {
        let p = self.to_canvas([x, y]);
        self.pointer = p;
        let scope = self.scope();
        match &mut self.drag {
            Some(Drag::Move { start, from, moved }) => {
                let d = [p[0] - start[0], p[1] - start[1]];
                if !*moved && d[0].hypot(d[1]) > 0.5 {
                    *moved = true;
                    // Undo puts them back where they started.
                    let snapshot = Snapshot {
                        tree: self.modifier.tree.clone(),
                        places: self.places.clone(),
                        frames: self.frames.clone(),
                    };
                    self.undo.push(snapshot);
                    self.redo.clear();
                }
                let from = from.clone();
                let places = self.places.entry(scope).or_default();
                for (id, o) in from {
                    places.insert(id, [o[0] + d[0], o[1] + d[1]]);
                }
            }
            Some(Drag::Wire { to, .. }) => *to = p,
            Some(Drag::Pan { last }) => {
                self.pan = [self.pan[0] + x - last[0], self.pan[1] + y - last[1]];
                *last = [x, y];
            }
            Some(Drag::Select { to, .. }) => *to = p,
            None => {}
        }
        self.redraw = true;
    }

    /// The press let go at screen point `(x, y)`.
    pub fn pointer_up(&mut self, x: f32, y: f32) {
        let p = self.to_canvas([x, y]);
        match self.drag.take() {
            Some(Drag::Wire { from, .. }) => {
                if let Hit::Input(id, k) | Hit::Value(id, k) = self.hit(p) {
                    let _ = self.connect((&from.0, from.1), (&id, k));
                } else if self.wire_input_near(p).is_none() {
                    // Let go on nothing: the wire is dropped.
                }
            }
            Some(Drag::Select { start, to }) => {
                let (lo, hi) = (
                    [start[0].min(to[0]), start[1].min(to[1])],
                    [start[0].max(to[0]), start[1].max(to[1])],
                );
                let inside: Vec<String> = self
                    .current()
                    .nodes
                    .iter()
                    .filter(|n| {
                        let o = self.place(&n.id);
                        o[0] >= lo[0]
                            && o[1] >= lo[1]
                            && o[0] + NODE_WIDTH <= hi[0]
                            && o[1] + self.height(n) <= hi[1]
                    })
                    .map(|n| n.id.clone())
                    .collect();
                self.selection.extend(inside);
            }
            _ => {}
        }
        self.redraw = true;
    }

    fn wire_input_near(&self, p: [f32; 2]) -> Option<(String, usize)> {
        match self.hit(p) {
            Hit::Input(id, k) => Some((id, k)),
            _ => None,
        }
    }

    /// Scrolling: the canvas panned, or zoomed about the pointer with ⌘ or
    /// Ctrl (as a trackpad pinch arrives in a browser).
    pub fn wheel(&mut self, dx: f32, dy: f32, x: f32, y: f32, mods: Mods) {
        if mods.command() {
            self.pinch((-dy * 0.01).exp(), x, y);
        } else {
            self.pan = [self.pan[0] - dx, self.pan[1] - dy];
            self.redraw = true;
        }
    }

    /// A pinch: zoom by `scale` about screen point `(x, y)`.
    pub fn pinch(&mut self, scale: f32, x: f32, y: f32) {
        let z = (self.zoom * scale).clamp(0.2, 3.0);
        let p = self.to_canvas([x, y]);
        self.zoom = z;
        self.pan = [x - p[0] * z, y - p[1] * z];
        self.redraw = true;
    }

    /// A key by its DOM name (`"a"`, `"Backspace"`, `"Enter"`), with the
    /// text it types.
    pub fn key(&mut self, key: &str, text: Option<&str>, mods: Mods) {
        self.redraw = true;
        if let Some(e) = &mut self.editing {
            match key {
                "Enter" | "Tab" => {
                    let e = self.editing.take().unwrap();
                    self.set_value(&e.node, &e.input, &e.text);
                }
                "Escape" => self.editing = None,
                "Backspace" => {
                    e.text.pop();
                }
                _ => {
                    if let Some(t) = text.filter(|_| !mods.command()) {
                        e.text.push_str(t);
                    }
                }
            }
            return;
        }
        if let Some(p) = &mut self.palette {
            match key {
                "Escape" => self.palette = None,
                "Backspace" => {
                    p.query.pop();
                    p.chosen = 0;
                }
                "ArrowDown" => p.chosen += 1,
                "ArrowUp" => p.chosen = p.chosen.saturating_sub(1),
                "Enter" => {
                    let at = p.at;
                    let chosen = p.chosen;
                    let kind = self
                        .palette_matches()
                        .get(chosen)
                        .or(self.palette_matches().last())
                        .map(|t| t.kind.clone());
                    self.palette = None;
                    if let Some(kind) = kind {
                        self.add_node(&kind, at);
                    }
                }
                _ => {
                    if let Some(t) = text.filter(|_| !mods.command()) {
                        p.query.push_str(t);
                        p.chosen = 0;
                    }
                }
            }
            return;
        }
        let k = key.to_lowercase();
        match (k.as_str(), mods.command(), mods.shift) {
            ("z", true, false) => self.undo(),
            ("z", true, true) | ("y", true, _) => self.redo(),
            ("c", true, _) => {
                self.copy();
            }
            ("v", true, _) => {
                let _ = self.paste(None);
            }
            ("d", true, _) => self.duplicate(),
            ("j", true, _) => self.frame_selected("Frame"),
            ("a", false, true) => self.open_palette(self.pointer),
            ("backspace" | "delete" | "x", false, _) => self.delete_selected(),
            ("tab", _, false) => {
                if !self.enter_group() {
                    self.leave_group();
                }
            }
            ("tab", _, true) | ("escape", _, _) => {
                self.leave_group();
            }
            ("o", false, false) => {
                if let Some(id) = self.selection.iter().next().cloned() {
                    self.set_output(&id);
                }
            }
            ("v", false, false) => {
                if let Some(id) = self.selection.iter().next().cloned() {
                    self.set_viewer(&id, 0);
                }
            }
            _ => {}
        }
    }

    /// Starts typing into one of the modifier's parameters.
    pub fn edit_parameter(&mut self, name: &str) {
        let text = self
            .modifier
            .tree
            .group_inputs
            .get(name)
            .map(value_text)
            .unwrap_or_default();
        self.editing = Some(Editing {
            node: PARAMETER.into(),
            input: name.into(),
            text,
        });
        self.redraw = true;
    }
}

/// The links an input holds: each source node and socket.
fn links_in(i: Option<&Input>) -> Vec<(String, Option<String>)> {
    match i {
        Some(Input::Link { node, socket }) => vec![(node.clone(), socket.clone())],
        Some(Input::Links(list)) => list.iter().flat_map(|x| links_in(Some(x))).collect(),
        _ => Vec::new(),
    }
}

/// Every link into a node: source, socket, input name.
fn links_of(n: &Node) -> Vec<(String, Option<String>, String)> {
    n.inputs
        .iter()
        .flat_map(|(name, i)| {
            links_in(Some(i))
                .into_iter()
                .map(move |(s, k)| (s, k, name.clone()))
        })
        .collect()
}

/// An input with its links renamed by `rename`; links to nodes not in it
/// dropped.
fn relink(i: &Input, rename: &HashMap<String, String>) -> Option<Input> {
    match i {
        Input::Link { node, socket } => rename.get(node).map(|n| Input::Link {
            node: n.clone(),
            socket: socket.clone(),
        }),
        Input::Links(list) => {
            let list: Vec<Input> = list.iter().filter_map(|x| relink(x, rename)).collect();
            (!list.is_empty()).then_some(Input::Links(list))
        }
        other => Some(other.clone()),
    }
}

fn place_in(v: &json::Value, id: &str) -> Option<[f32; 2]> {
    let a = v.get("editor")?.get(id)?.as_array()?;
    Some([a.first()?.as_f32()?, a.get(1)?.as_f32()?])
}

/// What `text` sets an input to (`None`: the default).
pub fn parse_input(text: &str) -> Option<Input> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(g) = t.strip_prefix('@') {
        return Some(Input::Group(g.trim().to_string()));
    }
    match t {
        "true" => return Some(Input::Value(Value::Bool(true))),
        "false" => return Some(Input::Value(Value::Bool(false))),
        _ => {}
    }
    if let Some(inner) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let xs: Option<Vec<f32>> = inner.split(',').map(|x| x.trim().parse().ok()).collect();
        if let Some(xs) = xs {
            return Some(Input::Value(match xs.as_slice() {
                [x, y, z] => Value::Vector(Vector3::new(*x, *y, *z)),
                [r, g, b, a] => Value::Color([*r, *g, *b, *a]),
                [x] => Value::Float(*x),
                _ => return Some(Input::Name(t.to_string())),
            }));
        }
    }
    if let Ok(i) = t.parse::<i32>() {
        return Some(Input::Value(Value::Int(i)));
    }
    if let Ok(f) = t.parse::<f32>() {
        return Some(Input::Value(Value::Float(f)));
    }
    Some(Input::Name(t.to_string()))
}

/// An input as the text that would set it.
pub fn input_text(i: &Input) -> String {
    match i {
        Input::Value(v) => value_text(v),
        Input::Name(n) => n.clone(),
        Input::Group(g) => format!("@{g}"),
        Input::List(rows) => format!("{} rows", rows.len()),
        Input::Link { .. } | Input::Links(_) => String::new(),
    }
}

/// A value as text.
pub fn value_text(v: &Value) -> String {
    let f = |x: f32| {
        let s = format!("{x:.3}");
        let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
        if s == "-0" {
            "0".into()
        } else {
            s
        }
    };
    match *v {
        Value::Float(x) => f(x),
        Value::Int(i) => i.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Vector(p) => format!("[{}, {}, {}]", f(p.x), f(p.y), f(p.z)),
        Value::Color(c) => format!("[{}, {}, {}, {}]", f(c[0]), f(c[1]), f(c[2]), f(c[3])),
        Value::Rotation(_) => {
            let e = v.as_vector();
            format!("rotation [{}, {}, {}]", f(e.x), f(e.y), f(e.z))
        }
    }
}

/// A geometry's sizes in a line.
pub fn geometry_summary(g: &Geometry) -> String {
    let mut parts = Vec::new();
    if let Some(m) = &g.mesh {
        parts.push(format!(
            "mesh: {} points, {} faces",
            m.positions.len(),
            m.faces_len()
        ));
    }
    if let Some(c) = &g.curves {
        parts.push(format!(
            "curves: {} in {} points",
            c.curves_len(),
            c.positions.len()
        ));
    }
    if let Some(p) = &g.points {
        parts.push(format!("points: {}", p.positions.len()));
    }
    if let Some(i) = &g.instances {
        parts.push(format!("instances: {}", i.len()));
    }
    if g.volume.is_some() {
        parts.push("a volume".into());
    }
    if parts.is_empty() {
        "empty geometry".into()
    } else {
        parts.join("; ")
    }
}

/// A geometry's `domain` as a table: the position (where the domain has
/// one) and each attribute, the first [`SHEET_ROWS`] rows.
pub fn sheet(g: &Geometry, domain: Domain) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    use super::geometry::Column;
    let (positions, attrs): (Option<Vec<Vector3>>, Vec<(String, Column)>) = match domain {
        Domain::Point => {
            if let Some(m) = &g.mesh {
                (
                    Some(m.positions.to_vec()),
                    m.point_attributes
                        .iter()
                        .map(|(k, c)| (k.clone(), c.clone()))
                        .collect(),
                )
            } else if let Some(p) = &g.points {
                (
                    Some(p.positions.to_vec()),
                    p.attributes
                        .iter()
                        .map(|(k, c)| (k.clone(), c.clone()))
                        .collect(),
                )
            } else if let Some(c) = &g.curves {
                (
                    Some(c.positions.to_vec()),
                    c.point_attributes
                        .iter()
                        .map(|(k, c)| (k.clone(), c.clone()))
                        .collect(),
                )
            } else {
                return None;
            }
        }
        Domain::Face => (
            None,
            g.mesh
                .as_ref()?
                .face_attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.clone()))
                .collect(),
        ),
        Domain::Corner => (
            None,
            g.mesh
                .as_ref()?
                .corner_attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.clone()))
                .collect(),
        ),
        Domain::Curve => (
            None,
            g.curves
                .as_ref()?
                .curve_attributes
                .iter()
                .map(|(k, c)| (k.clone(), c.clone()))
                .collect(),
        ),
        Domain::Instance => {
            let i = g.instances.as_ref()?;
            (
                Some(
                    i.transforms
                        .iter()
                        .map(|m| Vector3::new(m.elements[12], m.elements[13], m.elements[14]))
                        .collect(),
                ),
                i.attributes
                    .iter()
                    .map(|(k, c)| (k.clone(), c.clone()))
                    .collect(),
            )
        }
        Domain::Edge => return None,
    };
    let n = positions
        .as_ref()
        .map(|p| p.len())
        .or_else(|| attrs.first().map(|(_, c)| c.len()))
        .unwrap_or(0);
    let mut cols = vec!["#".to_string()];
    if positions.is_some() {
        cols.push("position".into());
    }
    cols.extend(attrs.iter().map(|(k, _)| k.clone()));
    let rows = (0..n.min(SHEET_ROWS))
        .map(|i| {
            let mut r = vec![i.to_string()];
            if let Some(p) = &positions {
                r.push(value_text(&Value::Vector(p[i])));
            }
            r.extend(attrs.iter().map(|(_, c)| {
                if i < c.len() {
                    value_text(&c.get(i))
                } else {
                    String::new()
                }
            }));
            r
        })
        .collect();
    Some((cols, rows))
}

#[cfg(test)]
mod tests;
