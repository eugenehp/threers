//! What can be wrong with a graph, a clip or a call.

use crate::params::{ParamId, ParamKind};

/// Every way building or driving an animation graph can fail.
///
/// Building is where almost all of these come from: a graph is checked once,
/// when its pieces are put together, so that evaluating it every frame has
/// nothing left to check and nothing to allocate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnimError {
    /// Two things that must cover the same joints do not.
    JointCount { expected: usize, found: usize },
    /// A joint index past the end of the skeleton.
    JointOutOfRange { joint: usize, joints: usize },
    /// A skeleton joint whose parent does not come before it.
    ParentOrder { joint: usize },
    /// A chain that needs "ancestor" above "joint" in the skeleton, and it is not.
    NotAncestor { ancestor: usize, joint: usize },
    /// A number that has to be finite is not. "what" names it.
    NonFinite { what: &'static str },
    /// A clip or a transition whose length is not a finite time, or a clip
    /// whose length is not above zero.
    BadDuration,
    /// Keys of a track out of time order, or outside the clip, at this index.
    KeyOrder { index: usize },
    /// A rotation of zero length, which is no rotation at all.
    ZeroRotation,
    /// A parameter name used twice.
    DuplicateParam { existing: ParamId },
    /// A parameter id that this parameter set never handed out.
    UnknownParam { id: ParamId },
    /// A parameter of one type used where another is needed.
    ParamType {
        id: ParamId,
        expected: ParamKind,
        found: ParamKind,
    },
    /// A node id this tree never handed out.
    UnknownNode { node: u32 },
    /// A blend with nothing in it, or a tree with no nodes.
    Empty,
    /// As many weights as poses are needed.
    WeightCount { expected: usize, found: usize },
    /// Every weight of a blend is zero, so there is nothing to average.
    ZeroWeights,
    /// Thresholds of a 1D blend space must strictly increase; this one does not.
    ThresholdOrder { index: usize },
    /// Two samples of a 2D blend space at the same point.
    DuplicateSample { first: usize, second: usize },
    /// An event placed outside its clip.
    EventTime,
    /// A state id this machine never handed out.
    UnknownState { state: u32 },
    /// A sub state machine id this machine never handed out.
    UnknownMachine { machine: u32 },
    /// A (sub) state machine with no state to enter.
    NoEntry { machine: u32 },
    /// An entry that is not directly inside the machine it is the entry of.
    EntryOutside { machine: u32 },
    /// A layer index past the last layer.
    UnknownLayer { layer: usize },
    /// A time step that is negative or not finite.
    BadStep,
    /// A parameter out of the range it means something in. "what" names it.
    OutOfRange { what: &'static str },
}

impl std::fmt::Display for AnimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::JointCount { expected, found } => {
                write!(f, "expected {expected} joints, found {found}")
            }
            Self::JointOutOfRange { joint, joints } => {
                write!(f, "joint {joint} is out of range of {joints} joints")
            }
            Self::ParentOrder { joint } => {
                write!(f, "the parent of joint {joint} does not come before it")
            }
            Self::NotAncestor { ancestor, joint } => {
                write!(f, "joint {ancestor} is not an ancestor of joint {joint}")
            }
            Self::NonFinite { what } => write!(f, "{what} is not finite"),
            Self::BadDuration => write!(f, "a duration that is not a usable length of time"),
            Self::KeyOrder { index } => {
                write!(f, "key {index} is out of time order or outside the clip")
            }
            Self::ZeroRotation => write!(f, "a rotation quaternion of zero length"),
            Self::DuplicateParam { existing } => {
                write!(f, "the name is already taken by parameter {}", existing.0)
            }
            Self::UnknownParam { id } => write!(f, "no parameter {}", id.0),
            Self::ParamType {
                id,
                expected,
                found,
            } => {
                write!(
                    f,
                    "parameter {} is {found:?}, where {expected:?} is needed",
                    id.0
                )
            }
            Self::UnknownNode { node } => write!(f, "no node {node} in this tree"),
            Self::Empty => write!(f, "nothing to blend"),
            Self::WeightCount { expected, found } => {
                write!(f, "expected {expected} weights, found {found}")
            }
            Self::ZeroWeights => write!(f, "every blend weight is zero"),
            Self::ThresholdOrder { index } => {
                write!(f, "threshold {index} does not come after the one before it")
            }
            Self::DuplicateSample { first, second } => {
                write!(f, "samples {first} and {second} are at the same point")
            }
            Self::EventTime => write!(f, "an event outside its clip"),
            Self::UnknownState { state } => write!(f, "no state {state} in this machine"),
            Self::UnknownMachine { machine } => write!(f, "no sub state machine {machine}"),
            Self::NoEntry { machine } => write!(f, "state machine {machine} has no entry state"),
            Self::EntryOutside { machine } => {
                write!(
                    f,
                    "the entry of state machine {machine} is not directly inside it"
                )
            }
            Self::UnknownLayer { layer } => write!(f, "no layer {layer}"),
            Self::BadStep => write!(f, "a time step that is negative or not finite"),
            Self::OutOfRange { what } => write!(f, "{what} is out of range"),
        }
    }
}

impl std::error::Error for AnimError {}
