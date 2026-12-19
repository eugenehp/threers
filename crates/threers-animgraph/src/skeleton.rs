//! Which joint hangs off which.

use crate::error::AnimError;
use crate::pose::{JointMask, Pose, Transform};
use threers_math::{Quaternion, Vector3};

/// The hierarchy poses are laid over: a parent for every joint but the roots,
/// with parents always before their children, so one pass from the front
/// reaches every joint after its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skeleton {
    parents: Vec<Option<usize>>,
}

impl Skeleton {
    /// A skeleton from each joint's parent. A parent must have a lower index
    /// than its child.
    pub fn new(parents: Vec<Option<usize>>) -> Result<Self, AnimError> {
        for (joint, parent) in parents.iter().enumerate() {
            if parent.is_some_and(|p| p >= joint) {
                return Err(AnimError::ParentOrder { joint });
            }
        }
        Ok(Self { parents })
    }

    /// Joints with no hierarchy between them: enough for blending, which
    /// never looks at parents.
    pub fn flat(joints: usize) -> Self {
        Self {
            parents: vec![None; joints],
        }
    }

    /// A single chain: joint 0 is the root and each joint hangs off the one
    /// before it.
    pub fn chain(joints: usize) -> Self {
        Self {
            parents: (0..joints).map(|j| j.checked_sub(1)).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.parents.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parents.is_empty()
    }

    /// The parent of a joint; "None" for a root and for a joint out of range.
    pub fn parent(&self, joint: usize) -> Option<usize> {
        self.parents.get(joint).copied().flatten()
    }

    /// Whether "ancestor" is strictly above "joint".
    pub fn is_ancestor(&self, ancestor: usize, joint: usize) -> bool {
        let mut cur = self.parent(joint);
        while let Some(p) = cur {
            if p == ancestor {
                return true;
            }
            cur = self.parent(p);
        }
        false
    }

    pub(crate) fn check_joint(&self, joint: usize) -> Result<(), AnimError> {
        if joint < self.len() {
            Ok(())
        } else {
            Err(AnimError::JointOutOfRange {
                joint,
                joints: self.len(),
            })
        }
    }

    /// A mask that takes a joint and everything below it fully and nothing else.
    pub fn subtree_mask(&self, root: usize) -> Result<JointMask, AnimError> {
        self.check_joint(root)?;
        let weights = (0..self.len())
            .map(|j| {
                if j == root || self.is_ancestor(root, j) {
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        JointMask::new(weights)
    }

    /// Where a joint's origin is in model space, walking up its ancestors.
    /// Scales along the way are applied.
    pub(crate) fn position_of(&self, pose: &[Transform], joint: usize) -> Vector3 {
        let mut p = pose[joint].translation;
        let mut cur = self.parents[joint];
        while let Some(a) = cur {
            p = pose[a].point(p);
            cur = self.parents[a];
        }
        p
    }

    /// A joint's orientation in model space: the product of the rotations
    /// from the root down. Exact when scales above it are uniform.
    pub(crate) fn rotation_of(&self, pose: &[Transform], joint: usize) -> Quaternion {
        let mut q = pose[joint].rotation;
        let mut cur = self.parents[joint];
        while let Some(a) = cur {
            q = pose[a].rotation.multiply(q);
            cur = self.parents[a];
        }
        q.normalize()
    }

    /// The model-space orientation of a joint's parent; identity for a root.
    pub(crate) fn parent_rotation_of(&self, pose: &[Transform], joint: usize) -> Quaternion {
        self.parents[joint].map_or(Quaternion::IDENTITY, |p| self.rotation_of(pose, p))
    }

    fn check_pose(&self, pose: &Pose, joint: usize) -> Result<(), AnimError> {
        if pose.len() != self.len() {
            return Err(AnimError::JointCount {
                expected: self.len(),
                found: pose.len(),
            });
        }
        self.check_joint(joint)
    }

    /// Where a joint's origin is in model space under a pose.
    pub fn model_position(&self, pose: &Pose, joint: usize) -> Result<Vector3, AnimError> {
        self.check_pose(pose, joint)?;
        Ok(self.position_of(pose.joints(), joint))
    }

    /// A joint's orientation in model space under a pose. Exact when the
    /// scales above the joint are uniform.
    pub fn model_rotation(&self, pose: &Pose, joint: usize) -> Result<Quaternion, AnimError> {
        self.check_pose(pose, joint)?;
        Ok(self.rotation_of(pose.joints(), joint))
    }
}
