//! The typed values a graph is driven by.

use crate::error::AnimError;
use threers_math::Vector3;

/// A handle to one parameter of a [Params].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParamId(pub u32);

/// The types a parameter can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Float,
    Int,
    Bool,
    /// A flag that stays up until a transition uses it, then drops.
    Trigger,
    /// A point or direction, for the targets of IK and look-at.
    Vector,
}

/// A parameter's value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamValue {
    Float(f32),
    Int(i32),
    Bool(bool),
    Trigger(bool),
    Vector(Vector3),
}

impl ParamValue {
    pub fn kind(&self) -> ParamKind {
        match self {
            Self::Float(_) => ParamKind::Float,
            Self::Int(_) => ParamKind::Int,
            Self::Bool(_) => ParamKind::Bool,
            Self::Trigger(_) => ParamKind::Trigger,
            Self::Vector(_) => ParamKind::Vector,
        }
    }
}

/// The parameters of one animated character: what the game sets and the
/// graph reads. Names are only for finding ids; a graph holds ids, so reading
/// a value is an index, not a lookup.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Params {
    names: Vec<String>,
    values: Vec<ParamValue>,
}

impl Params {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, name: &str, value: ParamValue) -> Result<ParamId, AnimError> {
        if let Some(existing) = self.id(name) {
            return Err(AnimError::DuplicateParam { existing });
        }
        self.names.push(name.to_owned());
        self.values.push(value);
        Ok(ParamId(self.values.len() as u32 - 1))
    }

    pub fn add_float(&mut self, name: &str, value: f32) -> Result<ParamId, AnimError> {
        if !value.is_finite() {
            return Err(AnimError::NonFinite {
                what: "float parameter",
            });
        }
        self.add(name, ParamValue::Float(value))
    }

    pub fn add_int(&mut self, name: &str, value: i32) -> Result<ParamId, AnimError> {
        self.add(name, ParamValue::Int(value))
    }

    pub fn add_bool(&mut self, name: &str, value: bool) -> Result<ParamId, AnimError> {
        self.add(name, ParamValue::Bool(value))
    }

    /// A trigger, down to begin with.
    pub fn add_trigger(&mut self, name: &str) -> Result<ParamId, AnimError> {
        self.add(name, ParamValue::Trigger(false))
    }

    pub fn add_vector(&mut self, name: &str, value: Vector3) -> Result<ParamId, AnimError> {
        check_vector(value)?;
        self.add(name, ParamValue::Vector(value))
    }

    /// The id a name was given.
    pub fn id(&self, name: &str) -> Option<ParamId> {
        self.names
            .iter()
            .position(|n| n == name)
            .map(|i| ParamId(i as u32))
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn get(&self, id: ParamId) -> Option<ParamValue> {
        self.values.get(id.0 as usize).copied()
    }

    pub fn kind(&self, id: ParamId) -> Option<ParamKind> {
        self.get(id).map(|v| v.kind())
    }

    /// Checks that a parameter exists and has the type asked for.
    pub fn expect(&self, id: ParamId, expected: ParamKind) -> Result<(), AnimError> {
        match self.kind(id) {
            None => Err(AnimError::UnknownParam { id }),
            Some(found) if found != expected => Err(AnimError::ParamType {
                id,
                expected,
                found,
            }),
            Some(_) => Ok(()),
        }
    }

    /// Checks that a parameter exists and is a number: a float or an int.
    pub fn expect_number(&self, id: ParamId) -> Result<(), AnimError> {
        match self.kind(id) {
            None => Err(AnimError::UnknownParam { id }),
            Some(ParamKind::Float | ParamKind::Int) => Ok(()),
            Some(found) => Err(AnimError::ParamType {
                id,
                expected: ParamKind::Float,
                found,
            }),
        }
    }

    /// A float parameter's value, or an int's as a float. Zero for anything
    /// else: graphs are checked against their parameters when built, so this
    /// only matters to a caller passing an id of the wrong kind by hand.
    pub fn float(&self, id: ParamId) -> f32 {
        match self.get(id) {
            Some(ParamValue::Float(v)) => v,
            Some(ParamValue::Int(v)) => v as f32,
            _ => 0.0,
        }
    }

    /// An int parameter's value; zero for anything else.
    pub fn int(&self, id: ParamId) -> i32 {
        match self.get(id) {
            Some(ParamValue::Int(v)) => v,
            _ => 0,
        }
    }

    /// A bool's value, or whether a trigger is up; false for anything else.
    pub fn bool(&self, id: ParamId) -> bool {
        matches!(
            self.get(id),
            Some(ParamValue::Bool(true) | ParamValue::Trigger(true))
        )
    }

    /// A vector parameter's value; zero for anything else.
    pub fn vector(&self, id: ParamId) -> Vector3 {
        match self.get(id) {
            Some(ParamValue::Vector(v)) => v,
            _ => Vector3::ZERO,
        }
    }

    fn slot(&mut self, id: ParamId, expected: ParamKind) -> Result<&mut ParamValue, AnimError> {
        self.expect(id, expected)?;
        self.values
            .get_mut(id.0 as usize)
            .ok_or(AnimError::UnknownParam { id })
    }

    pub fn set_float(&mut self, id: ParamId, value: f32) -> Result<(), AnimError> {
        if !value.is_finite() {
            return Err(AnimError::NonFinite {
                what: "float parameter",
            });
        }
        *self.slot(id, ParamKind::Float)? = ParamValue::Float(value);
        Ok(())
    }

    pub fn set_int(&mut self, id: ParamId, value: i32) -> Result<(), AnimError> {
        *self.slot(id, ParamKind::Int)? = ParamValue::Int(value);
        Ok(())
    }

    pub fn set_bool(&mut self, id: ParamId, value: bool) -> Result<(), AnimError> {
        *self.slot(id, ParamKind::Bool)? = ParamValue::Bool(value);
        Ok(())
    }

    pub fn set_vector(&mut self, id: ParamId, value: Vector3) -> Result<(), AnimError> {
        check_vector(value)?;
        *self.slot(id, ParamKind::Vector)? = ParamValue::Vector(value);
        Ok(())
    }

    /// Raises a trigger. It stays up until a transition that asks for it
    /// fires, or until [reset_trigger](Self::reset_trigger).
    pub fn set_trigger(&mut self, id: ParamId) -> Result<(), AnimError> {
        *self.slot(id, ParamKind::Trigger)? = ParamValue::Trigger(true);
        Ok(())
    }

    pub fn reset_trigger(&mut self, id: ParamId) -> Result<(), AnimError> {
        *self.slot(id, ParamKind::Trigger)? = ParamValue::Trigger(false);
        Ok(())
    }
}

fn check_vector(v: Vector3) -> Result<(), AnimError> {
    if v.x.is_finite() && v.y.is_finite() && v.z.is_finite() {
        Ok(())
    } else {
        Err(AnimError::NonFinite {
            what: "vector parameter",
        })
    }
}

/// A number a graph reads each frame: fixed, or a parameter's value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Weight {
    Constant(f32),
    /// A float or int parameter.
    Param(ParamId),
}

impl Weight {
    pub fn value(&self, params: &Params) -> f32 {
        match *self {
            Self::Constant(v) => v,
            Self::Param(id) => params.float(id),
        }
    }

    pub(crate) fn check(&self, params: &Params) -> Result<(), AnimError> {
        match *self {
            Self::Constant(v) if !v.is_finite() => Err(AnimError::NonFinite { what: "weight" }),
            Self::Constant(_) => Ok(()),
            Self::Param(id) => params.expect_number(id),
        }
    }
}
