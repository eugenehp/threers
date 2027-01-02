//! A Rhino file as scene objects.

use super::{RhinoFile, RhinoGeometry, RhinoId, RhinoObject};
use crate::core::{
    BufferAttribute, BufferGeometry, LineSegments, Mesh, Object3D, ObjectId, Points,
};
use crate::geometries::subdivision::catmull_clark;
use crate::materials::{LineBasicMaterial, Material, PointsMaterial, StandardMaterial};
use crate::math::Color;
use crate::nurbs::{tessellate, V3};
use crate::Scene;
use std::collections::{HashMap, HashSet};

/// How deep a block may hold another.
const DEEPEST: usize = 24;

fn flat(points: impl Iterator<Item = V3>) -> BufferAttribute {
    BufferAttribute::new(points.flat_map(|p| p.map(|c| c as f32)).collect(), 3)
}

impl RhinoFile {
    /// Whether an object is to be seen: it, its layer and every layer that
    /// one is under.
    pub fn shown(&self, o: &RhinoObject) -> bool {
        let mut at = o.layer.and_then(|l| self.layers.get(l));
        // No longer than there are layers, were they to go round.
        for _ in 0..=self.layers.len() {
            let Some(l) = at else { break };
            if !l.visible {
                return false;
            }
            at = (l.parent != [0; 16])
                .then(|| self.layers.iter().find(|p| p.id == l.parent))
                .flatten();
        }
        o.visible
    }

    /// An object's colour and how opaque it is: its own, its material's or
    /// its layer's.
    pub fn look(&self, o: &RhinoObject) -> (Color, f32) {
        let layer = o.layer.and_then(|l| self.layers.get(l));
        let material = o
            .material
            .or(layer.and_then(|l| l.material))
            .and_then(|m| self.materials.get(m));
        let (rgb, opacity) = match (o.color, material, layer) {
            (Some(c), m, _) => (c, m.map_or(1.0, |m| 1.0 - m.transparency)),
            (None, Some(m), _) => (m.diffuse, 1.0 - m.transparency),
            (None, None, Some(l)) => (l.color, 1.0),
            (None, None, None) => ([255; 3], 1.0),
        };
        let hex = (rgb[0] as u32) << 16 | (rgb[1] as u32) << 8 | rgb[2] as u32;
        (Color::from_hex(hex), opacity as f32)
    }

    /// Puts everything to be seen into a scene, under one group, surfaces
    /// and curves followed within `tolerance` (in the file's units), hatches as
    /// their outlines; text and dimensions are left to the caller. Gives
    /// the group, and the names of objects whose shape could not be made.
    pub fn add_to(&self, scene: &mut Scene, tolerance: f64) -> (ObjectId, Vec<String>) {
        let mut group = Object3D::group();
        group.name = "rhino".into();
        let root = scene.add(group);
        let by_id: HashMap<RhinoId, &RhinoObject> =
            self.objects.iter().map(|o| (o.id, o)).collect();
        let mut failed = Vec::new();
        for o in self.objects.iter().filter(|o| !o.in_block) {
            let mut open = HashSet::new();
            self.put(scene, root, o, tolerance, &by_id, &mut open, &mut failed);
        }
        (root, failed)
    }

    #[allow(clippy::too_many_arguments)]
    fn put(
        &self,
        scene: &mut Scene,
        parent: ObjectId,
        o: &RhinoObject,
        tolerance: f64,
        by_id: &HashMap<RhinoId, &RhinoObject>,
        open: &mut HashSet<RhinoId>,
        failed: &mut Vec<String>,
    ) {
        if !self.shown(o) {
            return;
        }
        let (color, opacity) = self.look(o);
        let mut made = match &o.geometry {
            RhinoGeometry::Block { block, transform } => {
                let mut g = Object3D::group();
                g.name = o.name.clone();
                g.apply_matrix4(transform);
                let id = scene.add_to(parent, g);
                let block = self.blocks.iter().find(|b| b.id == *block);
                // A block that holds itself would never end.
                match block {
                    Some(b) if open.len() < DEEPEST && open.insert(b.id) => {
                        for part in b.objects.iter().filter_map(|i| by_id.get(i)) {
                            self.put(scene, id, part, tolerance, by_id, open, failed);
                        }
                        open.remove(&b.id);
                    }
                    _ => failed.push(o.name.clone()),
                }
                return;
            }
            RhinoGeometry::Points(p) => {
                let mut g = BufferGeometry::new();
                g.set_attribute("position", flat(p.iter().copied()));
                Object3D::points(Points::new(
                    g,
                    Material::Points(PointsMaterial {
                        color,
                        size: 4.0,
                        size_attenuation: false,
                        ..Default::default()
                    }),
                ))
            }
            RhinoGeometry::Dot { .. } | RhinoGeometry::Note(_) => return,
            RhinoGeometry::Curve(_) | RhinoGeometry::Hatch(_) => {
                let rows = match &o.geometry {
                    RhinoGeometry::Curve(c) => vec![c.points(tolerance)],
                    RhinoGeometry::Hatch(h) => h.outlines(tolerance),
                    _ => Vec::new(),
                };
                let pairs = rows
                    .iter()
                    .flat_map(|p| p.windows(2))
                    .flat_map(|w| [w[0], w[1]]);
                let mut g = BufferGeometry::new();
                g.set_attribute("position", flat(pairs));
                Object3D::line_segments(LineSegments::new(
                    g,
                    Material::Line(LineBasicMaterial {
                        color,
                        ..Default::default()
                    }),
                ))
            }
            shape => {
                let mesh = match shape {
                    RhinoGeometry::Mesh(m) => Some(m.clone()),
                    RhinoGeometry::Surface(s) => s.nurbs().ok().map(|s| {
                        let within = tessellate::TessellationOptions::with_tolerance(tolerance);
                        tessellate::tessellate_surface(&s, &within)
                    }),
                    RhinoGeometry::Brep(b) => b.mesh(tolerance).ok(),
                    RhinoGeometry::SubD(s) => {
                        let (cage, options) = s.cage();
                        Some(catmull_clark(cage, 3, &options).to_geometry())
                    }
                    _ => None,
                };
                let Some(mesh) = mesh.filter(|m| m.index.as_ref().is_none_or(|i| !i.is_empty()))
                else {
                    failed.push(o.name.clone());
                    return;
                };
                let painted = mesh.get_attribute("color").is_some();
                let look = StandardMaterial {
                    color: if painted { Color::WHITE } else { color },
                    roughness: 0.6,
                    opacity,
                    transparent: (opacity < 1.0).then_some(true),
                    // Sheets are seen from behind too.
                    side: 2,
                    ..Default::default()
                };
                Object3D::mesh(Mesh::new(mesh, Material::Standard(look)))
            }
        };
        made.name = o.name.clone();
        scene.add_to(parent, made);
    }
}
