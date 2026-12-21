//! Walking agents: a navigation mesh made from the scene, and nodes that find
//! their way over it, from [`threers-nav`](threers_nav).
//!
//! ```
//! use threers_ecs::nav::*;
//! use threers_ecs::prelude::*;
//!
//! let mut app = App::new();
//! let mut ground = Object3D::mesh(Mesh::new(
//!     PlaneGeometry::new(20.0, 20.0),
//!     BasicMaterial::new(Color::WHITE).into(),
//! ));
//! ground.rotate_x(-std::f32::consts::FRAC_PI_2);
//! let ground = app.world.spawn(ground);
//!
//! let mesh = bake(&mut app.world, &[ground], &NavMeshConfig::default()).unwrap();
//! app.plugin(NavPlugin::new(mesh));
//!
//! let guard = app.world.spawn(Object3D::group());
//! app.world.attach_agent(guard, AgentParams::default()).unwrap();
//! app.world.walk_to(guard, Vector3::new(5.0, 0.0, 3.0)).unwrap();
//! for _ in 0..240 {
//!     app.frame(1.0 / 60.0);
//! }
//! let at = app.world.node(guard).unwrap().position;
//! assert!(at.distance_to(Vector3::new(5.0, at.y, 3.0)) < 0.5);
//! ```
//!
//! # Who owns the transform
//!
//! An agent's node is written every frame: its origin is put on the mesh, where
//! the agent's feet are. Move the agent, with [`Navigate::walk_to`], not the
//! node. Its rotation is left to the game, which can read the way it is going
//! from [`Navigate::agent`].
//!
//! Positions are in the world; a node under a moved, turned or scaled parent has
//! its local `position` worked out from them.

use crate::app::{App, Plugin, Time};
use crate::world::{Component, Entity, World};
use threers::core::ObjectKind;
use threers::math::{Matrix4, Vector3};
pub use threers_nav::{
    Agent, AgentId, AgentParams, AgentState, BuildError, Crowd, CrowdError, LinkSpec, NavMesh,
    NavMeshConfig,
};

/// The mesh and the agents on it, as a resource.
pub struct Nav {
    mesh: NavMesh,
    crowd: Crowd,
}

impl Nav {
    /// What the agents walk on.
    pub fn mesh(&self) -> &NavMesh {
        &self.mesh
    }

    /// The mesh, to add off-mesh links to. Give it whole new ground with
    /// [`Navigate::set_nav_mesh`], which moves the agents over.
    pub fn mesh_mut(&mut self) -> &mut NavMesh {
        &mut self.mesh
    }

    /// Everyone walking.
    pub fn crowd(&self) -> &Crowd {
        &self.crowd
    }
}

/// An entity that walks. Made by [`Navigate::attach_agent`]; removing it, or the
/// entity, takes the agent out of the crowd.
#[derive(Debug, Clone, Copy)]
pub struct NavAgent {
    id: AgentId,
    arrived: bool,
}
impl Component for NavAgent {}

/// An agent came within its arrival distance of where it was sent. An event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrived {
    /// Who.
    pub entity: Entity,
}

/// Sets up [`Nav`] and [`nav_step`].
pub struct NavPlugin {
    mesh: NavMesh,
}

impl NavPlugin {
    /// Agents on `mesh`, from [`bake`] or built any other way.
    pub fn new(mesh: NavMesh) -> Self {
        Self { mesh }
    }
}

impl Plugin for NavPlugin {
    fn build(self, app: &mut App) {
        app.resource(Nav {
            mesh: self.mesh,
            crowd: Crowd::new(),
        })
        .system(nav_step);
        app.world.on_remove::<NavAgent>(|w, _, agent| {
            let id = agent.id;
            // An id the crowd no longer knows was dropped with the old mesh.
            match w.get_resource_mut::<Nav>() {
                Some(nav) => {
                    let _ = nav.crowd.remove_agent(id);
                }
                // Lent out by `with_resource`: when commands are next applied.
                None => w.commands().add(move |w| {
                    if let Some(nav) = w.get_resource_mut::<Nav>() {
                        let _ = nav.crowd.remove_agent(id);
                    }
                }),
            }
        });
    }
}

/// Builds a navigation mesh from the visible meshes at and under `roots`, where
/// they stand now. What faces up gently enough is ground, and everything is an
/// obstacle, so pass the level and not the things that move about in it.
pub fn bake(
    w: &mut World,
    roots: &[Entity],
    config: &NavMeshConfig,
) -> Result<NavMesh, BuildError> {
    w.scene.update_world();
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for &root in roots {
        w.scene.arena.traverse_visible(root, &mut |_, node| {
            let (geometry, places) = match &node.kind {
                ObjectKind::Mesh(mesh) => (&mesh.geometry, vec![node.matrix_world]),
                ObjectKind::InstancedMesh(mesh) => {
                    let place = |m: &Matrix4| node.matrix_world.multiply(m);
                    (&mesh.geometry, mesh.transforms.iter().map(place).collect())
                }
                _ => return,
            };
            let Some(positions) = geometry.positions() else {
                return;
            };
            let positions: Vec<Vector3> = positions.collect();
            for place in places {
                let base = vertices.len() as u32;
                vertices.extend(positions.iter().map(|p| p.apply_matrix4(&place)));
                // A mirroring turns the triangles over, and which way they face
                // is what makes ground.
                let mirrored = place.determinant() < 0.0;
                for t in 0..geometry.triangle_count() {
                    let [a, b, c] = geometry.triangle(t);
                    let (b, c) = if mirrored { (c, b) } else { (b, c) };
                    indices.extend([base + a, base + b, base + c]);
                }
            }
        });
    }
    NavMesh::build(&vertices, &indices, config)
}

/// Sending entities about.
///
/// # Panics
///
/// All of these, if there is no [`Nav`]: add [`NavPlugin`] first.
pub trait Navigate {
    /// Make `entity` an agent, put on the mesh at the point nearest its node.
    /// It stands there until sent somewhere. One that was an agent starts over.
    fn attach_agent(&mut self, entity: Entity, params: AgentParams) -> Result<(), CrowdError>;

    /// Send an agent to the point of the mesh nearest `target`, in the world.
    /// [`Arrived`] says when it gets there. On an error it keeps doing what it
    /// was doing.
    fn walk_to(&mut self, entity: Entity, target: Vector3) -> Result<(), CrowdError>;

    /// Stop an agent where it is.
    fn stop_walking(&mut self, entity: Entity) -> Result<(), CrowdError>;

    /// An entity's agent: its velocity, its state, where it is going.
    fn agent(&self, entity: Entity) -> Option<&Agent>;

    /// Replace the ground, as when a level changes shape. Every agent is put on
    /// the new mesh where it stands and sent on to where it was going. Those
    /// the mesh does not reach stop being agents, and are returned.
    fn set_nav_mesh(&mut self, mesh: NavMesh) -> Vec<Entity>;
}

impl Navigate for World {
    fn attach_agent(&mut self, entity: Entity, params: AgentParams) -> Result<(), CrowdError> {
        let Some((position, _)) = self.world_transform(entity) else {
            return Err(CrowdError::UnknownAgent);
        };
        let nav = self.resource_mut::<Nav>();
        let id = nav.crowd.add_agent(&nav.mesh, position, params)?;
        self.insert(entity, NavAgent { id, arrived: false });
        Ok(())
    }

    fn walk_to(&mut self, entity: Entity, target: Vector3) -> Result<(), CrowdError> {
        let id = agent_id(self, entity)?;
        let nav = self.resource_mut::<Nav>();
        nav.crowd.set_target(&nav.mesh, id, target)?;
        if let Some(agent) = self.get_mut::<NavAgent>(entity) {
            agent.arrived = false;
        }
        Ok(())
    }

    fn stop_walking(&mut self, entity: Entity) -> Result<(), CrowdError> {
        let id = agent_id(self, entity)?;
        self.resource_mut::<Nav>().crowd.clear_target(id)
    }

    fn agent(&self, entity: Entity) -> Option<&Agent> {
        let id = self.get::<NavAgent>(entity)?.id;
        self.resource::<Nav>().crowd.agent(id)
    }

    fn set_nav_mesh(&mut self, mesh: NavMesh) -> Vec<Entity> {
        let mut agents = Vec::new();
        self.each_ref::<(Entity, &NavAgent)>(|(entity, agent)| agents.push((entity, *agent)));
        self.resource_mut::<Nav>().mesh = mesh;
        let mut stranded = Vec::new();
        for (entity, NavAgent { id, arrived }) in agents {
            let Nav { mesh, crowd } = self.resource_mut::<Nav>();
            let Some(agent) = crowd.agent(id) else {
                continue;
            };
            let (position, params, target) = (agent.position(), *agent.params(), agent.target());
            // The old id stays dead: the crowd never hands out the same one.
            let _ = crowd.remove_agent(id);
            let Ok(id) = crowd.add_agent(mesh, position, params) else {
                self.remove::<NavAgent>(entity);
                stranded.push(entity);
                continue;
            };
            // A target the new mesh has no way to is given up.
            let sent = target.is_some_and(|to| crowd.set_target(mesh, id, to).is_ok());
            let arrived = arrived && sent;
            self.insert(entity, NavAgent { id, arrived });
        }
        stranded
    }
}

fn agent_id(w: &World, entity: Entity) -> Result<AgentId, CrowdError> {
    w.get::<NavAgent>(entity)
        .map(|agent| agent.id)
        .ok_or(CrowdError::UnknownAgent)
}

/// Move every agent by the frame's game time and put its node there.
pub fn nav_step(w: &mut World) {
    let delta = w.resource::<Time>().delta;
    let nav = w.resource_mut::<Nav>();
    nav.crowd.update(&nav.mesh, delta);
    let mut agents = Vec::new();
    w.each_ref::<(Entity, &NavAgent)>(|(entity, agent)| agents.push((entity, *agent)));
    for (entity, NavAgent { id, arrived }) in agents {
        let Some(agent) = w.resource::<Nav>().crowd.agent(id) else {
            continue;
        };
        let (position, now) = (agent.position(), agent.state() == AgentState::Arrived);
        let to_local = w.scene.arena.parent_world_matrix(entity).invert();
        if let Some(node) = w.scene.get_mut(entity) {
            node.position = position.apply_matrix4(&to_local);
        }
        // Once a journey: one that is jostled off its spot and steps back has
        // not arrived again.
        if now && !arrived {
            if let Some(agent) = w.get_mut::<NavAgent>(entity) {
                agent.arrived = true;
            }
            w.send(Arrived { entity });
        }
    }
}
