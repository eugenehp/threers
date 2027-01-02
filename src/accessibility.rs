//! A scene told to VoiceOver, which sees only pixels otherwise.
//!
//! What has a name is said, where it is on the screen:
//!
//! ```no_run
//! # use threers::prelude::*;
//! # use threers::sketch::Frame;
//! # fn draw(f: &mut Frame, window: &threers::window::Window) {
//! use threers::accessibility::elements;
//! use threers::window::desktop::set_elements;
//!
//! let size = (f.width, f.height);
//! let parts = elements(f.scene, f.camera, size, window.scale_factor());
//! set_elements(window, "An engine in pieces", parts);
//! # }
//! ```
//!
//! Say it again when something has moved and come to rest, not at every frame.

use crate::cameras::Camera;
use crate::core::{Object3D, ObjectId, ObjectKind};
use crate::math::{Box3, Vector3};
use crate::window::desktop::{Area, Element, ElementRole};
use crate::Scene;

/// The visible objects with names, each inside the nearest one above it that
/// has one, as they were last drawn. `size` is the view's in physical pixels
/// and `scale` how many there are to a point. Each has the object's name for
/// its label and for its id, after the first of a name with `#2`, `#3`.
pub fn elements(scene: &Scene, camera: &dyn Camera, size: (u32, u32), scale: f64) -> Vec<Element> {
    let project = camera.projector(size.0, size.1);
    let mut seen = std::collections::HashMap::new();
    let mut of = Of {
        scene,
        // On the screen, in points, cut to the view.
        place: |corners: &[Vector3]| {
            let (mut a, mut b) = ([f64::MAX; 2], [f64::MIN; 2]);
            for p in corners.iter().filter_map(|c| project.screen(*c)) {
                for (i, v) in [p.x, p.y].into_iter().enumerate() {
                    let most = [size.0, size.1][i] as f64;
                    let v = f64::from(v).clamp(0.0, most) / scale;
                    a[i] = a[i].min(v);
                    b[i] = b[i].max(v);
                }
            }
            (b[0] > a[0] && b[1] > a[1]).then(|| Area::new(a[0], a[1], b[0] - a[0], b[1] - a[1]))
        },
        id: |name: &str| {
            let n = seen.entry(name.to_owned()).or_insert(0u32);
            *n += 1;
            match *n {
                1 => name.to_owned(),
                n => format!("{name}#{n}"),
            }
        },
    };
    let mut all = Vec::new();
    if let Some(root) = scene.get(scene.root) {
        for child in &root.children {
            of.add(*child, &mut all);
        }
    }
    all
}

struct Of<'a, P, N> {
    scene: &'a Scene,
    place: P,
    id: N,
}

impl<P, N> Of<'_, P, N>
where
    P: Fn(&[Vector3]) -> Option<Area>,
    N: FnMut(&str) -> String,
{
    fn add(&mut self, id: ObjectId, to: &mut Vec<Element>) {
        let Some(o) = self.scene.get(id).filter(|o| o.visible) else {
            return;
        };
        if o.name.is_empty() {
            for child in &o.children {
                self.add(*child, to);
            }
            return;
        }
        let mut corners = Vec::new();
        self.scene
            .arena
            .traverse_visible(id, &mut |_, o| corners.extend(corners_of(o)));
        // Behind the camera or out of the view.
        let Some(area) = (self.place)(&corners) else {
            return;
        };
        let name = (self.id)(&o.name);
        let mut made = Element::new(name, ElementRole::Image, o.name.clone(), area);
        for child in &o.children {
            self.add(*child, &mut made.children);
        }
        if !made.children.is_empty() {
            made.role = ElementRole::Group;
        }
        to.push(made);
    }
}

/// Of what the object itself draws, in the world.
fn corners_of(o: &Object3D) -> Vec<Vector3> {
    let b: Box3 = match &o.kind {
        ObjectKind::Mesh(m) => m.geometry.bounding_box_cached(),
        ObjectKind::SkinnedMesh(m) => m.geometry.bounding_box_cached(),
        ObjectKind::Points(p) => p.geometry.bounding_box_cached(),
        ObjectKind::LineSegments(l) => l.geometry.bounding_box_cached(),
        ObjectKind::InstancedMesh(m) => {
            let b = m.geometry.bounding_box_cached();
            let each = m.transforms.iter().map(|i| b.apply_matrix4(i));
            each.reduce(|a, b| a.union(&b)).unwrap_or_default()
        }
        ObjectKind::Sprite(_) => {
            let half = Vector3::new(0.5, 0.5, 0.0);
            Box3 {
                min: half * -1.0,
                max: half,
            }
        }
        _ => return Vec::new(),
    };
    if b.is_empty() {
        return Vec::new();
    }
    (0..8)
        .map(|i| {
            let pick = |bit: u32, a: f32, b: f32| if i & bit == 0 { a } else { b };
            Vector3::new(
                pick(1, b.min.x, b.max.x),
                pick(2, b.min.y, b.max.y),
                pick(4, b.min.z, b.max.z),
            )
            .apply_matrix4(&o.matrix_world)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    fn cube(name: &str, x: f32, z: f32) -> Object3D {
        let mut o = Object3D::mesh(Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            StandardMaterial::new(Color::WHITE).into(),
        ));
        o.name = name.into();
        o.position = Vector3::new(x, 0.0, z);
        o
    }

    #[test]
    fn named_things_are_where_they_are_drawn() {
        let mut scene = Scene::new();
        scene.add(cube("bolt", -1.5, 0.0));
        scene.add(cube("bolt", 1.5, 0.0));
        scene.add(cube("", 0.0, 0.0));
        scene.add(cube("behind", 0.0, 20.0));
        let mut hidden = cube("hidden", 0.0, 0.0);
        hidden.visible = false;
        scene.add(hidden);
        scene.update_world();
        let mut camera = PerspectiveCamera::new(50.0, 2.0, 0.1, 100.0);
        camera.position = Vector3::new(0.0, 0.0, 6.0);
        camera.look_at(Vector3::ZERO);
        let all = elements(&scene, &camera, (800, 400), 2.0);
        let ids: Vec<_> = all
            .iter()
            .map(|e| (e.id.as_str(), e.label.as_str()))
            .collect();
        assert_eq!(ids, [("bolt", "bolt"), ("bolt#2", "bolt")]);
        // 400 × 200 points, one left of the middle and the other right of it.
        let (l, r) = (all[0].area, all[1].area);
        assert!(l.x > 0.0 && l.x + l.width < 200.0 && r.x > 200.0 && r.x + r.width < 400.0);
        assert!((l.y + l.height / 2.0 - 100.0).abs() < 0.01);
        assert!((l.x + l.width - (400.0 - r.x)).abs() < 0.01);
    }

    #[test]
    fn what_is_inside_a_named_thing_is_told_inside_it() {
        let mut scene = Scene::new();
        let mut engine = Object3D::group();
        engine.name = "engine".into();
        let engine = scene.add(engine);
        scene.add_to(engine, cube("valve", 0.0, 0.0));
        scene.update_world();
        let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
        camera.position = Vector3::new(0.0, 0.0, 5.0);
        camera.look_at(Vector3::ZERO);
        let all = elements(&scene, &camera, (100, 100), 1.0);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].role, ElementRole::Group);
        assert_eq!(all[0].children[0].id, "valve");
        assert_eq!(all[0].area, all[0].children[0].area);
    }
}
