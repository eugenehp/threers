//! Blend trees, layers and root motion on scene nodes, from
//! [`threers-animgraph`](threers_animgraph).
//!
//! [`Animator`](crate::animator::Animator) is enough for "idle, run, jump".
//! This is for the character that needs more: a walk blended into a run by
//! speed, a wave laid over either, feet that do not slide.
//!
//! A [`Rig`] is the nodes under an entity, as a skeleton. It turns the
//! [`AnimationClip`]s a loader gives into clips a graph can play, and an
//! [`AnimGraph`] component writes the graph's pose back to the nodes each frame:
//!
//! ```
//! # use threers::animation::{AnimationClip, KeyframeTrack, TrackTarget};
//! use threers_ecs::anim_graph::*;
//! use threers_ecs::prelude::*;
//!
//! let mut app = App::new();
//! app.plugin(AnimGraphPlugin);
//! let character = app.world.spawn(Object3D::group());
//! let hip = app.world.spawn_under(character, Object3D::group());
//! # let clip = |to: f32| AnimationClip::new("", 1.0, vec![KeyframeTrack::vector(
//! #     hip, TrackTarget::Position, vec![0.0, 1.0],
//! #     vec![Vector3::ZERO, Vector3::new(0.0, to, 0.0)])]);
//! # let (walk, run) = (clip(1.0), clip(3.0));
//!
//! let rig = Rig::of(&app.world, character);
//! let mut params = Params::new();
//! let speed = params.add_float("speed", 0.5)?;
//! let mut tree = BlendTree::new(rig.skeleton().clone());
//! let walk = tree.clip(rig.clip(&app.world, &walk)?)?;
//! let run = tree.clip(rig.clip(&app.world, &run)?)?;
//! let gait = tree.blend_1d(speed, &[(0.0, walk), (1.0, run)])?;
//! tree.set_root(gait)?;
//!
//! let mut machine = StateMachine::new();
//! machine.add_state(State::new("move", tree));
//! let mut graph = Animator::new(rig.skeleton().clone(), params);
//! graph.add_layer(Layer::new(machine))?;
//! app.world.insert(character, AnimGraph::new(&rig, graph)?);
//!
//! app.frame(0.5);
//! // Half way through both, half way between them.
//! assert!((app.world.node(hip).unwrap().position.y - 1.0).abs() < 1e-4);
//! # Ok::<(), AnimError>(())
//! ```

use crate::app::{App, Plugin, Time};
use crate::world::{Component, Entity, World};
use std::collections::HashMap;
use std::sync::Arc;
use threers::animation::{AnimationClip, KeyframeTrack, TrackTarget, TrackValues};
pub use threers_animgraph::{
    AdditiveClip, AnimError, Animator, BlendTree, ClipSource, Condition, Event as ClipEvent,
    EventBuffer, EventTag, JointMask, Layer, LayerMode, LookAt, Params, PostProcess, RootMotion,
    RootRotation, Skeleton, State, StateMachine, Transform, Transition, TwoBoneIk, Weight,
};

/// The nodes under an entity as a skeleton: joint `i` is node `joints()[i]`.
///
/// The entity itself is not a joint. It is what root motion moves, and the game
/// may move it too.
#[derive(Debug, Clone)]
pub struct Rig {
    joints: Vec<Entity>,
    skeleton: Arc<Skeleton>,
}

impl Rig {
    /// Every node below `root`, as they are now. One with no nodes below it
    /// gives a skeleton with no joints.
    pub fn of(w: &World, root: Entity) -> Self {
        let mut joints = Vec::new();
        let mut parents = Vec::new();
        let mut index = HashMap::new();
        // Depth first, so a parent always comes before its children.
        w.scene.arena.traverse(root, &mut |id, node| {
            if id == root {
                return;
            }
            parents.push(node.parent.and_then(|p| index.get(&p).copied()));
            index.insert(id, joints.len());
            joints.push(id);
        });
        let skeleton = Skeleton::new(parents).expect("parents come before their children");
        Self {
            joints,
            skeleton: Arc::new(skeleton),
        }
    }

    /// The node of each joint.
    pub fn joints(&self) -> &[Entity] {
        &self.joints
    }

    /// The joint a node is, to name it in a mask, a chain or root motion.
    pub fn joint(&self, node: Entity) -> Option<usize> {
        self.joints.iter().position(|&j| j == node)
    }

    /// What graphs over this rig are built with.
    pub fn skeleton(&self) -> &Arc<Skeleton> {
        &self.skeleton
    }

    /// A scene clip as this rig's: the position, rotation and scale tracks of
    /// its joints. What a joint has no track for stays as its node has it now,
    /// so make clips from the rest pose, before anything has played. Tracks of
    /// other nodes, and of colours, morph weights and the like, are left out:
    /// an `AnimationMixer` can play those.
    pub fn clip(&self, w: &World, clip: &AnimationClip) -> Result<Arc<dyn ClipSource>, AnimError> {
        if !clip.duration.is_finite() || clip.duration <= 0.0 {
            return Err(AnimError::BadDuration);
        }
        let mut joints: Vec<JointTracks> = self
            .joints
            .iter()
            .map(|&id| JointTracks {
                rest: w.node(id).map_or(Transform::IDENTITY, |node| Transform {
                    translation: node.position,
                    rotation: node.quaternion,
                    scale: node.scale,
                }),
                ..Default::default()
            })
            .collect();
        for track in &clip.tracks {
            let Some(joint) = self.joint(track.object) else {
                continue;
            };
            let joint = &mut joints[joint];
            let (slot, keys) = match (track.target, &track.values) {
                (TrackTarget::Position, TrackValues::Vector(v)) => (&mut joint.position, v.len()),
                (TrackTarget::Scale, TrackValues::Vector(v)) => (&mut joint.scale, v.len()),
                (TrackTarget::Quaternion, TrackValues::Quaternion(v)) => {
                    (&mut joint.rotation, v.len())
                }
                _ => continue,
            };
            if keys > 0 && keys == track.times.len() {
                *slot = Some(track.clone());
            }
        }
        Ok(Arc::new(SceneClip {
            duration: clip.duration,
            joints,
        }))
    }
}

/// One joint of a [`SceneClip`].
#[derive(Debug, Clone, Default)]
struct JointTracks {
    rest: Transform,
    position: Option<KeyframeTrack>,
    rotation: Option<KeyframeTrack>,
    scale: Option<KeyframeTrack>,
}

/// A loader's clip, sampled by its own tracks, so a step stays a step.
#[derive(Debug)]
struct SceneClip {
    duration: f32,
    joints: Vec<JointTracks>,
}

impl ClipSource for SceneClip {
    fn joint_count(&self) -> usize {
        self.joints.len()
    }

    fn duration(&self) -> f32 {
        self.duration
    }

    fn sample_joint(&self, joint: usize, time: f32) -> Transform {
        let Some(joint) = self.joints.get(joint) else {
            return Transform::IDENTITY;
        };
        let vector = |track: &Option<KeyframeTrack>| track.as_ref()?.sample_vector(time);
        let rotation = joint.rotation.as_ref();
        Transform {
            translation: vector(&joint.position).unwrap_or(joint.rest.translation),
            rotation: rotation
                .and_then(|t| t.sample_quaternion(time))
                .map_or(joint.rest.rotation, |q| q.normalize()),
            scale: vector(&joint.scale).unwrap_or(joint.rest.scale),
        }
    }
}

/// A graph playing on the nodes under this entity.
pub struct AnimGraph {
    /// The graph: set its parameters through `params_mut`.
    pub animator: Animator,
    joints: Vec<Entity>,
    events: EventBuffer,
}
impl Component for AnimGraph {}

impl AnimGraph {
    /// `animator` on the nodes of `rig`, whose skeleton it must have been built
    /// with.
    pub fn new(rig: &Rig, animator: Animator) -> Result<Self, AnimError> {
        let (expected, found) = (rig.joints.len(), animator.skeleton().len());
        if expected != found {
            return Err(AnimError::JointCount { expected, found });
        }
        Ok(Self {
            animator,
            joints: rig.joints.clone(),
            events: EventBuffer::new(64),
        })
    }
}

/// A mark on a clip was crossed. An event: a footstep to sound, a hit to land.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimEvent {
    /// The entity whose [`AnimGraph`] it is.
    pub entity: Entity,
    /// Which mark, and how much its clip counted.
    pub event: ClipEvent,
}

/// Adds [`anim_graph_step`].
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimGraphPlugin;

impl Plugin for AnimGraphPlugin {
    fn build(self, app: &mut App) {
        app.system(anim_graph_step);
    }
}

/// Move every [`AnimGraph`] on by the frame's game time: pose its nodes, move
/// its entity by the root motion if the graph extracts any, and send an
/// [`AnimEvent`] for each mark crossed.
pub fn anim_graph_step(w: &mut World) {
    let delta = w.resource::<Time>().delta;
    let mut graphs = Vec::new();
    w.each_ref::<(Entity, &AnimGraph)>(|(id, _)| graphs.push(id));
    for id in graphs {
        let Some(graph) = w.get_mut::<AnimGraph>(id) else {
            continue;
        };
        graph.events.clear();
        // Refused only for a step that is negative or not a number.
        if graph.animator.update(delta, &mut graph.events).is_err() {
            continue;
        }
        let root = graph.animator.root_step();
        let events = graph.events.events().to_vec();
        let pose: Vec<(Entity, Transform)> = graph
            .joints
            .iter()
            .copied()
            .zip(graph.animator.pose().joints().iter().copied())
            .collect();
        for (joint, t) in pose {
            if let Some(node) = w.node_mut(joint) {
                node.position = t.translation;
                node.quaternion = t.rotation;
                node.scale = t.scale;
            }
        }
        if let Some(node) = w.node_mut(id) {
            let step = root.translation;
            let step = threers::math::Vector3::new(
                step.x * node.scale.x,
                step.y * node.scale.y,
                step.z * node.scale.z,
            );
            node.position = node.position + step.apply_quaternion(node.quaternion);
            node.quaternion = node.quaternion.multiply(root.rotation).normalize();
        }
        for event in events {
            w.send(AnimEvent { entity: id, event });
        }
    }
}
