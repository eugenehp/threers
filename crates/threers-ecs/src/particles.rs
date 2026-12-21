//! Particle effects in the scene, from [`threers-vfx`](threers_vfx): fire,
//! smoke, sparks and trails, as entities.
//!
//! ```
//! use threers_ecs::particles::*;
//! use threers_ecs::prelude::*;
//!
//! let mut app = App::new();
//! app.resource(MainCamera(PerspectiveCamera::new(50.0, 1.5, 0.1, 100.0)));
//! app.plugin(ParticlesPlugin);
//! let sparks = app.world.spawn_effect(
//!     Effect {
//!         capacity: 500,
//!         spawn: vec![Spawn::Rate { rate: 100.0, start: 0.0, duration: None }],
//!         init: vec![Init::Lifetime { min: 0.5, max: 1.0 }],
//!         update: vec![Update::Gravity(Vector3::new(0.0, -9.8, 0.0))],
//!         render: Render::default(),
//!     },
//!     7,
//! ).unwrap();
//! for _ in 0..30 {
//!     app.frame(1.0 / 60.0);
//! }
//! let effect = app.world.get::<ParticleEffect>(sparks).unwrap();
//! assert!(effect.simulation.particles().alive() > 40);
//! ```
//!
//! Each effect is one mesh, rebuilt every frame to face [`MainCamera`]. It is
//! simulated on the CPU, on game time, the same every run for the same seed; a
//! few thousand particles at once is what that is good for.
//!
//! Particles live in the space of their node: turn the node to aim the effect,
//! and move it to take every particle along.

use crate::app::{App, MainCamera, Plugin, Time};
use crate::world::{Component, Entity, World};
use threers::core::{BufferAttribute, BufferGeometry, Mesh, Object3D};
use threers::materials::{BasicMaterial, Blending, RenderState};
use threers::math::{Color, Matrix4, Vector3};
use threers_vfx::render;
pub use threers_vfx::{
    Blend, Collider, Collision as ParticleCollision, Curve, Effect, EffectError, Falloff, Gradient,
    Init, Render, RenderMode, Shape as EmitterShape, Simulation, Spawn, Update, Velocity, Volume,
};

/// A running effect on an entity that has a mesh to draw it with. Made by
/// [`SpawnEffect::spawn_effect`].
pub struct ParticleEffect {
    /// The particles and the effect they came from.
    pub simulation: Simulation,
    /// Stop time for this effect alone. What is in the air hangs there.
    pub paused: bool,
}
impl Component for ParticleEffect {}

/// Adds [`particles_step`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ParticlesPlugin;

impl Plugin for ParticlesPlugin {
    fn build(self, app: &mut App) {
        app.system(particles_step);
    }
}

/// Starting effects.
pub trait SpawnEffect {
    /// Spawn an effect at the origin, to be moved by its node. The mesh's
    /// material is an unlit white one that the particles' colours multiply:
    /// give it a `map` for a picture on every particle.
    fn spawn_effect(&mut self, effect: Effect, seed: u32) -> Result<Entity, EffectError>;
}

impl SpawnEffect for World {
    fn spawn_effect(&mut self, effect: Effect, seed: u32) -> Result<Entity, EffectError> {
        let material = BasicMaterial {
            color: Color::WHITE,
            transparent: true,
            // A ribbon is seen from both sides.
            side: 2,
            render_state: RenderState {
                depth_write: Some(false),
                blending: match effect.render.blend {
                    Blend::Additive => Blending::Additive,
                    Blend::Alpha => Blending::Normal,
                },
                ..RenderState::DEFAULT
            },
            ..Default::default()
        };
        let simulation = Simulation::new(effect, seed)?;
        let mut node = Object3D::mesh(Mesh::new(BufferGeometry::new(), material.into()));
        // Until there is something to draw.
        node.visible = false;
        let id = self.spawn(node);
        self.insert(
            id,
            ParticleEffect {
                simulation,
                paused: false,
            },
        );
        Ok(id)
    }
}

/// Move every effect on by the frame's game time and rebuild its mesh. Without a
/// [`MainCamera`] the particles still move, and are not drawn.
pub fn particles_step(w: &mut World) {
    let delta = w.resource::<Time>().delta;
    let eye = w.get_resource::<MainCamera>().map(|c| {
        let forward = (c.0.target - c.0.position).normalize();
        let right = forward.cross(c.0.up).normalize();
        (c.0.position, right, right.cross(forward))
    });
    let mut effects = Vec::new();
    w.each_ref::<(Entity, &ParticleEffect)>(|(id, _)| effects.push(id));
    for id in effects {
        let world = w.scene.arena.parent_world_matrix(id);
        let Some(node) = w.node_mut(id) else {
            continue;
        };
        node.update_matrix();
        let to_local = world.multiply(&node.matrix).invert();
        let Some(effect) = w.get_mut::<ParticleEffect>(id) else {
            continue;
        };
        if !effect.paused {
            // Refused only for a step that is negative or not a number, and
            // then nothing has moved.
            let _ = effect.simulation.step(delta);
        }
        let Some((position, right, up)) = eye else {
            continue;
        };
        let camera = render::Camera {
            position: position.apply_matrix4(&to_local),
            right: direction(right, &to_local),
            up: direction(up, &to_local),
        };
        let simulation = &effect.simulation;
        let particles = simulation.particles().iter().map(|(_, p)| p);
        let built = render::build(&simulation.effect().render, particles, &camera);
        let any = !built.indices.is_empty();
        if any {
            w.edit_mesh(id, |geometry| {
                let mut set = |name: &str, values: Vec<f32>, size| {
                    geometry.set_attribute(name, BufferAttribute::new(values, size));
                };
                set("position", built.positions.concat(), 3);
                set("uv", built.uvs.concat(), 2);
                set("color", built.colors.concat(), 4);
                geometry.set_index(built.indices);
            });
        }
        // An effect between bursts has no triangles, which is not a mesh. The
        // game hides one by removing it or pausing and clearing it.
        if let Some(node) = w.node_mut(id) {
            node.visible = any;
        }
    }
}

/// A unit direction taken through a matrix, at unit length again.
fn direction(d: Vector3, m: &Matrix4) -> Vector3 {
    (d.apply_matrix4(m) - Vector3::ZERO.apply_matrix4(m)).normalize()
}
