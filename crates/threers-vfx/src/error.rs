//! What can be wrong with an effect description or a time step.

use std::fmt;

/// Which list of an [`Effect`](crate::Effect) a faulty module sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Spawn,
    Init,
    Update,
    Render,
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Stage::Spawn => "spawn",
            Stage::Init => "init",
            Stage::Update => "update",
            Stage::Render => "render",
        })
    }
}

/// What is wrong with a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// NaN or infinite. WGSL has no literal for either, and a simulation fed
    /// one never recovers.
    NonFinite,
    /// Below zero where only zero and up mean anything.
    Negative,
    /// A direction of zero length: there is no axis to normalise.
    ZeroLength,
    /// A range whose lower end is above its upper end.
    MinAboveMax,
    /// A curve or gradient with no keys.
    Empty,
    /// Curve keys whose times go backwards.
    Unsorted,
    /// Outside the range the field's documentation gives.
    OutOfRange,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Problem::NonFinite => "is not finite",
            Problem::Negative => "is negative",
            Problem::ZeroLength => "has zero length",
            Problem::MinAboveMax => "has its minimum above its maximum",
            Problem::Empty => "has no keys",
            Problem::Unsorted => "has keys out of order",
            Problem::OutOfRange => "is out of range",
        })
    }
}

/// Why an [`Effect`](crate::Effect) was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectError {
    /// A capacity of zero: there is no slot to put a particle in.
    ZeroCapacity,
    /// A capacity above [`MAX_CAPACITY`](crate::MAX_CAPACITY).
    CapacityTooLarge,
    /// More than [`MAX_SPAWNERS`](crate::MAX_SPAWNERS) spawn modules.
    TooManySpawners,
    /// A field of one module is unusable.
    Field {
        stage: Stage,
        /// The module's position in its list.
        index: usize,
        field: &'static str,
        problem: Problem,
    },
}

impl fmt::Display for EffectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EffectError::ZeroCapacity => f.write_str("effect capacity is zero"),
            EffectError::CapacityTooLarge => {
                f.write_str("effect capacity is above the 16777216 particle limit")
            }
            EffectError::TooManySpawners => f.write_str("effect has too many spawn modules"),
            EffectError::Field {
                stage,
                index,
                field,
                problem,
            } => {
                write!(f, "{stage} module {index}: {field} {problem}")
            }
        }
    }
}

impl std::error::Error for EffectError {}

/// Why a simulation step was refused.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StepError {
    /// The time step was negative, NaN or infinite. Nothing was changed.
    BadTimeStep(f32),
}

impl fmt::Display for StepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StepError::BadTimeStep(dt) => {
                write!(f, "time step {dt} is not a finite, non-negative number")
            }
        }
    }
}

impl std::error::Error for StepError {}
