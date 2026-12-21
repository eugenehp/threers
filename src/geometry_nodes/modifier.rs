//! A node tree on a scene object, as Blender's Geometry Nodes modifier: the
//! object's own mesh goes in as the group input `"Geometry"`, the tree's
//! result comes out as the object's mesh, and the tree's group inputs are
//! the modifier's parameters, set from code, an inspector or an animation.
//!
//! The modifier only edits the [`Scene`], so it draws the same on every
//! renderer threers has — wgpu natively and in the browser, Metal on macOS,
//! iOS and visionOS. Each [`apply`](GeometryNodesModifier::apply):
//!
//! * fills the tree's scene data from the scene: the objects Object Info
//!   names and the collections (a group object's children) Collection Info
//!   names, each in its own space and relative to this object;
//! * gives the group inputs `"Frame"` and `"Time"` the modifier's frame and
//!   time when the tree reads them;
//! * evaluates through an [`EvalCache`], so a parameter change runs only
//!   the nodes after it;
//! * and, only when the result changed, writes it back: the mesh (each
//!   `material_index` drawn with the material the tree's `materials` name,
//!   from [`materials`](GeometryNodesModifier::materials); the object's own
//!   material where none is named), instances as GPU-instanced children,
//!   curves as line segments, points as points, volumes as ray-marched
//!   boxes. An unchanged result leaves the scene as it is, so renderers keep
//!   what they uploaded.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::geometry::{Curves, Geometry, Value};
use super::nodes::{mesh_from_buffer_geometry, realize_instances};
use super::tree::{EvalCache, Input, NodeStats, NodeTree, SceneObject, Socket};
use crate::core::{
    BufferAttribute, BufferGeometry, InstancedMesh, LineSegments, Mesh, Object3D, ObjectId,
    ObjectKind, Points,
};
use crate::materials::{LineBasicMaterial, Material, PointsMaterial};
use crate::math::Matrix4;
use crate::scene::Scene;

/// The object's geometry before the tree changed it.
struct Base {
    geometry: Geometry,
    material: Arc<Material>,
}

/// What the last apply left in the scene.
struct Applied {
    fingerprint: Option<u64>,
    children: Vec<ObjectId>,
}

/// One of the modifier's parameters: a group input of its tree.
#[derive(Debug, Clone, PartialEq)]
pub struct ModifierInput {
    pub name: String,
    /// Its value, or `None` where the tree reads it and nothing sets it.
    pub value: Option<Value>,
}

/// A node tree applied to a scene object (see the [module docs](self)).
pub struct GeometryNodesModifier {
    pub tree: NodeTree,
    /// Materials by the names in the tree's `materials`, for faces that
    /// Set Material gave one.
    pub materials: BTreeMap<String, Arc<Material>>,
    /// Given to the group input `"Frame"`, if the tree reads it.
    pub frame: f32,
    /// Given to the group input `"Time"` (seconds), if the tree reads it.
    pub time: f32,
    cache: EvalCache,
    base: Option<Base>,
    /// Scene meshes converted to node geometry, by their buffer: held so
    /// an unchanged object converts once and keeps its identity.
    converted: HashMap<usize, (Arc<BufferGeometry>, Geometry)>,
    applied: Option<Applied>,
}

impl GeometryNodesModifier {
    pub fn new(tree: NodeTree) -> Self {
        Self {
            tree,
            materials: BTreeMap::new(),
            frame: 0.0,
            time: 0.0,
            cache: EvalCache::new(),
            base: None,
            converted: HashMap::new(),
            applied: None,
        }
    }

    /// Sets a parameter: the group input `name`.
    pub fn set_input(&mut self, name: &str, value: Value) {
        self.tree.group_inputs.insert(name.to_string(), value);
    }

    /// The parameters: the tree's group inputs with values, then those its
    /// nodes read that have none — `"Geometry"`, `"Frame"` and `"Time"`,
    /// which the modifier gives, left out.
    pub fn inputs(&self) -> Vec<ModifierInput> {
        let mut out: Vec<ModifierInput> = self
            .tree
            .group_inputs
            .iter()
            .map(|(k, v)| ModifierInput {
                name: k.clone(),
                value: Some(*v),
            })
            .collect();
        for name in group_reads(&self.tree) {
            if !self.tree.group_inputs.contains_key(&name)
                && !["Geometry", "Frame", "Time"].contains(&name.as_str())
                && !out.iter().any(|i| i.name == name)
            {
                out.push(ModifierInput { name, value: None });
            }
        }
        out
    }

    /// What each node cost in the last apply, and which were reused.
    pub fn stats(&self) -> &[NodeStats] {
        self.cache.stats()
    }

    /// The node the last apply failed at.
    pub fn failed(&self) -> Option<&str> {
        self.cache.failed()
    }

    /// The node outputs the last apply kept: what a viewer shows.
    pub fn cache(&self) -> &EvalCache {
        &self.cache
    }

    /// Evaluates the tree without a scene object — its `"Geometry"` input
    /// the object's last geometry, or none — through the same cache: what
    /// an editor previews.
    pub fn evaluate(&mut self) -> Result<Geometry, String> {
        let mut given = BTreeMap::new();
        let base = self
            .base
            .as_ref()
            .map(|b| b.geometry.clone())
            .unwrap_or_default();
        given.insert("Geometry".to_string(), Socket::Geometry(Box::new(base)));
        self.tree
            .evaluate_given_cached(&given, &[], &mut self.cache)
    }

    /// Forgets the object's original geometry: the next apply reads it from
    /// the object again (after the object's mesh was replaced by hand).
    pub fn reset_base(&mut self) {
        self.base = None;
    }

    /// Evaluates the tree on object `id` and writes the result into the
    /// scene. Gives whether the scene changed; an error leaves it as it was.
    pub fn apply(&mut self, scene: &mut Scene, id: ObjectId) -> Result<bool, String> {
        scene.update_world();
        let target = scene.get(id).ok_or("no such object")?;
        let target_world = target.matrix_world;
        if self.base.is_none() {
            let base = match &target.kind {
                ObjectKind::Mesh(m) => Base {
                    geometry: self.convert(&m.geometry),
                    material: m.material.clone(),
                },
                _ => Base {
                    geometry: Geometry::default(),
                    material: Arc::new(Material::Standard(Default::default())),
                },
            };
            self.base = Some(base);
        }
        self.fill_scene(scene, id, &target_world);
        let reads = group_reads(&self.tree);
        let mut given: BTreeMap<String, Socket> = BTreeMap::new();
        given.insert(
            "Geometry".into(),
            Socket::Geometry(Box::new(self.base.as_ref().unwrap().geometry.clone())),
        );
        for (name, v) in [("Frame", self.frame), ("Time", self.time)] {
            if reads.contains(name) && !self.tree.group_inputs.contains_key(name) {
                given.insert(name.into(), Socket::Field(super::Field::from(v)));
            }
        }
        let out = self
            .tree
            .evaluate_given_cached(&given, &[], &mut self.cache)?;
        let fingerprint = out.fingerprint();
        if let Some(a) = &self.applied
            && fingerprint.is_some()
            && a.fingerprint == fingerprint
        {
            return Ok(false);
        }
        self.write(scene, id, &out, fingerprint);
        Ok(true)
    }

    /// A scene mesh as node geometry, converted once per buffer.
    fn convert(&mut self, g: &Arc<BufferGeometry>) -> Geometry {
        let key = Arc::as_ptr(g) as usize;
        if let Some((held, geo)) = self.converted.get(&key) {
            // The same buffer, not one freed and made again at its address.
            if Arc::ptr_eq(held, g) && held.geometry_version == g.geometry_version {
                return geo.clone();
            }
        }
        let geo = Geometry::from_mesh(mesh_from_buffer_geometry(g));
        self.converted.insert(key, (g.clone(), geo.clone()));
        geo
    }

    /// The tree's objects and collections, from the scene.
    fn fill_scene(&mut self, scene: &Scene, id: ObjectId, target_world: &Matrix4) {
        let (objects, collections) = scene_reads(&self.tree);
        let inverse = target_world.invert();
        let take = |this: &mut Self, oid: ObjectId| -> Option<SceneObject> {
            let o = scene.get(oid)?;
            let geometry = match &o.kind {
                ObjectKind::Mesh(m) => this.convert(&m.geometry),
                _ => Geometry::default(),
            };
            Some(SceneObject {
                name: o.name.clone(),
                geometry,
                world: o.matrix_world,
                relative: inverse.multiply(&o.matrix_world),
            })
        };
        let find = |name: &str| {
            scene
                .arena
                .get_object_by_name(scene.root, name)
                .filter(|&o| o != id)
        };
        let mut found = BTreeMap::new();
        for name in objects {
            if let Some(o) = find(&name).and_then(|o| take(self, o)) {
                found.insert(name, o);
            }
        }
        let mut groups = BTreeMap::new();
        for name in collections {
            if let Some(c) = find(&name) {
                let children = scene.get(c).map(|o| o.children.clone()).unwrap_or_default();
                groups.insert(
                    name,
                    children
                        .into_iter()
                        .filter(|&o| o != id)
                        .filter_map(|o| take(self, o))
                        .collect(),
                );
            }
        }
        self.tree.objects = found;
        self.tree.collections = groups;
    }

    /// The result into the scene: the object's mesh, and children for the
    /// rest, replacing what the last apply made.
    fn write(&mut self, scene: &mut Scene, id: ObjectId, out: &Geometry, fingerprint: Option<u64>) {
        if let Some(a) = self.applied.take() {
            for c in a.children {
                scene.arena.remove_subtree(c);
            }
        }
        let material = self.base.as_ref().unwrap().material.clone();
        let mesh_only = Geometry {
            mesh: out.mesh.clone(),
            ..Default::default()
        };
        let kind = if out.mesh.as_ref().is_some_and(|m| m.faces_len() > 0) {
            let buffer = Arc::new(mesh_only.to_buffer_geometry());
            if buffer.groups.len() > 1
                || out
                    .mesh
                    .as_ref()
                    .is_some_and(|m| m.face_attributes.contains_key("material_index"))
            {
                // Each material index its named material, or the object's.
                let count = buffer
                    .groups
                    .iter()
                    .map(|g| g.material_index as usize + 1)
                    .max()
                    .unwrap_or(1)
                    .max(self.tree.materials.len());
                let list = (0..count)
                    .map(|k| {
                        self.tree
                            .materials
                            .get(k)
                            .and_then(|n| self.materials.get(n))
                            .cloned()
                            .unwrap_or_else(|| material.clone())
                    })
                    .collect();
                ObjectKind::Mesh(Mesh::with_materials(buffer, list))
            } else {
                ObjectKind::Mesh(Mesh::from_arc(buffer, material.clone()))
            }
        } else {
            ObjectKind::Group
        };
        if let Some(o) = scene.get_mut(id) {
            o.kind = kind;
        }
        let mut children = Vec::new();
        for (buffer, transforms) in out.instanced_meshes() {
            let mut im =
                InstancedMesh::from_arc(Arc::new(buffer), material.clone(), transforms.len());
            im.transforms = transforms;
            children.push(scene.add_to(id, Object3D::instanced_mesh(im)));
        }
        // Curves and points, the object's own and its instances'.
        let real = if out.instances.is_some() {
            realize_instances(&Geometry {
                mesh: None,
                ..out.clone()
            })
        } else {
            out.clone()
        };
        if let Some(c) = real.curves.as_ref().filter(|c| c.positions.len() > 1) {
            let line = LineSegments::from_arc(
                Arc::new(curve_segments(c)),
                Arc::new(Material::Line(LineBasicMaterial::default())),
            );
            children.push(scene.add_to(id, Object3D::line_segments(line)));
        }
        if let Some(p) = real.points.as_ref().filter(|p| !p.positions.is_empty()) {
            let mut g = BufferGeometry::new();
            g.set_attribute(
                "position",
                BufferAttribute::new(
                    p.positions.iter().flat_map(|v| [v.x, v.y, v.z]).collect(),
                    3,
                ),
            );
            let points = Points {
                geometry: Arc::new(g),
                material: Arc::new(Material::Points(PointsMaterial::default())),
            };
            children.push(scene.add_to(id, Object3D::points(points)));
        }
        #[cfg(feature = "render")]
        if let Some(v) = &out.volume {
            for o in super::render::volume_objects(
                v,
                &super::render::VolumeLook::default(),
                1,
                crate::math::Vector3::ZERO,
            ) {
                children.push(scene.add_to(id, o));
            }
        }
        self.applied = Some(Applied {
            fingerprint,
            children,
        });
    }
}

/// Curves as line segments: each piece of each curve a pair of vertices,
/// closed curves closed.
fn curve_segments(c: &Curves) -> BufferGeometry {
    let mut pos = Vec::new();
    for k in 0..c.curves_len() {
        let idx: Vec<usize> = c.points(k).collect();
        let n = idx.len();
        let pieces = if c.cyclic[k] && n > 2 {
            n
        } else {
            n.saturating_sub(1)
        };
        for j in 0..pieces {
            let (a, b) = (c.positions[idx[j]], c.positions[idx[(j + 1) % n]]);
            pos.extend([a.x, a.y, a.z, b.x, b.y, b.z]);
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(pos, 3));
    g
}

/// The group inputs a tree's nodes read, its groups' included.
fn group_reads(tree: &NodeTree) -> std::collections::BTreeSet<String> {
    fn walk(i: &Input, out: &mut std::collections::BTreeSet<String>) {
        match i {
            Input::Group(g) => {
                out.insert(g.clone());
            }
            Input::Links(list) => list.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = std::collections::BTreeSet::new();
    for n in &tree.nodes {
        n.inputs.values().for_each(|i| walk(i, &mut out));
    }
    out
}

/// The object names Object Info reads and the collection names Collection
/// Info reads, in the tree and its groups.
fn scene_reads(tree: &NodeTree) -> (Vec<String>, Vec<String>) {
    let (mut objects, mut collections) = (Vec::new(), Vec::new());
    let mut trees = vec![tree];
    while let Some(t) = trees.pop() {
        for n in &t.nodes {
            let name = |key: &str| match n.inputs.get(key) {
                Some(Input::Name(s)) => Some(s.clone()),
                _ => None,
            };
            match n.kind.as_str() {
                "ObjectInfo" => objects.extend(name("Object")),
                "CollectionInfo" => collections.extend(name("Collection")),
                _ => {}
            }
        }
        trees.extend(t.groups.values());
    }
    objects.sort();
    objects.dedup();
    collections.sort();
    collections.dedup();
    (objects, collections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry_nodes::nodes;
    use crate::math::Vector3;

    fn cube(scene: &mut Scene, name: &str, at: Vector3) -> ObjectId {
        let g = nodes::mesh_cube(Vector3::ONE).to_buffer_geometry();
        let mut o = Object3D::mesh(Mesh::new(g, Material::Standard(Default::default())));
        o.name = name.into();
        o.position = at;
        scene.add(o)
    }

    fn positions(scene: &Scene, id: ObjectId) -> Vec<f32> {
        match &scene.get(id).unwrap().kind {
            ObjectKind::Mesh(m) => m.geometry.get_attribute("position").unwrap().array.clone(),
            other => panic!("not a mesh: {other:?}"),
        }
    }

    fn tree(json: &str) -> NodeTree {
        NodeTree::from_json(json).unwrap()
    }

    #[test]
    fn lifts_the_object_and_reruns_only_what_a_parameter_reaches() {
        let mut scene = Scene::new();
        let id = cube(&mut scene, "box", Vector3::ZERO);
        let before = positions(&scene, id);
        let mut m = GeometryNodesModifier::new(tree(
            r#"{"nodes": [
                {"id": "up", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"}, "Offset": {"group": "Lift"}}},
                {"id": "idx", "type": "Index"},
                {"id": "store", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "up"}, "Name": "k", "Value": {"node": "idx"}}}
            ], "output": {"node": "store"}}"#,
        ));
        assert_eq!(
            m.inputs(),
            [ModifierInput {
                name: "Lift".into(),
                value: None
            }]
        );
        m.set_input("Lift", Value::Vector(Vector3::new(0.0, 2.0, 0.0)));
        assert!(m.apply(&mut scene, id).unwrap());
        let after = positions(&scene, id);
        let min_y = |p: &[f32]| p.chunks(3).map(|v| v[1]).fold(f32::MAX, f32::min);
        assert!((min_y(&after) - min_y(&before) - 2.0).abs() < 1e-5);
        // Again, unchanged: nothing written, the same buffer drawn.
        let buffer = match &scene.get(id).unwrap().kind {
            ObjectKind::Mesh(mesh) => mesh.geometry.clone(),
            _ => unreachable!(),
        };
        assert!(!m.apply(&mut scene, id).unwrap());
        assert!(
            matches!(&scene.get(id).unwrap().kind, ObjectKind::Mesh(mesh) if Arc::ptr_eq(&mesh.geometry, &buffer))
        );
        // A new lift runs the nodes that read it, from the original box.
        m.set_input("Lift", Value::Vector(Vector3::new(0.0, 3.0, 0.0)));
        assert!(m.apply(&mut scene, id).unwrap());
        assert!((min_y(&positions(&scene, id)) - min_y(&before) - 3.0).abs() < 1e-5);
        let ran: Vec<&str> = m
            .stats()
            .iter()
            .filter(|s| !s.reused)
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ran, ["up", "store"]);
    }

    #[test]
    fn instances_become_children_and_are_replaced() {
        let mut scene = Scene::new();
        let id = cube(&mut scene, "box", Vector3::ZERO);
        let mut m = GeometryNodesModifier::new(tree(
            r#"{"nodes": [
                {"id": "pts", "type": "Points", "inputs": {"Count": {"group": "Count"}}},
                {"id": "ball", "type": "IcoSphere", "inputs": {"Radius": 0.1}},
                {"id": "inst", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "pts"}, "Instance": {"node": "ball"}}},
                {"id": "join", "type": "JoinGeometry", "inputs": {"Geometry": [{"group": "Geometry"}, {"node": "inst"}]}}
            ], "output": {"node": "join"}}"#,
        ));
        for count in [5, 9] {
            m.set_input("Count", Value::Int(count));
            m.apply(&mut scene, id).unwrap();
            let kids = &scene.get(id).unwrap().children;
            assert_eq!(kids.len(), 1, "one instanced mesh, the last apply's");
            match &scene.get(kids[0]).unwrap().kind {
                ObjectKind::InstancedMesh(im) => assert_eq!(im.transforms.len(), count as usize),
                other => panic!("{other:?}"),
            }
        }
        // The box itself is still the object's mesh.
        assert!(matches!(scene.get(id).unwrap().kind, ObjectKind::Mesh(_)));
    }

    #[test]
    fn object_and_collection_info_read_the_scene() {
        let mut scene = Scene::new();
        let id = cube(&mut scene, "box", Vector3::new(1.0, 0.0, 0.0));
        cube(&mut scene, "rock", Vector3::new(4.0, 0.0, 0.0));
        let mut forest = Object3D::group();
        forest.name = "forest".into();
        let f = scene.add(forest);
        for (k, x) in [5.0, 7.0].into_iter().enumerate() {
            let t = cube(&mut scene, &format!("tree{k}"), Vector3::new(x, 0.0, 0.0));
            scene.arena.remove_child(t);
            scene.arena.add_child(f, t);
        }
        // The rock relative to the box: three to its right.
        let mut m = GeometryNodesModifier::new(tree(
            r#"{"nodes": [
                {"id": "o", "type": "ObjectInfo", "inputs": {"Object": "rock", "Transform Space": "Relative"}}
            ], "output": {"node": "o", "socket": "Geometry"}}"#,
        ));
        m.apply(&mut scene, id).unwrap();
        let p = positions(&scene, id);
        let mean_x = p.chunks(3).map(|v| v[0]).sum::<f32>() / (p.len() / 3) as f32;
        assert!((mean_x - 3.0).abs() < 1e-4, "{mean_x}");
        // The forest's trees as instances where they stand.
        let mut c = GeometryNodesModifier::new(tree(
            r#"{"nodes": [{"id": "c", "type": "CollectionInfo", "inputs": {"Collection": "forest"}}], "output": {"node": "c"}}"#,
        ));
        c.apply(&mut scene, id).unwrap();
        let kids = &scene.get(id).unwrap().children;
        let xs: Vec<f32> = kids
            .iter()
            .flat_map(|&k| match &scene.get(k).unwrap().kind {
                ObjectKind::InstancedMesh(im) => {
                    im.transforms.iter().map(|t| t.elements[12]).collect()
                }
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(xs, [5.0, 7.0]);
        // A name the scene does not have is an error, and names the node.
        let mut bad = GeometryNodesModifier::new(tree(
            r#"{"nodes": [{"id": "o", "type": "ObjectInfo", "inputs": {"Object": "nope"}}], "output": {"node": "o", "socket": "Geometry"}}"#,
        ));
        assert!(bad.apply(&mut scene, id).is_err());
        assert_eq!(bad.failed(), Some("o"));
    }

    #[test]
    fn set_material_draws_named_materials() {
        let mut scene = Scene::new();
        let id = cube(&mut scene, "box", Vector3::ZERO);
        let mut m = GeometryNodesModifier::new(tree(
            r#"{"materials": ["paint", "rust"], "nodes": [
                {"id": "n", "type": "Normal"},
                {"id": "top", "type": "Compare", "inputs": {"Operation": "Greater Than", "A": {"node": "n"}, "B": 0.5}},
                {"id": "sep", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "n"}}},
                {"id": "up", "type": "Compare", "inputs": {"Operation": "Greater Than", "A": {"node": "sep", "socket": "Y"}, "B": 0.5}},
                {"id": "mat", "type": "SetMaterial", "inputs": {"Geometry": {"group": "Geometry"}, "Selection": {"node": "up"}, "Material": "rust"}}
            ], "output": {"node": "mat"}}"#,
        ));
        let rust = Arc::new(Material::Basic(Default::default()));
        m.materials.insert("rust".into(), rust.clone());
        m.apply(&mut scene, id).unwrap();
        match &scene.get(id).unwrap().kind {
            ObjectKind::Mesh(mesh) => {
                assert_eq!(mesh.materials.len(), 2);
                assert!(Arc::ptr_eq(&mesh.materials[1], &rust));
                assert!(mesh.geometry.groups.iter().any(|g| g.material_index == 1));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn frame_reaches_a_tree_that_reads_it() {
        let mut scene = Scene::new();
        let id = cube(&mut scene, "box", Vector3::ZERO);
        let mut m = GeometryNodesModifier::new(tree(
            r#"{"nodes": [
                {"id": "v", "type": "CombineXYZ", "inputs": {"Y": {"group": "Frame"}}},
                {"id": "up", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"}, "Offset": {"node": "v"}}}
            ], "output": {"node": "up"}}"#,
        ));
        assert!(m.inputs().is_empty(), "Frame is the modifier's own");
        let min_y = |s: &Scene| {
            positions(s, id)
                .chunks(3)
                .map(|v| v[1])
                .fold(f32::MAX, f32::min)
        };
        m.apply(&mut scene, id).unwrap();
        let at0 = min_y(&scene);
        m.frame = 4.0;
        assert!(m.apply(&mut scene, id).unwrap());
        assert!((min_y(&scene) - at0 - 4.0).abs() < 1e-5);
    }
}
