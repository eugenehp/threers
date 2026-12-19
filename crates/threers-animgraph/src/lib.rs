//! Animation state machines and blend trees over sampled poses, independent
//! of any renderer.
//!
//! The pieces, from the bottom up:
//!
//! - A [Pose] is a local [Transform] (translation, rotation, scale) per
//!   joint of a [Skeleton]. A [ClipSource] gives the pose at a time;
//!   [KeyframeClip] is the plain implementation.
//! - A [BlendTree] combines clips: weighted blends, [1D](BlendTree::blend_1d)
//!   and [2D](BlendTree::blend_2d) blend spaces, additive and masked layers,
//!   and two corrections applied after blending, [TwoBoneIk] and [LookAt].
//!   All clips of a tree run in step, as fractions of their own lengths.
//! - A [StateMachine] holds states, each with a tree, and [Transition]s
//!   between them: conditions over typed [Params], exit times, cross-fades
//!   with [easing curves](threers_math::easing::Easing), interruption, sub
//!   state machines and any-state transitions.
//! - An [Animator] stacks state machines as [Layer]s and is what a game
//!   updates each frame. It reports clip [Event]s, each exactly once per
//!   crossing whatever the step, and can extract [root motion](RootMotion).
//!
//! Graphs are checked when built, and return [AnimError] for what is wrong
//! with them. After that an update allocates nothing and is deterministic.
//!
//! Time runs forward only: playback speeds below zero are read as zero.
//!
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod animator;
mod blend_space;
mod clip;
mod error;
mod events;
mod ik;
mod machine;
mod machine_run;
mod params;
mod pose;
mod root_motion;
mod skeleton;
mod tree;
mod tree_eval;

pub use animator::{Animator, Layer, LayerMode};
pub use blend_space::{blend_1d, BlendSpace2D, Weights2D};
pub use clip::{wrap_time, AdditiveClip, ClipSource, Key, KeyframeClip};
pub use error::AnimError;
pub use events::{Event, EventBuffer, EventSink, EventTag, NoEvents, Span};
pub use ik::{LookAt, PostProcess, TwoBoneIk};
pub use machine::{
    Condition, FadeStatus, FadeTime, FloatTest, IntTest, Interruption, MachineId, Source, State,
    StateId, StateMachine, Target, Transition, TransitionId,
};
pub use params::{ParamId, ParamKind, ParamValue, Params, Weight};
pub use pose::{nlerp, JointMask, Pose, Transform};
pub use root_motion::{RootDelta, RootMotion, RootRotation};
pub use skeleton::Skeleton;
pub use tree::{BlendTree, NodeId};
