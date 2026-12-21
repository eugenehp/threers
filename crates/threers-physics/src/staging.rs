//! Rigid bodies for a product shot: props dropped onto the set to settle as
//! real things settle, and the frozen moment of an exploded or levitating
//! composition — placed by the solver rather than by hand, so contacts sit
//! where they touch and nothing floats or sinks.
//!
//! Both work on a [`Scene`] in place: each prop is a mesh object with no
//! parent (its `position` and `quaternion` are its world placement), given a
//! convex hull of its geometry at its scale; the set is any meshes, as fixed
//! triangle meshes. When the solver is done the props' `position` and
//! `quaternion` are written back, so the path tracer renders where they
//! came to.

use threers::core::{ObjectId, ObjectKind};
use threers::math::{Quaternion, Vector3};
use threers::Scene;

use crate::body::{BodyId, RigidBody};
use crate::shape::Shape;
use crate::world::World;

/// How [`settle`] and [`explode`] simulate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Staging {
    /// Seconds simulated.
    pub seconds: f32,
    /// The step, seconds.
    pub dt: f32,
    pub friction: f32,
    pub restitution: f32,
    /// Gravity's scale: 1 is Earth's, 0 floats (a levitating composition).
    pub gravity: f32,
}

impl Default for Staging {
    fn default() -> Self {
        Self {
            seconds: 4.0,
            dt: 1.0 / 240.0,
            friction: 0.7,
            restitution: 0.1,
            gravity: 1.0,
        }
    }
}

/// Drop `props` onto `set` and let them come to rest: ingredients scattered
/// round a jar, tumbled packaging, a pile of capsules. Returns how many
/// were asleep (at rest) when the time ran out.
pub fn settle(scene: &mut Scene, props: &[ObjectId], set: &[ObjectId], staging: &Staging) -> usize {
    let (mut world, bodies) = build(scene, props, set, staging, |_| {
        (Vector3::ZERO, Vector3::ZERO)
    });
    run(&mut world, staging);
    write_back(scene, &world, &bodies)
}

/// Throw `props` outward from `centre`, each at `speed` along the line from
/// the centre to it plus a little spin, and freeze them `staging.seconds`
/// later — an exploded view of a product's parts, or, with gravity 0, a
/// levitating one. `set` collides as in [`settle`]. Seeded, so a seed is
/// a composition to iterate on.
pub fn explode(
    scene: &mut Scene,
    props: &[ObjectId],
    set: &[ObjectId],
    centre: Vector3,
    speed: f32,
    seed: u64,
    staging: &Staging,
) {
    let mut state = seed ^ 0x9e37_79b9_7f4a_7c15;
    let mut unit = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32 * 2.0 - 1.0
    };
    let (mut world, bodies) = build(scene, props, set, staging, |p| {
        let out = p - centre;
        let dir = if out.length_sq() > 1e-12 {
            out.normalize()
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
        let jitter = Vector3::new(unit(), unit(), unit()) * 0.25;
        (
            (dir + jitter).normalize() * speed,
            Vector3::new(unit(), unit(), unit()) * (speed * 4.0),
        )
    });
    run(&mut world, staging);
    write_back(scene, &world, &bodies);
}

/// The world: the set fixed, each prop dynamic with its velocities from
/// `launch(position)`.
fn build(
    scene: &mut Scene,
    props: &[ObjectId],
    set: &[ObjectId],
    staging: &Staging,
    mut launch: impl FnMut(Vector3) -> (Vector3, Vector3),
) -> (World, Vec<(ObjectId, BodyId)>) {
    scene.update_world();
    let mut world = World::new();
    world.gravity = Vector3::new(0.0, -9.81, 0.0) * staging.gravity;
    for &id in set {
        let Some(obj) = scene.arena.get(id) else {
            continue;
        };
        let ObjectKind::Mesh(mesh) = &obj.kind else {
            continue;
        };
        // The set's triangles in the world, as one fixed mesh.
        let g = transformed(&mesh.geometry, &obj.matrix_world);
        if let Some(shape) = Shape::trimesh_from_geometry(&g) {
            world.add_body(
                RigidBody::fixed()
                    .shape(shape)
                    .friction(staging.friction)
                    .restitution(staging.restitution),
            );
        }
    }
    let mut bodies = Vec::new();
    for &id in props {
        let Some(obj) = scene.arena.get(id) else {
            continue;
        };
        let ObjectKind::Mesh(mesh) = &obj.kind else {
            continue;
        };
        // The hull at the object's scale; the body carries its position and
        // turn.
        let g = transformed(&mesh.geometry, &threers::math::Matrix4::scale(obj.scale));
        let Some(shape) = Shape::convex_hull_from_geometry(&g) else {
            continue;
        };
        let (v, w) = launch(obj.position);
        let body = RigidBody::dynamic()
            .shape(shape)
            .translation(obj.position)
            .rotation(obj.quaternion)
            .linear_velocity(v)
            .angular_velocity(w)
            .friction(staging.friction)
            .restitution(staging.restitution);
        bodies.push((id, world.add_body(body)));
    }
    (world, bodies)
}

/// `geometry` with its positions moved by `m`.
fn transformed(
    geometry: &threers::core::BufferGeometry,
    m: &threers::math::Matrix4,
) -> threers::core::BufferGeometry {
    let mut g = geometry.clone();
    if let Some(pos) = geometry.get_attribute("position") {
        let moved: Vec<f32> = pos
            .array
            .chunks(pos.item_size.max(1))
            .flat_map(|v| {
                let p = Vector3::new(
                    v[0],
                    v.get(1).copied().unwrap_or(0.0),
                    v.get(2).copied().unwrap_or(0.0),
                )
                .apply_matrix4(m);
                [p.x, p.y, p.z]
            })
            .collect();
        g.set_attribute("position", threers::core::BufferAttribute::new(moved, 3));
    }
    g
}

fn run(world: &mut World, staging: &Staging) {
    let steps = (staging.seconds / staging.dt.max(1e-4)).ceil() as usize;
    for _ in 0..steps {
        world.step(staging.dt);
    }
}

fn write_back(scene: &mut Scene, world: &World, bodies: &[(ObjectId, BodyId)]) -> usize {
    let mut asleep = 0;
    for &(id, b) in bodies {
        let Some(body) = world.body(b) else { continue };
        if body.is_sleeping() {
            asleep += 1;
        }
        let (t, r): (Vector3, Quaternion) = (body.translation(), body.rotation());
        if let Some(o) = scene.arena.get_mut(id) {
            o.position = t;
            o.quaternion = r;
        }
    }
    scene.update_world();
    asleep
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers::prelude::*;

    #[test]
    fn dropped_boxes_come_to_rest_on_the_floor() {
        let mut scene = Scene::new();
        let mut floor = Object3D::mesh(Mesh::new(
            BoxGeometry::new(4.0, 0.2, 4.0),
            Material::Standard(StandardMaterial::new(Color::WHITE)),
        ));
        floor.position = Vector3::new(0.0, -0.1, 0.0);
        let floor = scene.add(floor);
        let mut props = Vec::new();
        for k in 0..3 {
            let mut b = Object3D::mesh(Mesh::new(
                BoxGeometry::new(0.2, 0.2, 0.2),
                Material::Standard(StandardMaterial::new(Color::WHITE)),
            ));
            b.position = Vector3::new(k as f32 * 0.5 - 0.5, 0.5 + k as f32 * 0.3, 0.0);
            b.quaternion = Quaternion::from_axis_angle(
                Vector3::new(1.0, 1.0, 0.0).normalize(),
                0.7 * k as f32,
            );
            props.push(scene.add(b));
        }
        let asleep = settle(&mut scene, &props, &[floor], &Staging::default());
        for &p in &props {
            let o = scene.arena.get(p).unwrap();
            // A 0.2 cube resting on a face has its centre 0.1 up.
            assert!((o.position.y - 0.1).abs() < 0.02, "{:?}", o.position);
        }
        assert!(asleep >= 2, "{asleep} asleep");
    }

    #[test]
    fn a_weightless_explosion_flies_apart_and_stays_up() {
        let mut scene = Scene::new();
        let mut props = Vec::new();
        for k in 0..4 {
            let a = k as f32 * std::f32::consts::FRAC_PI_2;
            let mut b = Object3D::mesh(Mesh::new(
                BoxGeometry::new(0.1, 0.1, 0.1),
                Material::Standard(StandardMaterial::new(Color::WHITE)),
            ));
            b.position = Vector3::new(a.cos() * 0.1, 1.0, a.sin() * 0.1);
            props.push(scene.add(b));
        }
        let staging = Staging {
            seconds: 0.5,
            gravity: 0.0,
            ..Default::default()
        };
        explode(
            &mut scene,
            &props,
            &[],
            Vector3::new(0.0, 1.0, 0.0),
            1.0,
            3,
            &staging,
        );
        for &p in &props {
            let o = scene.arena.get(p).unwrap();
            let r = Vector3::new(o.position.x, 0.0, o.position.z).length();
            assert!(r > 0.3, "flew out: {r}");
            assert!(
                (o.position.y - 1.0).abs() < 0.3,
                "no gravity: {}",
                o.position.y
            );
        }
    }
}
