use crate::math::{Color, Quaternion, Vector3};

/// A parameter's value.
///
/// Numbers are `f64`, as CAD dimensions need; what a scene reads is rounded
/// to its `f32` on the way out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamValue {
    Number(f64),
    Bool(bool),
    Vector([f64; 3]),
    /// Linear RGB, as [`Color`] is.
    Color([f64; 3]),
    /// A unit quaternion, `x, y, z, w`.
    Rotation([f64; 4]),
}

impl ParamValue {
    /// The type's name, as messages and the JSON form give it.
    pub fn kind(&self) -> &'static str {
        match self {
            ParamValue::Number(_) => "number",
            ParamValue::Bool(_) => "bool",
            ParamValue::Vector(_) => "vector",
            ParamValue::Color(_) => "color",
            ParamValue::Rotation(_) => "rotation",
        }
    }

    /// The value as a number, for a number or a bool (0 or 1).
    pub fn as_number(&self) -> Option<f64> {
        match *self {
            ParamValue::Number(n) => Some(n),
            ParamValue::Bool(b) => Some(b as u8 as f64),
            _ => None,
        }
    }

    /// The value as a bool: a bool, or whether a number is not 0.
    pub fn as_bool(&self) -> Option<bool> {
        self.as_number().map(|n| n != 0.0)
    }

    /// The three components of a vector or a color.
    pub fn as_vector(&self) -> Option<[f64; 3]> {
        match *self {
            ParamValue::Vector(v) | ParamValue::Color(v) => Some(v),
            _ => None,
        }
    }

    pub(crate) fn components(&self) -> &[f64] {
        match self {
            ParamValue::Number(n) => std::slice::from_ref(n),
            ParamValue::Bool(_) => &[],
            ParamValue::Vector(v) | ParamValue::Color(v) => v,
            ParamValue::Rotation(q) => q,
        }
    }

    /// The same type with other components (a bool is returned as it is).
    pub(crate) fn with_components(&self, c: &[f64]) -> ParamValue {
        match self {
            ParamValue::Number(_) => ParamValue::Number(c[0]),
            ParamValue::Bool(b) => ParamValue::Bool(*b),
            ParamValue::Vector(_) => ParamValue::Vector([c[0], c[1], c[2]]),
            ParamValue::Color(_) => ParamValue::Color([c[0], c[1], c[2]]),
            ParamValue::Rotation(_) => ParamValue::Rotation([c[0], c[1], c[2], c[3]]),
        }
    }

    /// One component, by index: 0 to 2, or 3 for a rotation's `w`.
    pub fn component(&self, i: usize) -> Option<f64> {
        match self {
            ParamValue::Number(_) | ParamValue::Bool(_) => None,
            _ => self.components().get(i).copied(),
        }
    }

    pub(crate) fn with_component(&self, i: usize, value: f64) -> Option<ParamValue> {
        self.component(i)?;
        let mut c = [0.0; 4];
        let n = self.components().len();
        c[..n].copy_from_slice(self.components());
        c[i] = value;
        Some(self.with_components(&c))
    }

    pub(crate) fn is_finite(&self) -> bool {
        self.components().iter().all(|c| c.is_finite())
    }

    /// Between `self` (`t` = 0) and `to` (1); outside that it extrapolates,
    /// as easings that overshoot need. Rotations take the shorter arc.
    /// `None` where the types differ; a bool changes at 1.
    pub fn mix(&self, to: &ParamValue, t: f64) -> Option<ParamValue> {
        if std::mem::discriminant(self) != std::mem::discriminant(to) {
            return None;
        }
        Some(match (self, to) {
            (ParamValue::Bool(_), _) => {
                if t >= 1.0 {
                    *to
                } else {
                    *self
                }
            }
            (ParamValue::Rotation(a), ParamValue::Rotation(b)) => {
                ParamValue::Rotation(slerp(*a, *b, t))
            }
            _ => {
                let (a, b) = (self.components(), to.components());
                let mut c = [0.0; 4];
                for i in 0..a.len() {
                    c[i] = a[i] + (b[i] - a[i]) * t;
                }
                self.with_components(&c)
            }
        })
    }
}

pub(crate) fn normalized(q: [f64; 4]) -> [f64; 4] {
    let l = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    if l > 0.0 {
        q.map(|c| c / l)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn slerp(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let mut dot: f64 = (0..4).map(|i| a[i] * b[i]).sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    dot = (dot * sign).min(1.0);
    let (wa, wb) = if dot > 0.999_999 {
        (1.0 - t, t)
    } else {
        let theta = dot.acos();
        let s = theta.sin();
        (((1.0 - t) * theta).sin() / s, (t * theta).sin() / s)
    };
    normalized(std::array::from_fn(|i| a[i] * wa + b[i] * sign * wb))
}

macro_rules! from_number {
    ($($t:ty),*) => {$(
        impl From<$t> for ParamValue {
            fn from(v: $t) -> Self {
                ParamValue::Number(v as f64)
            }
        }
    )*};
}
from_number!(f64, f32, i32, u32, usize);

impl From<bool> for ParamValue {
    fn from(v: bool) -> Self {
        ParamValue::Bool(v)
    }
}
impl From<[f64; 3]> for ParamValue {
    fn from(v: [f64; 3]) -> Self {
        ParamValue::Vector(v)
    }
}
impl From<Vector3> for ParamValue {
    fn from(v: Vector3) -> Self {
        ParamValue::Vector([v.x as f64, v.y as f64, v.z as f64])
    }
}
impl From<Color> for ParamValue {
    fn from(c: Color) -> Self {
        ParamValue::Color([c.r as f64, c.g as f64, c.b as f64])
    }
}
impl From<Quaternion> for ParamValue {
    fn from(q: Quaternion) -> Self {
        ParamValue::Rotation([q.x as f64, q.y as f64, q.z as f64, q.w as f64])
    }
}
