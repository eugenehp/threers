//! Evaluating a tree again after an edit: only the nodes the edit reaches
//! run.
//!
//! An [`EvalCache`] keeps each node's outputs from the last evaluation
//! under a *signature*: a hash of the node's type, its values, the groups
//! and fonts it uses and the signatures of the nodes it links from. On the
//! next evaluation a node whose signature has not changed gives its kept
//! outputs and does not run; one that has, and everything after it, runs
//! again. Moving a slider on a group input re-runs the nodes that read it
//! and those downstream, nothing else.
//!
//! Geometry given to the tree ([`NodeTree::evaluate_with_cached`]) is known
//! by its arrays' identities ([`Geometry::fingerprint`]): arrays are shared
//! until written, so the same arrays are the same values. The cache holds
//! what it was given, so those arrays stay alive and their identities
//! cannot be reused by others.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::{Eval, Input, Node, NodeTree, Outputs, Socket};
use crate::geometry_nodes::geometry::{Geometry, Value};

/// What one node cost in an evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeStats {
    pub id: String,
    /// The node's type, as in the tree.
    pub kind: String,
    /// How long it ran (0 when reused).
    pub seconds: f64,
    /// Whether its outputs came from the last evaluation rather than a run.
    pub reused: bool,
}

/// What an evaluation reports as it goes: each node's cost, and the node
/// that failed.
#[derive(Default)]
pub(super) struct Report {
    pub stats: Vec<NodeStats>,
    pub failed: Option<String>,
}

/// A tree's node outputs from its last evaluation, kept to evaluate it
/// again after an edit (see the module docs). One cache serves one
/// tree; node ids are its keys.
#[derive(Default)]
pub struct EvalCache {
    entries: HashMap<String, (u64, Outputs)>,
    /// The geometry the last evaluation was given, held so the arrays its
    /// fingerprints name stay alive.
    held: Vec<Geometry>,
    stats: Vec<NodeStats>,
    failed: Option<String>,
}

impl EvalCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Each node the last evaluation needed, in the order it ran or was
    /// reused, with what it cost.
    pub fn stats(&self) -> &[NodeStats] {
        &self.stats
    }

    /// The node the last evaluation failed at, if it failed at one.
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Node `id`'s output `socket` (`None`: its first) from the last
    /// evaluation — what a viewer or a spreadsheet shows for it.
    pub fn output(&self, id: &str, socket: Option<&str>) -> Option<&Socket> {
        let (_, outputs) = self.entries.get(id)?;
        match socket {
            Some(s) => outputs.iter().find(|(k, _)| k == s).map(|(_, v)| v),
            None => outputs.first().map(|(_, v)| v),
        }
    }

    /// How many nodes' outputs are kept.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Forgets everything: the next evaluation runs every node.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// A signature no other will equal: for what has no identity to hash.
fn unique() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut h = DefaultHasher::new();
    ("unique", NEXT.fetch_add(1, Ordering::Relaxed)).hash(&mut h);
    h.finish()
}

fn hash_value(v: &Value, h: &mut DefaultHasher) {
    match *v {
        Value::Float(x) => (0u8, x.to_bits()).hash(h),
        Value::Int(i) => (1u8, i).hash(h),
        Value::Bool(b) => (2u8, b).hash(h),
        Value::Vector(p) => (3u8, p.x.to_bits(), p.y.to_bits(), p.z.to_bits()).hash(h),
        Value::Color(c) => (4u8, c.map(f32::to_bits)).hash(h),
        Value::Rotation(q) => (5u8, [q.x, q.y, q.z, q.w].map(f32::to_bits)).hash(h),
    }
}

/// Node types that call a group: their signature includes the groups'.
const CALLS_GROUP: [&str; 5] = [
    "Group",
    "Repeat",
    "Simulation",
    "ForEachElement",
    "Partition",
];
/// Node types that read the scene or the material names: their signature
/// includes those.
const READS_SCENE: [&str; 4] = [
    "ObjectInfo",
    "CollectionInfo",
    "SetMaterial",
    "MaterialSelection",
];

/// What a group input given as a socket hashes as: geometry by its arrays,
/// a value by itself, anything else as nothing seen before.
fn hash_socket(s: &Socket, h: &mut DefaultHasher) {
    match s {
        Socket::Geometry(g) => (6u8, g.fingerprint().unwrap_or_else(unique)).hash(h),
        Socket::Field(crate::geometry_nodes::Field::Constant(v)) => {
            7u8.hash(h);
            hash_value(v, h);
        }
        _ => unique().hash(h),
    }
}

/// The scene a tree reads — its objects, collections and material names —
/// as one hash.
fn scene_signature(tree: &NodeTree) -> u64 {
    let mut h = DefaultHasher::new();
    let object = |o: &super::SceneObject, h: &mut DefaultHasher| {
        (
            &o.name,
            o.geometry.fingerprint().unwrap_or_else(unique),
            o.world.elements.map(f32::to_bits),
            o.relative.elements.map(f32::to_bits),
        )
            .hash(h);
    };
    for (name, o) in &tree.objects {
        name.hash(&mut h);
        object(o, &mut h);
    }
    for (name, list) in &tree.collections {
        (name, list.len()).hash(&mut h);
        for o in list {
            object(o, &mut h);
        }
    }
    tree.materials.hash(&mut h);
    h.finish()
}

/// What a node's signature is made of besides the node itself.
struct Context<'a> {
    sigs: &'a HashMap<String, u64>,
    given: &'a std::collections::BTreeMap<String, Socket>,
    groups: u64,
    scene: u64,
}

fn signature(tree: &NodeTree, node: &Node, cx: &Context) -> u64 {
    fn input(tree: &NodeTree, i: &Input, cx: &Context, h: &mut DefaultHasher) {
        let sigs = cx.sigs;
        match i {
            Input::Value(v) => {
                0u8.hash(h);
                hash_value(v, h);
            }
            Input::Name(n) => (1u8, n).hash(h),
            Input::Link { node, socket } => {
                // A link to a node not yet signed (it failed, or is
                // missing) can match nothing.
                (2u8, sigs.get(node).copied().unwrap_or_else(unique), socket).hash(h);
            }
            Input::Links(list) => {
                (3u8, list.len()).hash(h);
                for x in list {
                    input(tree, x, cx, h);
                }
            }
            Input::Group(g) => {
                (4u8, g).hash(h);
                match (cx.given.get(g), tree.group_inputs.get(g)) {
                    (Some(s), _) => hash_socket(s, h),
                    (None, Some(v)) => hash_value(v, h),
                    (None, None) => 0u8.hash(h),
                }
            }
            Input::List(rows) => {
                (5u8, rows.len()).hash(h);
                for r in rows {
                    r.iter().map(|x| x.to_bits()).collect::<Vec<_>>().hash(h);
                }
            }
        }
    }
    let mut h = DefaultHasher::new();
    node.kind.hash(&mut h);
    for (name, i) in &node.inputs {
        name.hash(&mut h);
        input(tree, i, cx, &mut h);
    }
    if CALLS_GROUP.contains(&node.kind.as_str()) {
        cx.groups.hash(&mut h);
    }
    if READS_SCENE.contains(&node.kind.as_str()) {
        cx.scene.hash(&mut h);
    }
    if node.kind == "StringToCurves" {
        for (name, font) in &tree.fonts {
            (name, Arc::as_ptr(font) as usize).hash(&mut h);
        }
    }
    h.finish()
}

impl NodeTree {
    /// [`evaluate`](Self::evaluate), reusing what `cache` kept from the last
    /// evaluation of this tree for every node an edit has not reached.
    pub fn evaluate_cached(&self, cache: &mut EvalCache) -> Result<Geometry, String> {
        self.evaluate_with_cached(&[], cache)
    }

    /// [`evaluate_with`](Self::evaluate_with), reusing what `cache` kept
    /// (see [`evaluate_cached`](Self::evaluate_cached)).
    pub fn evaluate_with_cached(
        &self,
        geometry: &[(String, Geometry)],
        cache: &mut EvalCache,
    ) -> Result<Geometry, String> {
        self.evaluate_given_cached(&std::collections::BTreeMap::new(), geometry, cache)
    }

    /// The tree evaluated as a modifier evaluates it: its group inputs
    /// `given` as sockets — the object's own geometry as `"Geometry"`, as
    /// Blender's Group Input gives it, and values for the rest — reusing
    /// what `cache` kept (see [`evaluate_cached`](Self::evaluate_cached)).
    pub fn evaluate_given_cached(
        &self,
        given: &std::collections::BTreeMap<String, Socket>,
        geometry: &[(String, Geometry)],
        cache: &mut EvalCache,
    ) -> Result<Geometry, String> {
        let (node, socket) = self.output.clone().ok_or("the tree has no output")?;
        let mut run: HashMap<String, Outputs> = HashMap::new();
        let mut sigs: HashMap<String, u64> = HashMap::new();
        for (id, g) in &self.bakes {
            run.insert(
                id.clone(),
                vec![(
                    "Geometry".to_string(),
                    Socket::Geometry(Box::new((**g).clone())),
                )],
            );
            let mut h = DefaultHasher::new();
            ("bake", Arc::as_ptr(g) as usize).hash(&mut h);
            sigs.insert(id.clone(), h.finish());
        }
        for (id, g) in geometry {
            run.insert(
                id.clone(),
                vec![(
                    "Geometry".to_string(),
                    Socket::Geometry(Box::new(g.clone())),
                )],
            );
            sigs.insert(id.clone(), g.fingerprint().unwrap_or_else(unique));
        }
        let groups = {
            let mut h = DefaultHasher::new();
            for (name, g) in &self.groups {
                (name, g.to_json()).hash(&mut h);
            }
            h.finish()
        };
        let report = RefCell::new(Report::default());
        let eval = Eval {
            tree: self,
            groups: &self.groups,
            given,
            depth: 0,
            sim: None,
            root: self,
            path: String::new(),
            report: Some(&report),
        };
        let order = eval.order(&node, &run)?;
        // Signed in order, each after the nodes it links from; those whose
        // signature is unchanged give what they gave last time.
        let scene = scene_signature(self);
        let mut reused = Vec::new();
        for n in &order {
            let sig = signature(
                self,
                n,
                &Context {
                    sigs: &sigs,
                    given,
                    groups,
                    scene,
                },
            );
            sigs.insert(n.id.clone(), sig);
            if let Some((old, outputs)) = cache.entries.get(&n.id)
                && *old == sig
            {
                run.insert(n.id.clone(), outputs.clone());
                reused.push(NodeStats {
                    id: n.id.clone(),
                    kind: n.kind.clone(),
                    seconds: 0.0,
                    reused: true,
                });
            }
        }
        let result = eval.socket(&node, socket.as_deref(), &mut run);
        let Report { stats, failed } = report.into_inner();
        // Keep every node this evaluation signed and has outputs for — even
        // when a later one failed, those are right — and forget the rest.
        let wanted: HashSet<&str> = order.iter().map(|n| n.id.as_str()).collect();
        cache.entries.retain(|id, _| wanted.contains(id.as_str()));
        for n in &order {
            if let Some(outputs) = run.remove(&n.id) {
                cache.entries.insert(n.id.clone(), (sigs[&n.id], outputs));
            }
        }
        cache.held = geometry.iter().map(|(_, g)| g.clone()).collect();
        cache.held.extend(given.values().filter_map(|s| match s {
            Socket::Geometry(g) => Some((**g).clone()),
            _ => None,
        }));
        cache
            .held
            .extend(self.objects.values().map(|o| o.geometry.clone()));
        cache.held.extend(
            self.collections
                .values()
                .flatten()
                .map(|o| o.geometry.clone()),
        );
        let place: HashMap<&str, usize> = order
            .iter()
            .enumerate()
            .map(|(k, n)| (n.id.as_str(), k))
            .collect();
        let mut all = reused;
        all.extend(stats);
        all.sort_by_key(|s| place.get(s.id.as_str()).copied().unwrap_or(usize::MAX));
        cache.stats = all;
        cache.failed = failed;
        super::geometry_of(result?, &node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry_nodes::{nodes, Input};

    /// grid → noise lift → transform → store index; a group input sets the
    /// transform's height.
    fn tree() -> NodeTree {
        let mut t = NodeTree::from_json(
            r#"{"nodes": [
                {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 2, "Size Y": 2, "Vertices X": 30, "Vertices Y": 30}},
                {"id": "n", "type": "NoiseTexture", "inputs": {"Scale": 3}},
                {"id": "nrm", "type": "Normal"},
                {"id": "off", "type": "VectorMath", "inputs": {"Operation": "Multiply", "A": {"node": "nrm"}, "B": {"node": "n"}}},
                {"id": "lift", "type": "SetPosition", "inputs": {"Geometry": {"node": "grid"}, "Offset": {"node": "off"}}},
                {"id": "move", "type": "SetPosition", "inputs": {"Geometry": {"node": "lift"}, "Offset": {"group": "Height"}}},
                {"id": "idx", "type": "Index"},
                {"id": "store", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "move"}, "Name": "k", "Value": {"node": "idx"}}}
            ], "output": {"node": "store"}}"#,
        )
        .unwrap();
        t.group_inputs.insert(
            "Height".into(),
            Value::Vector(crate::math::Vector3::new(0.0, 1.0, 0.0)),
        );
        t
    }

    fn ran(c: &EvalCache) -> Vec<&str> {
        c.stats()
            .iter()
            .filter(|s| !s.reused)
            .map(|s| s.id.as_str())
            .collect()
    }

    #[test]
    fn unchanged_tree_runs_nothing() {
        let t = tree();
        let mut c = EvalCache::new();
        let first = t.evaluate_cached(&mut c).unwrap();
        assert_eq!(first, t.evaluate().unwrap());
        assert!(
            ran(&c).contains(&"grid") && ran(&c).contains(&"store"),
            "{:?}",
            ran(&c)
        );
        let again = t.evaluate_cached(&mut c).unwrap();
        assert_eq!(again, first);
        assert!(ran(&c).is_empty(), "ran {:?}", ran(&c));
    }

    #[test]
    fn an_edit_runs_the_node_and_what_follows() {
        let mut t = tree();
        let mut c = EvalCache::new();
        t.evaluate_cached(&mut c).unwrap();
        // The noise's scale: the noise and everything after it.
        t.nodes
            .iter_mut()
            .find(|n| n.id == "n")
            .unwrap()
            .inputs
            .insert("Scale".into(), Input::Value(Value::Float(4.0)));
        let g = t.evaluate_cached(&mut c).unwrap();
        assert_eq!(g, t.evaluate().unwrap());
        let mut r = ran(&c);
        r.sort();
        assert_eq!(r, ["lift", "move", "n", "off", "store"]);
        // A group input: only the node reading it and those after.
        t.group_inputs.insert(
            "Height".into(),
            Value::Vector(crate::math::Vector3::new(0.0, 2.0, 0.0)),
        );
        let g = t.evaluate_cached(&mut c).unwrap();
        assert_eq!(g, t.evaluate().unwrap());
        let mut r = ran(&c);
        r.sort();
        assert_eq!(r, ["move", "store"]);
    }

    #[test]
    fn given_geometry_is_known_by_its_arrays() {
        let t = NodeTree::from_json(
            r#"{"nodes": [
                {"id": "ground", "type": "Group"},
                {"id": "up", "type": "SetPosition", "inputs": {"Geometry": {"node": "ground"}, "Offset": [0, 1, 0]}}
            ], "output": {"node": "up"}}"#,
        )
        .unwrap();
        let mut c = EvalCache::new();
        let mut ground = nodes::mesh_grid(1.0, 1.0, 4, 4);
        t.evaluate_with_cached(&[("ground".into(), ground.clone())], &mut c)
            .unwrap();
        // A clone shares the arrays: nothing runs.
        t.evaluate_with_cached(&[("ground".into(), ground.clone())], &mut c)
            .unwrap();
        assert!(ran(&c).is_empty(), "ran {:?}", ran(&c));
        // Written, it is other geometry.
        ground.mesh.as_mut().unwrap().positions[0].y = 5.0;
        let g = t
            .evaluate_with_cached(&[("ground".into(), ground.clone())], &mut c)
            .unwrap();
        assert_eq!(ran(&c), ["up"]);
        assert_eq!(g.mesh.unwrap().positions[0].y, 6.0);
    }

    #[test]
    fn a_failure_names_its_node_and_keeps_the_rest() {
        let mut t = tree();
        t.nodes
            .iter_mut()
            .find(|n| n.id == "move")
            .unwrap()
            .inputs
            .insert(
                "Geometry".into(),
                Input::Link {
                    node: "lift".into(),
                    socket: Some("Nope".into()),
                },
            );
        let mut c = EvalCache::new();
        assert!(t.evaluate_cached(&mut c).is_err());
        assert_eq!(c.failed(), Some("move"));
        // What ran before the failure is kept: fixing it runs from there.
        assert!(c.output("lift", None).is_some());
        t.nodes
            .iter_mut()
            .find(|n| n.id == "move")
            .unwrap()
            .inputs
            .insert(
                "Geometry".into(),
                Input::Link {
                    node: "lift".into(),
                    socket: None,
                },
            );
        t.evaluate_cached(&mut c).unwrap();
        assert_eq!(c.failed(), None);
        let mut r = ran(&c);
        r.sort();
        assert_eq!(r, ["move", "store"]);
    }
}
