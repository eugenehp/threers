//! The whole of one character's animation: parameters, layers, corrections.

use crate::error::AnimError;
use crate::events::EventSink;
use crate::ik::PostProcess;
use crate::machine::StateMachine;
use crate::params::{Params, Weight};
use crate::pose::{add_delta, JointMask, Pose};
use crate::root_motion::{RootDelta, RootMotion};
use crate::skeleton::Skeleton;
use std::sync::Arc;

/// How a layer's pose joins the layers below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayerMode {
    /// Each joint moves toward the layer's pose.
    #[default]
    Override,
    /// The layer's pose is read as offsets and laid over what is below. Its
    /// clips should be [AdditiveClip](crate::AdditiveClip)s.
    Additive,
}

/// One state machine in the stack, and how much say it has.
///
/// Layers are applied in order. The first is the base and is taken whole.
/// Each one after it changes the pose so far, per joint, by its weight (from
/// 0 to 1) times its mask's weight for the joint: an upper-body layer with a
/// mask over the spine and arms plays a reload over whatever the legs are
/// doing.
#[derive(Debug, Clone)]
pub struct Layer {
    pub machine: StateMachine,
    pub weight: Weight,
    pub mask: Option<JointMask>,
    pub mode: LayerMode,
}

impl Layer {
    /// A layer at full weight over every joint.
    pub fn new(machine: StateMachine) -> Self {
        Self {
            machine,
            weight: Weight::Constant(1.0),
            mask: None,
            mode: LayerMode::Override,
        }
    }

    pub fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight;
        self
    }

    pub fn mask(mut self, mask: JointMask) -> Self {
        self.mask = Some(mask);
        self
    }

    pub fn mode(mut self, mode: LayerMode) -> Self {
        self.mode = mode;
        self
    }
}

/// A character's animation graph: parameters in, a pose (and events, and a
/// root step) out, once per update.
///
/// Everything is checked as it is added, and all buffers are sized then.
/// [update](Self::update) allocates nothing, and what it produces depends
/// only on the graph, the parameters and the sequence of time steps: two
/// animators built alike and driven alike produce the same bits.
#[derive(Debug, Clone)]
pub struct Animator {
    skeleton: Arc<Skeleton>,
    params: Params,
    layers: Vec<Layer>,
    post: Vec<PostProcess>,
    root_motion: Option<RootMotion>,
    pose: Pose,
    root_step: RootDelta,
}

impl Animator {
    /// An animator with no layers yet. The parameters are those the layers'
    /// graphs were written against.
    pub fn new(skeleton: Arc<Skeleton>, params: Params) -> Self {
        let pose = Pose::new(skeleton.len());
        Self {
            skeleton,
            params,
            layers: Vec::new(),
            post: Vec::new(),
            root_motion: None,
            pose,
            root_step: RootDelta::IDENTITY,
        }
    }

    /// Adds a layer on top of those already there, after checking all of it
    /// against the skeleton and the parameters. Returns its index.
    pub fn add_layer(&mut self, mut layer: Layer) -> Result<usize, AnimError> {
        let joints = self.skeleton.len();
        layer.weight.check(&self.params)?;
        if let Some(mask) = &layer.mask
            && mask.len() != joints
        {
            return Err(AnimError::JointCount {
                expected: joints,
                found: mask.len(),
            });
        }
        layer.machine.bind(&self.params, joints)?;
        // Only the base layer moves the character.
        let root_motion = if self.layers.is_empty() {
            self.root_motion
        } else {
            None
        };
        for state in &mut layer.machine.states {
            state.tree.set_root_motion(root_motion)?;
        }
        self.layers.push(layer);
        Ok(self.layers.len() - 1)
    }

    /// Adds a correction applied to the finished pose, after all layers and
    /// after the corrections added before it.
    pub fn add_post(&mut self, op: PostProcess) -> Result<(), AnimError> {
        op.check_chain(&self.skeleton)?;
        op.check_params(&self.params)?;
        self.post.push(op);
        Ok(())
    }

    /// Turns root motion on or off. It is taken from the base layer: with it
    /// on, the pose comes out with the root joint's travel removed and
    /// [root_step](Self::root_step) gives the travel of each update.
    pub fn set_root_motion(&mut self, root_motion: Option<RootMotion>) -> Result<(), AnimError> {
        if let Some(rm) = &root_motion {
            self.skeleton.check_joint(rm.joint)?;
        }
        self.root_motion = root_motion;
        if let Some(base) = self.layers.first_mut() {
            for state in &mut base.machine.states {
                state.tree.set_root_motion(root_motion)?;
            }
        }
        Ok(())
    }

    pub fn skeleton(&self) -> &Arc<Skeleton> {
        &self.skeleton
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    /// The parameters, to set them. Parameters may also be added; the ids
    /// already handed out stay as they are.
    pub fn params_mut(&mut self) -> &mut Params {
        &mut self.params
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    /// A layer's state machine, to see what it is doing.
    pub fn machine(&self, layer: usize) -> Result<&StateMachine, AnimError> {
        self.layers
            .get(layer)
            .map(|l| &l.machine)
            .ok_or(AnimError::UnknownLayer { layer })
    }

    /// The pose of the last update. Before the first, the identity pose.
    pub fn pose(&self) -> &Pose {
        &self.pose
    }

    /// How far the root travelled during the last update, as a step in the
    /// character's own frame; the identity when root motion is off.
    pub fn root_step(&self) -> RootDelta {
        self.root_step
    }

    /// Runs every layer for "seconds" and works out the new pose. Events of
    /// clips crossed on the way go to "sink".
    ///
    /// A step of zero is allowed: transitions whose conditions hold fire,
    /// and the pose is worked out afresh from the parameters as they are.
    pub fn update<S: EventSink + ?Sized>(
        &mut self,
        seconds: f32,
        sink: &mut S,
    ) -> Result<(), AnimError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(AnimError::BadStep);
        }
        self.root_step = RootDelta::IDENTITY;
        for (index, layer) in self.layers.iter_mut().enumerate() {
            let step = layer
                .machine
                .update(seconds as f64, &mut self.params, index as u32, sink);
            if index == 0 {
                self.root_step = step;
            }
        }
        let out = self.pose.joints_mut();
        for (index, layer) in self.layers.iter_mut().enumerate() {
            let pose = layer.machine.blend(&self.params);
            if index == 0 {
                out.copy_from_slice(pose);
                continue;
            }
            let weight = layer.weight.value(&self.params);
            let weight = if weight.is_finite() {
                weight.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if weight == 0.0 {
                continue;
            }
            for (joint, (o, p)) in out.iter_mut().zip(pose).enumerate() {
                let w = weight * layer.mask.as_ref().map_or(1.0, |m| m.weight(joint));
                *o = match layer.mode {
                    LayerMode::Override => o.lerp(p, w),
                    LayerMode::Additive => add_delta(o, p, w),
                };
            }
        }
        for op in &self.post {
            op.apply(&self.skeleton, &self.params, out);
        }
        Ok(())
    }
}
