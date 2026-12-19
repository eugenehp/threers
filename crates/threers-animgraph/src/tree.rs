//! Blend trees: how a state's pose is put together from clips.
//!
//! A tree is built bottom up. Each call that adds a node names the nodes it
//! reads, which must already exist, so a tree can never contain a loop and
//! its nodes are already in an order in which each comes after everything it
//! reads. Evaluating is one sweep along that order.
//!
//! One clock drives a whole tree, and it counts laps, not seconds. Every
//! clip in the tree is at the same fraction of its own length at any moment:
//! a 1.0 s walk and a 0.6 s run blended together both put the left foot down
//! at the same instant, because both are (say) 30% through their lap. How
//! long a lap takes is blended too, by the same weights as the poses, so
//! halfway between that walk and run a lap takes 0.8 s. The alternative,
//! letting each clip run at its own rate, has the feet of the two clips
//! drift in and out of step, and a blend of a foot on the ground with a foot
//! in the air is a foot sliding through the floor.

use crate::blend_space::BlendSpace2D;
use crate::clip::ClipSource;
use crate::error::AnimError;
use crate::events::ClipEvent;
use crate::ik::{LookAt, PostProcess, TwoBoneIk};
use crate::params::{ParamId, Params, Weight};
use crate::pose::{JointMask, Transform};
use crate::root_motion::{RootDelta, RootMotion};
use crate::skeleton::Skeleton;
use std::sync::Arc;
use threers_math::Vector2;

/// A handle to a node of a [BlendTree].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    Clip {
        clip: Arc<dyn ClipSource>,
        events: Vec<ClipEvent>,
    },
    Blend {
        weights: Vec<Weight>,
    },
    Blend1D {
        param: ParamId,
        thresholds: Vec<f32>,
    },
    Blend2D {
        x: ParamId,
        y: ParamId,
        space: BlendSpace2D,
    },
    Additive {
        weight: Weight,
        mask: Option<JointMask>,
    },
    Masked {
        weight: Weight,
        mask: JointMask,
    },
    Post(PostProcess),
}

#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub kind: Kind,
    /// The nodes this one reads: all with lower indices than its own.
    pub inputs: Vec<usize>,
}

/// A tree of blend nodes over one skeleton, with the buffers it evaluates into.
///
/// All memory a tree will ever use is taken as its nodes are added: a pose
/// per node, and a weight per input. Evaluating allocates nothing.
#[derive(Debug, Clone)]
pub struct BlendTree {
    pub(crate) skeleton: Arc<Skeleton>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) root: usize,
    pub(crate) root_motion: Option<RootMotion>,
    /// Per node: the pose it last evaluated to.
    pub(crate) poses: Vec<Vec<Transform>>,
    /// Per node, per input: the input's share of the node.
    pub(crate) weights: Vec<Vec<f32>>,
    /// Per node: seconds a lap takes.
    pub(crate) durations: Vec<f32>,
    /// Per node: its share of the tree's output.
    pub(crate) shares: Vec<f32>,
    /// Per node: the root step of the last advance.
    pub(crate) steps: Vec<RootDelta>,
}

impl BlendTree {
    /// An empty tree over a skeleton.
    pub fn new(skeleton: Arc<Skeleton>) -> Self {
        Self {
            skeleton,
            nodes: Vec::new(),
            root: 0,
            root_motion: None,
            poses: Vec::new(),
            weights: Vec::new(),
            durations: Vec::new(),
            shares: Vec::new(),
            steps: Vec::new(),
        }
    }

    /// A tree that is just one clip.
    pub fn from_clip(
        skeleton: Arc<Skeleton>,
        clip: Arc<dyn ClipSource>,
    ) -> Result<Self, AnimError> {
        let mut tree = Self::new(skeleton);
        tree.clip(clip)?;
        Ok(tree)
    }

    pub fn skeleton(&self) -> &Arc<Skeleton> {
        &self.skeleton
    }

    pub fn joint_count(&self) -> usize {
        self.skeleton.len()
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    fn input(&self, node: NodeId) -> Result<usize, AnimError> {
        let index = node.0 as usize;
        if index < self.nodes.len() {
            Ok(index)
        } else {
            Err(AnimError::UnknownNode { node: node.0 })
        }
    }

    fn mask(&self, mask: &JointMask) -> Result<(), AnimError> {
        if mask.len() == self.joint_count() {
            Ok(())
        } else {
            Err(AnimError::JointCount {
                expected: self.joint_count(),
                found: mask.len(),
            })
        }
    }

    /// Adds a node, which becomes the tree's output until another is added
    /// or [set_root](Self::set_root) says otherwise.
    fn push(&mut self, kind: Kind, inputs: Vec<usize>) -> NodeId {
        self.poses
            .push(vec![Transform::IDENTITY; self.joint_count()]);
        self.weights.push(vec![0.0; inputs.len()]);
        self.durations.push(1.0);
        self.shares.push(0.0);
        self.steps.push(RootDelta::IDENTITY);
        self.nodes.push(Node { kind, inputs });
        self.root = self.nodes.len() - 1;
        NodeId(self.root as u32)
    }

    /// A node that plays a clip.
    pub fn clip(&mut self, clip: Arc<dyn ClipSource>) -> Result<NodeId, AnimError> {
        if clip.joint_count() != self.joint_count() {
            return Err(AnimError::JointCount {
                expected: self.joint_count(),
                found: clip.joint_count(),
            });
        }
        let duration = clip.duration();
        if !duration.is_finite() || duration <= 0.0 {
            return Err(AnimError::BadDuration);
        }
        Ok(self.push(
            Kind::Clip {
                clip,
                events: Vec::new(),
            },
            Vec::new(),
        ))
    }

    /// Marks a time, in seconds from its start, on a clip node's clip. Each
    /// time playback passes the mark an [Event](crate::Event) carrying "id"
    /// is reported.
    pub fn add_event(&mut self, node: NodeId, time: f32, id: u32) -> Result<(), AnimError> {
        let index = self.input(node)?;
        let Kind::Clip { clip, events } = &mut self.nodes[index].kind else {
            return Err(AnimError::UnknownNode { node: node.0 });
        };
        let duration = clip.duration();
        if !time.is_finite() || time < 0.0 || time > duration {
            return Err(AnimError::EventTime);
        }
        let phase = (time as f64 / duration as f64).clamp(0.0, 1.0);
        // Kept in time order; marks at the same time keep the order given.
        let at = events.partition_point(|e| e.phase <= phase);
        events.insert(at, ClipEvent { phase, id });
        Ok(())
    }

    /// The average of several nodes by weights read each frame. The weights
    /// are divided by their sum; negative ones count as zero; if all are
    /// zero the first input is taken whole.
    pub fn blend(&mut self, inputs: &[(NodeId, Weight)]) -> Result<NodeId, AnimError> {
        if inputs.is_empty() {
            return Err(AnimError::Empty);
        }
        let mut nodes = Vec::with_capacity(inputs.len());
        for (node, weight) in inputs {
            nodes.push(self.input(*node)?);
            if let Weight::Constant(w) = weight
                && !w.is_finite()
            {
                return Err(AnimError::NonFinite { what: "weight" });
            }
        }
        let weights = inputs.iter().map(|(_, w)| *w).collect();
        Ok(self.push(Kind::Blend { weights }, nodes))
    }

    /// A 1D blend space: nodes placed at thresholds along one number (a
    /// float or int parameter), blended two at a time by where the number
    /// falls between them. Thresholds must strictly increase.
    pub fn blend_1d(
        &mut self,
        param: ParamId,
        samples: &[(f32, NodeId)],
    ) -> Result<NodeId, AnimError> {
        if samples.is_empty() {
            return Err(AnimError::Empty);
        }
        let mut nodes = Vec::with_capacity(samples.len());
        for (index, (threshold, node)) in samples.iter().enumerate() {
            if !threshold.is_finite() {
                return Err(AnimError::NonFinite { what: "threshold" });
            }
            if index > 0 && *threshold <= samples[index - 1].0 {
                return Err(AnimError::ThresholdOrder { index });
            }
            nodes.push(self.input(*node)?);
        }
        let thresholds = samples.iter().map(|(t, _)| *t).collect();
        Ok(self.push(Kind::Blend1D { param, thresholds }, nodes))
    }

    /// A 2D blend space: nodes placed at points of a plane spanned by two
    /// numbers, blended by the triangle the point asked for falls in (see
    /// [BlendSpace2D]).
    pub fn blend_2d(
        &mut self,
        x: ParamId,
        y: ParamId,
        samples: &[(Vector2, NodeId)],
    ) -> Result<NodeId, AnimError> {
        let points: Vec<Vector2> = samples.iter().map(|(p, _)| *p).collect();
        let space = BlendSpace2D::new(&points)?;
        let mut nodes = Vec::with_capacity(samples.len());
        for (_, node) in samples {
            nodes.push(self.input(*node)?);
        }
        Ok(self.push(Kind::Blend2D { x, y, space }, nodes))
    }

    /// "base" with "delta" laid over it: the delta node's pose is read as
    /// offsets (see [AdditiveClip](crate::AdditiveClip)), applied by "weight"
    /// (0 to 1), per joint times the mask if there is one.
    pub fn additive(
        &mut self,
        base: NodeId,
        delta: NodeId,
        weight: Weight,
        mask: Option<JointMask>,
    ) -> Result<NodeId, AnimError> {
        let inputs = vec![self.input(base)?, self.input(delta)?];
        if let Some(mask) = &mask {
            self.mask(mask)?;
        }
        Ok(self.push(Kind::Additive { weight, mask }, inputs))
    }

    /// "base" with some joints taken from "overlay": each joint moves toward
    /// the overlay by "weight" (0 to 1) times its mask weight. A wave of the
    /// arm over a walk is the wave masked to the arm.
    pub fn masked(
        &mut self,
        base: NodeId,
        overlay: NodeId,
        weight: Weight,
        mask: JointMask,
    ) -> Result<NodeId, AnimError> {
        let inputs = vec![self.input(base)?, self.input(overlay)?];
        self.mask(&mask)?;
        Ok(self.push(Kind::Masked { weight, mask }, inputs))
    }

    /// "input" with a two-bone IK solve applied.
    pub fn two_bone_ik(&mut self, input: NodeId, ik: TwoBoneIk) -> Result<NodeId, AnimError> {
        self.post(input, PostProcess::TwoBoneIk(ik))
    }

    /// "input" with a joint turned to look at a target.
    pub fn look_at(&mut self, input: NodeId, look: LookAt) -> Result<NodeId, AnimError> {
        self.post(input, PostProcess::LookAt(look))
    }

    /// "input" with a correction applied.
    pub fn post(&mut self, input: NodeId, op: PostProcess) -> Result<NodeId, AnimError> {
        let inputs = vec![self.input(input)?];
        op.check_chain(&self.skeleton)?;
        Ok(self.push(Kind::Post(op), inputs))
    }

    /// Which node is the tree's output. Without this it is the last one added.
    pub fn set_root(&mut self, node: NodeId) -> Result<(), AnimError> {
        self.root = self.input(node)?;
        Ok(())
    }

    /// Turns root motion on or off: with it on, the clips' poses come out
    /// with the root joint's travel removed and [advance](Self::advance)
    /// returns that travel.
    pub fn set_root_motion(&mut self, root_motion: Option<RootMotion>) -> Result<(), AnimError> {
        if let Some(rm) = &root_motion {
            self.skeleton.check_joint(rm.joint)?;
        }
        self.root_motion = root_motion;
        Ok(())
    }

    /// Checks every parameter the tree reads against a parameter set: that
    /// it exists and has the type it is read as.
    pub fn check_params(&self, params: &Params) -> Result<(), AnimError> {
        if self.nodes.is_empty() {
            return Err(AnimError::Empty);
        }
        for node in &self.nodes {
            match &node.kind {
                Kind::Clip { .. } => {}
                Kind::Blend { weights } => {
                    for w in weights {
                        w.check(params)?;
                    }
                }
                Kind::Blend1D { param, .. } => params.expect_number(*param)?,
                Kind::Blend2D { x, y, .. } => {
                    params.expect_number(*x)?;
                    params.expect_number(*y)?;
                }
                Kind::Additive { weight, .. } | Kind::Masked { weight, .. } => {
                    weight.check(params)?
                }
                Kind::Post(op) => op.check_params(params)?,
            }
        }
        Ok(())
    }
}
