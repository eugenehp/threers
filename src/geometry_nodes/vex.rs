//! VEX, the part of it Houdini's wrangles use: a small C-like language run
//! once per point, primitive or vertex — or once for the whole geometry —
//! reading and writing attributes with `@`, and making and deleting
//! geometry as it goes.
//!
//! ```text
//! // Point Wrangle: lift each point by noise, and colour it.
//! float h = noise(@P * chf("freq"));
//! @P.y += h * 0.3;
//! @Cd = set(h, 0.4, 1 - h);
//!
//! // Detail Wrangle: a spiral of points, joined into a line.
//! int pts[];
//! for (int i = 0; i < 100; i++) {
//!     float a = i * 0.2;
//!     append(pts, addpoint(0, set(cos(a), i * 0.01, sin(a))));
//! }
//! addprim(0, "polyline", pts);
//! ```
//!
//! - **Types**: `int`, `float`, `vector`, `vector4` (a quaternion, as
//!   `orient`), `string`, and arrays of them (`int[] pts` or `int pts[]`).
//!   `{1, 2, 3}` and `set(…)` make vectors; locals assigned without a type
//!   take the type of their first value.
//! - **Statements**: declarations, `if`/`else`, `for`, `foreach (int pt;
//!   pts)`, `while`, `do … while`, `break`, `continue`, `return`, blocks,
//!   and functions (`float bump(float x) { return x * x; }`) before the
//!   code that calls them.
//! - **Attributes**: `@name` reads and writes the element's attribute;
//!   `f@ i@ v@ p@` give the type of a new one, and Houdini's names have
//!   theirs (`@Cd`, `@N`, `@v`, `@up` vectors, `@orient` a vector4,
//!   `@id` an int, `@pscale` a float). Houdini names map to threers': `Cd`
//!   is `color`, `N` `normal`, `v` `velocity`, `life` `lifetime`, and
//!   `@group_name` is the boolean attribute `name` (a selection). `@ptnum`,
//!   `@primnum`, `@vtxnum`, `@elemnum`, `@numpt`, `@numprim`, `@numvtx`,
//!   `@numelem`, `@Time`, `@Frame` and `@TimeInc` read where the code is.
//! - **Geometry**: `point prim vertex npoints nprimitives nvertices
//!   primpoints pointprims primvertexcount neighbours neighbourcount
//!   nearpoint nearpoints pcfind inpointgroup inprimgroup`, reading input
//!   0 (the geometry as it was before the wrangle) to 3; and `addpoint
//!   addprim addvertex removepoint removeprim setpointattrib setprimattrib
//!   setpointgroup setprimgroup` on input 0, applied after every element
//!   has run — new points and primitives numbered after the old, in the
//!   order the elements made them.
//! - **Parameters**: `ch chf chi chv chs` read the wrangle's own inputs.
//!
//! Where it differs from Houdini: `^` is a power (VEX has `pow`); an
//! untyped `@name` that does not exist yet takes the type of what is
//! written to it, where Houdini makes a float; arrays of matrices and of
//! four-vectors cannot be attributes; and function arguments are passed
//! by value.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use super::field::{
    fbm, hash01, CurveContext, FieldContext, InstanceContext, MeshContext, PointContext,
};
use super::geometry::{
    Attributes, Column, Curves, Domain, Geometry, Instances, Mesh, PointCloud, Value,
};
use super::geometry::{Datum, DatumKind};
use crate::math::{Quaternion, Vector3};

/// How many loop iterations and calls one element may run, so a loop that
/// never ends is an error, not a hang.
const MAX_STEPS: u64 = 10_000_000;
/// How deep functions may call functions.
const MAX_CALL_DEPTH: usize = 64;
/// How deep expressions and blocks may nest.
const MAX_NESTING: usize = 128;
/// How deep evaluation may go, functions' bodies included.
const MAX_EVAL_DEPTH: usize = 400;
/// The longest array or string a wrangle may make.
const MAX_LEN: usize = 1 << 20;

// ---- values ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    Int,
    Float,
    Vector,
    Vector4,
    Str,
    Matrix3,
    Matrix4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ty {
    base: Base,
    array: bool,
}

impl Ty {
    const INT: Ty = Ty {
        base: Base::Int,
        array: false,
    };
    const FLOAT: Ty = Ty {
        base: Base::Float,
        array: false,
    };
    const VECTOR: Ty = Ty {
        base: Base::Vector,
        array: false,
    };
    const VECTOR4: Ty = Ty {
        base: Base::Vector4,
        array: false,
    };
    const STR: Ty = Ty {
        base: Base::Str,
        array: false,
    };

    fn of(base: Base) -> Ty {
        Ty { base, array: false }
    }

    /// An array of these.
    fn list(self) -> Ty {
        Ty {
            base: self.base,
            array: true,
        }
    }

    fn name(self) -> String {
        let b = match self.base {
            Base::Int => "int",
            Base::Float => "float",
            Base::Vector => "vector",
            Base::Vector4 => "vector4",
            Base::Str => "string",
            Base::Matrix3 => "matrix3",
            Base::Matrix4 => "matrix",
        };
        if self.array {
            format!("{b}[]")
        } else {
            b.into()
        }
    }

    fn default(self) -> Val {
        if self.array {
            return Val::Arr(Arc::new(Vec::new()));
        }
        match self.base {
            Base::Int => Val::Int(0),
            Base::Float => Val::Float(0.0),
            Base::Vector => Val::Vec(Vector3::ZERO),
            Base::Vector4 => Val::Vec4([0.0; 4]),
            Base::Str => Val::Str(Arc::from("")),
            // Matrices start as the identity, as VEX's do.
            Base::Matrix3 => Val::Mat3(IDENTITY3),
            Base::Matrix4 => Val::Mat4(IDENTITY4),
        }
    }

    fn from_keyword(word: &str) -> Option<Ty> {
        Some(Ty::of(match word {
            "int" => Base::Int,
            "float" => Base::Float,
            "vector" | "vector3" => Base::Vector,
            "vector4" => Base::Vector4,
            "string" => Base::Str,
            "matrix3" => Base::Matrix3,
            "matrix" | "matrix4" => Base::Matrix4,
            _ => return None,
        }))
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Int(i32),
    Float(f32),
    Vec(Vector3),
    Vec4([f32; 4]),
    Str(Arc<str>),
    Arr(Arc<Vec<Val>>),
    /// Row-major, for row vectors (`v * m`), as VEX's.
    Mat3([f32; 9]),
    Mat4([f32; 16]),
}

const IDENTITY3: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
const IDENTITY4: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

impl Val {
    fn kind(&self) -> &'static str {
        match self {
            Val::Int(_) => "int",
            Val::Float(_) => "float",
            Val::Vec(_) => "vector",
            Val::Vec4(_) => "vector4",
            Val::Str(_) => "string",
            Val::Arr(_) => "array",
            Val::Mat3(_) => "matrix3",
            Val::Mat4(_) => "matrix",
        }
    }

    fn ty(&self) -> Ty {
        match self {
            Val::Int(_) => Ty::INT,
            Val::Float(_) => Ty::FLOAT,
            Val::Vec(_) => Ty::VECTOR,
            Val::Vec4(_) => Ty::VECTOR4,
            Val::Str(_) => Ty::STR,
            Val::Arr(a) => Ty {
                base: a.first().map(|v| v.ty().base).unwrap_or(Base::Float),
                array: true,
            },
            Val::Mat3(_) => Ty::of(Base::Matrix3),
            Val::Mat4(_) => Ty::of(Base::Matrix4),
        }
    }

    fn float(&self) -> Result<f32, String> {
        match self {
            Val::Int(i) => Ok(*i as f32),
            Val::Float(f) => Ok(*f),
            other => Err(format!("expected a number, not a {}", other.kind())),
        }
    }

    fn int(&self) -> Result<i32, String> {
        match self {
            Val::Int(i) => Ok(*i),
            Val::Float(f) => Ok(*f as i32),
            other => Err(format!("expected an int, not a {}", other.kind())),
        }
    }

    fn vector(&self) -> Result<Vector3, String> {
        match self {
            Val::Int(_) | Val::Float(_) => {
                let f = self.float()?;
                Ok(Vector3::new(f, f, f))
            }
            Val::Vec(v) => Ok(*v),
            Val::Vec4(v) => Ok(Vector3::new(v[0], v[1], v[2])),
            other => Err(format!("expected a vector, not a {}", other.kind())),
        }
    }

    fn vec4(&self) -> Result<[f32; 4], String> {
        match self {
            Val::Int(_) | Val::Float(_) => Ok([self.float()?; 4]),
            Val::Vec(v) => Ok([v.x, v.y, v.z, 0.0]),
            Val::Vec4(v) => Ok(*v),
            other => Err(format!("expected a vector4, not a {}", other.kind())),
        }
    }

    fn string(&self) -> Result<Arc<str>, String> {
        match self {
            Val::Str(s) => Ok(s.clone()),
            other => Err(format!("expected a string, not a {}", other.kind())),
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Val::Int(i) => *i != 0,
            Val::Float(f) => *f != 0.0,
            Val::Vec(v) => *v != Vector3::ZERO,
            Val::Vec4(v) => v.iter().any(|c| *c != 0.0),
            Val::Str(s) => !s.is_empty(),
            Val::Arr(a) => !a.is_empty(),
            Val::Mat3(m) => m.iter().any(|c| *c != 0.0),
            Val::Mat4(m) => m.iter().any(|c| *c != 0.0),
        }
    }

    fn from_value(v: Value) -> Val {
        match v {
            Value::Float(f) => Val::Float(f),
            Value::Int(i) => Val::Int(i),
            Value::Bool(b) => Val::Int(b as i32),
            Value::Vector(v) => Val::Vec(v),
            Value::Color(c) => Val::Vec4(c),
            // Houdini keeps orientations as vector4s, xyzw.
            Value::Rotation(q) => Val::Vec4([q.x, q.y, q.z, q.w]),
        }
    }
}

/// `v` as a `ty`, converting numbers and vectors as VEX does.
fn cast(v: Val, ty: Ty) -> Result<Val, String> {
    if ty.array {
        let elem = Ty::of(ty.base);
        let items: Vec<Val> = match v {
            Val::Arr(a) => {
                if a.iter().all(|x| x.ty() == elem) {
                    return Ok(Val::Arr(a));
                }
                a.iter().cloned().collect()
            }
            Val::Vec(v) => vec![Val::Float(v.x), Val::Float(v.y), Val::Float(v.z)],
            Val::Vec4(v) => v.iter().map(|c| Val::Float(*c)).collect(),
            other => return Err(format!("a {} is not a {}", other.kind(), ty.name())),
        };
        return Ok(Val::Arr(Arc::new(
            items
                .into_iter()
                .map(|x| cast(x, elem))
                .collect::<Result<_, _>>()?,
        )));
    }
    if let Val::Arr(_) = v {
        return Err(format!("an array is not a {}", ty.name()));
    }
    Ok(match ty.base {
        Base::Int => Val::Int(v.int()?),
        Base::Float => Val::Float(v.float()?),
        Base::Vector => Val::Vec(v.vector()?),
        Base::Vector4 => Val::Vec4(v.vec4()?),
        Base::Str => Val::Str(v.string()?),
        Base::Matrix3 => Val::Mat3(match v {
            Val::Mat3(m) => m,
            Val::Mat4(m) => [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]],
            Val::Int(_) | Val::Float(_) => IDENTITY3.map(|c| c * v.float().unwrap_or(0.0)),
            other => return Err(format!("a {} is not a matrix3", other.kind())),
        }),
        Base::Matrix4 => Val::Mat4(match v {
            Val::Mat4(m) => m,
            Val::Mat3(m) => [
                m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8], 0.0, 0.0, 0.0, 0.0,
                1.0,
            ],
            Val::Int(_) | Val::Float(_) => IDENTITY4.map(|c| c * v.float().unwrap_or(0.0)),
            other => return Err(format!("a {} is not a matrix", other.kind())),
        }),
    })
}

/// An attribute column's type.
fn column_ty(c: &Column) -> Ty {
    match c {
        Column::Float(_) => Ty::FLOAT,
        Column::Int(_) | Column::Bool(_) => Ty::INT,
        Column::Vector(_) => Ty::VECTOR,
        Column::Color(_) | Column::Rotation(_) => Ty::VECTOR4,
        Column::Data(k, _) => match k {
            DatumKind::Str => Ty::STR,
            DatumKind::Matrix3 => Ty::of(Base::Matrix3),
            DatumKind::Matrix4 => Ty::of(Base::Matrix4),
            DatumKind::Floats => Ty::FLOAT.list(),
            DatumKind::Ints => Ty::INT.list(),
            DatumKind::Vectors => Ty::VECTOR.list(),
            DatumKind::Strs => Ty::STR.list(),
        },
    }
}

/// The kind of data column that holds values of `ty`: text, matrices and
/// arrays. `None` for the types the numeric columns hold.
fn datum_kind(ty: Ty) -> Result<Option<DatumKind>, String> {
    Ok(Some(match (ty.base, ty.array) {
        (Base::Str, false) => DatumKind::Str,
        (Base::Matrix3, false) => DatumKind::Matrix3,
        (Base::Matrix4, false) => DatumKind::Matrix4,
        (Base::Float, true) => DatumKind::Floats,
        (Base::Int, true) => DatumKind::Ints,
        (Base::Vector, true) => DatumKind::Vectors,
        (Base::Str, true) => DatumKind::Strs,
        (_, true) => return Err(format!("{} attributes are not supported", ty.name())),
        _ => return Ok(None),
    }))
}

/// A value as an element of a data column of `kind`.
fn datum(kind: DatumKind, v: &Val) -> Result<Datum, String> {
    let list = |elem: Ty| -> Result<Vec<Val>, String> {
        match cast(v.clone(), elem.list())? {
            Val::Arr(a) => Ok(a.to_vec()),
            _ => unreachable!("cast to an array gives one"),
        }
    };
    Ok(match kind {
        DatumKind::Str => Datum::Str(v.string()?),
        DatumKind::Matrix3 => match cast(v.clone(), Ty::of(Base::Matrix3))? {
            Val::Mat3(m) => Datum::Matrix3(m),
            _ => unreachable!(),
        },
        DatumKind::Matrix4 => match cast(v.clone(), Ty::of(Base::Matrix4))? {
            Val::Mat4(m) => Datum::Matrix4(m),
            _ => unreachable!(),
        },
        DatumKind::Floats => Datum::Floats(
            list(Ty::FLOAT)?
                .iter()
                .map(Val::float)
                .collect::<Result<_, _>>()?,
        ),
        DatumKind::Ints => Datum::Ints(
            list(Ty::INT)?
                .iter()
                .map(Val::int)
                .collect::<Result<_, _>>()?,
        ),
        DatumKind::Vectors => Datum::Vectors(
            list(Ty::VECTOR)?
                .iter()
                .map(Val::vector)
                .collect::<Result<_, _>>()?,
        ),
        DatumKind::Strs => Datum::Strs(
            list(Ty::STR)?
                .iter()
                .map(Val::string)
                .collect::<Result<_, _>>()?,
        ),
    })
}

/// Element `i` of a column as a value.
fn cell(col: &Column, i: usize) -> Val {
    let Column::Data(_, v) = col else {
        return Val::from_value(col.get(i));
    };
    match &v[i] {
        Datum::Str(s) => Val::Str(s.clone()),
        Datum::Matrix3(m) => Val::Mat3(*m),
        Datum::Matrix4(m) => Val::Mat4(*m),
        Datum::Floats(a) => Val::Arr(Arc::new(a.iter().map(|x| Val::Float(*x)).collect())),
        Datum::Ints(a) => Val::Arr(Arc::new(a.iter().map(|x| Val::Int(*x)).collect())),
        Datum::Vectors(a) => Val::Arr(Arc::new(a.iter().map(|x| Val::Vec(*x)).collect())),
        Datum::Strs(a) => Val::Arr(Arc::new(a.iter().map(|x| Val::Str(x.clone())).collect())),
    }
}

/// An empty column for values of `ty` (`group`: a boolean selection).
fn new_column(ty: Ty, group: bool, n: usize) -> Result<Column, String> {
    if group {
        return Ok(Column::Bool(vec![false; n].into()));
    }
    if let Some(kind) = datum_kind(ty)? {
        return Ok(Column::Data(kind, vec![kind.zero(); n].into()));
    }
    Ok(match ty.base {
        Base::Int => Column::Int(vec![0; n].into()),
        Base::Float => Column::Float(vec![0.0; n].into()),
        Base::Vector => Column::Vector(vec![Vector3::ZERO; n].into()),
        Base::Vector4 => Column::Color(vec![[0.0; 4]; n].into()),
        Base::Str | Base::Matrix3 | Base::Matrix4 => unreachable!("data columns hold these"),
    })
}

/// `col` with every value as a `ty` (or a boolean, for a group).
fn convert_column(col: &Column, ty: Ty, group: bool) -> Result<Column, String> {
    let mut out = new_column(ty, group, col.len())?;
    let same = match (&out, col) {
        (Column::Data(a, _), Column::Data(b, _)) => a == b,
        (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
    };
    if same {
        return Ok(col.clone());
    }
    for i in 0..col.len() {
        set_cell(&mut out, i, &cell(col, i))?;
    }
    Ok(out)
}

fn set_cell(col: &mut Column, i: usize, v: &Val) -> Result<(), String> {
    match col {
        Column::Float(c) => c[i] = v.float()?,
        Column::Int(c) => c[i] = v.int()?,
        Column::Bool(c) => c[i] = v.truthy(),
        Column::Vector(c) => c[i] = v.vector()?,
        Column::Color(c) => c[i] = v.vec4()?,
        Column::Rotation(c) => c[i] = quaternion(v.vec4()?),
        Column::Data(k, c) => c[i] = datum(*k, v)?,
    }
    Ok(())
}

/// One more element at a column's end: a copy of element `from`, or the
/// column's zero.
fn push_cell(col: &mut Column, from: Option<usize>) {
    if let Column::Data(k, c) = col {
        let d = from.map_or_else(|| k.zero(), |f| c[f].clone());
        c.push(d);
        return;
    }
    let v = from.map_or_else(|| col.zero(), |f| col.get(f));
    match col {
        Column::Float(c) => c.push(v.as_float()),
        Column::Int(c) => c.push(v.as_int()),
        Column::Bool(c) => c.push(v.as_bool()),
        Column::Vector(c) => c.push(v.as_vector()),
        Column::Color(c) => c.push(v.as_color()),
        Column::Rotation(c) => c.push(v.as_rotation()),
        Column::Data(..) => unreachable!(),
    }
}

/// A vector4 as a rotation: xyzw, normalised (none if it is zero).
fn quaternion(v: [f32; 4]) -> crate::math::Quaternion {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len < 1e-12 || !len.is_finite() {
        return crate::math::Quaternion::IDENTITY;
    }
    crate::math::Quaternion {
        x: v[0] / len,
        y: v[1] / len,
        z: v[2] / len,
        w: v[3] / len,
    }
}

// ---- lexing ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Int(i32),
    Float(f32),
    Str(String),
    Ident(String),
    /// `@name`, with a type letter (`f@name`).
    Attr(Option<char>, String),
    P(&'static str),
}

const PUNCT: [&str; 34] = [
    "+=", "-=", "*=", "/=", "%=", "++", "--", "==", "!=", "<=", ">=", "&&", "||", "+", "-", "*",
    "/", "%", "^", "(", ")", "{", "}", "[", "]", ",", ";", "?", ":", "<", ">", "!", "=", ".",
];

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, (usize, String)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let ident_char = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if src[i..].starts_with("//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if src[i..].starts_with("/*") {
            let end = src[i + 2..]
                .find("*/")
                .ok_or((i, "a comment that never ends".to_string()))?;
            i += end + 4;
        } else if c == b'#' {
            return Err((
                i,
                "preprocessor lines (#include, #define) are not supported".into(),
            ));
        } else if matches!(c, b'3' | b'4')
            && b.get(i + 1) == Some(&b'@')
            && b.get(i + 2).is_some_and(|d| ident_char(*d))
        {
            // `3@name`, `4@name`: a matrix3 or matrix attribute.
            let start = i;
            i += 2;
            let name_at = i;
            while i < b.len() && ident_char(b[i]) {
                i += 1;
            }
            out.push((
                Tok::Attr(Some(c as char), src[name_at..i].to_string()),
                start,
            ));
        } else if c.is_ascii_digit()
            || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let start = i;
            let mut float = false;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i < b.len()
                && b[i] == b'.'
                && !b
                    .get(i + 1)
                    .is_some_and(|d| d.is_ascii_alphabetic() || *d == b'_')
            {
                float = true;
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                let digits_at = if matches!(b.get(i + 1), Some(b'+' | b'-')) {
                    i + 2
                } else {
                    i + 1
                };
                if b.get(digits_at).is_some_and(|d| d.is_ascii_digit()) {
                    float = true;
                    i = digits_at;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let text = &src[start..i];
            let tok = match (float, text.parse::<i32>()) {
                (false, Ok(n)) => Tok::Int(n),
                _ => Tok::Float(
                    text.parse::<f32>()
                        .map_err(|_| (start, format!("bad number {text:?}")))?,
                ),
            };
            out.push((tok, start));
        } else if c == b'"' || c == b'\'' {
            let start = i;
            i += 1;
            let mut s = String::new();
            loop {
                let Some(&ch) = b.get(i) else {
                    return Err((start, "a string that never ends".into()));
                };
                if ch == c {
                    i += 1;
                    break;
                }
                if ch == b'\\' {
                    let esc = *b
                        .get(i + 1)
                        .ok_or((start, "a string that never ends".to_string()))?;
                    s.push(match esc {
                        b'n' => '\n',
                        b't' => '\t',
                        other => other as char,
                    });
                    i += 2;
                } else {
                    let ch = src[i..].chars().next().unwrap();
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            out.push((Tok::Str(s), start));
        } else if c == b'@' || ident_char(c) {
            let start = i;
            // A type letter before `@`: `f@name`, `v@name`.
            let mut letter = None;
            if c != b'@'
                && b.get(i + 1) == Some(&b'@')
                && matches!(c, b'f' | b'i' | b'v' | b'p' | b's' | b'u')
            {
                letter = Some(c as char);
                i += 1;
            } else if matches!(c, b'f' | b'i' | b'v' | b's') && b.get(i + 1..i + 4) == Some(b"[]@")
            {
                // `f[]@name`: an array attribute, as the letter in capitals.
                letter = Some(c.to_ascii_uppercase() as char);
                i += 3;
            }
            if b[i] == b'@' {
                i += 1;
                let name_at = i;
                while i < b.len() && ident_char(b[i]) {
                    i += 1;
                }
                if i == name_at {
                    return Err((start, "@ needs an attribute name".into()));
                }
                out.push((Tok::Attr(letter, src[name_at..i].to_string()), start));
            } else {
                while i < b.len() && ident_char(b[i]) {
                    i += 1;
                }
                out.push((Tok::Ident(src[start..i].to_string()), start));
            }
        } else if let Some(p) = PUNCT.iter().find(|p| src[i..].starts_with(**p)) {
            out.push((Tok::P(p), i));
            i += p.len();
        } else {
            let ch = src[i..].chars().next().unwrap();
            return Err((i, format!("unexpected {ch:?}")));
        }
    }
    Ok(out)
}

/// `at` (a byte offset) as `line L, column C`.
fn where_is(src: &str, at: usize) -> String {
    let at = at.min(src.len());
    let before = &src[..at];
    let line = before.matches('\n').count() + 1;
    let col = before.rfind('\n').map(|n| at - n).unwrap_or(at + 1);
    format!("line {line}, column {col}")
}

// ---- syntax ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Names a wrangle reads without `@`, from the formula language.
#[derive(Clone, Copy, Debug)]
enum Bi {
    P,
    N,
    Comp(bool, usize),
    Elem,
    Id,
}

#[derive(Clone, Copy, Debug)]
enum Root {
    Local(usize),
    Attr(usize),
}

#[derive(Clone, Debug)]
enum Sel {
    Comp(usize),
    Index(Expr),
}

#[derive(Clone, Debug)]
struct Place {
    root: Root,
    path: Vec<Sel>,
}

#[derive(Clone, Debug)]
struct Expr {
    at: usize,
    e: E,
}

#[derive(Clone, Debug)]
enum E {
    Lit(Val),
    Local(usize),
    Attr(usize),
    Builtin(Bi),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(&'static str, Vec<Expr>),
    /// A function changing its first argument, an array: `append(a, 1)`.
    Mutate(&'static str, Place, Vec<Expr>),
    /// A call to a function of the code's own, with the places its
    /// written parameters go back to.
    User(usize, Vec<Expr>, Vec<Option<Place>>),
    /// A built-in giving values through some arguments too
    /// (`xyzdist(0, p, prim, uv)`): the places they go.
    CallOut(&'static str, Vec<Expr>, Vec<Place>),
    Index(Box<Expr>, Box<Expr>),
    Comp(Box<Expr>, usize),
    List(Vec<Expr>),
    Assign(Place, Option<Op>, Box<Expr>),
    /// `++`/`--`: the place, the step, and whether the old value is given.
    Step(Place, i32, bool),
}

#[derive(Clone, Debug)]
struct Stmt {
    at: usize,
    s: S,
}

#[derive(Clone, Debug)]
enum S {
    Nop,
    Expr(Expr),
    Decl(Vec<(usize, Ty, Option<Expr>)>),
    Block(Vec<Stmt>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>),
    Do(Box<Stmt>, Expr),
    For(Vec<Stmt>, Option<Expr>, Option<Expr>, Box<Stmt>),
    /// `foreach (int i; T x; array)`: the index's slot, the item's slot and
    /// type.
    Foreach(Option<usize>, usize, Option<Ty>, Expr, Box<Stmt>),
    Break,
    Continue,
    Return(Option<Expr>),
}

#[derive(Debug)]
struct Func {
    name: String,
    params: Vec<(usize, Option<Ty>)>,
    /// Whether the body stores into each parameter: those are passed by
    /// reference, as VEX passes them.
    writes: Vec<bool>,
    ret: Option<Ty>,
    body: Vec<Stmt>,
    slot_ty: Vec<Option<Ty>>,
}

/// One `@name` the code uses: its type letter's type, where it first
/// appears, and whether anything writes it.
#[derive(Debug)]
struct AttrUse {
    name: String,
    ty: Option<Ty>,
    at: usize,
    written: bool,
}

/// The functions VEX code can call, with how many arguments each takes.
pub(super) const FUNCTIONS: &[(&str, usize, usize)] = &[
    ("abs", 1, 1),
    ("floor", 1, 1),
    ("ceil", 1, 1),
    ("frac", 1, 1),
    ("fract", 1, 1),
    ("round", 1, 1),
    ("rint", 1, 1),
    ("trunc", 1, 1),
    ("sign", 1, 1),
    ("sqrt", 1, 1),
    ("exp", 1, 1),
    ("log", 1, 1),
    ("log10", 1, 1),
    ("pow", 2, 2),
    ("sin", 1, 1),
    ("cos", 1, 1),
    ("tan", 1, 1),
    ("asin", 1, 1),
    ("acos", 1, 1),
    ("atan", 1, 2),
    ("atan2", 2, 2),
    ("sinh", 1, 1),
    ("cosh", 1, 1),
    ("tanh", 1, 1),
    ("min", 1, 64),
    ("max", 1, 64),
    ("clamp", 3, 3),
    ("fit", 5, 5),
    ("efit", 5, 5),
    ("fit01", 3, 3),
    ("fit10", 3, 3),
    ("fit11", 3, 3),
    ("lerp", 3, 3),
    ("mix", 3, 3),
    ("smooth", 3, 4),
    ("smoothstep", 3, 3),
    ("step", 2, 2),
    ("radians", 1, 1),
    ("degrees", 1, 1),
    ("select", 3, 3),
    ("avg", 1, 64),
    ("sum", 1, 1),
    ("mod", 2, 2),
    ("length", 1, 1),
    ("length2", 1, 1),
    ("normalize", 1, 1),
    ("dot", 2, 2),
    ("cross", 2, 2),
    ("distance", 2, 2),
    ("distance2", 2, 2),
    ("set", 1, 4),
    ("vec", 1, 4),
    ("vector", 1, 3),
    ("vector4", 1, 4),
    ("float", 1, 1),
    ("int", 1, 1),
    ("getcomp", 2, 3),
    ("rand", 1, 2),
    ("random", 1, 2),
    ("noise", 1, 2),
    ("curlnoise", 1, 1),
    ("quaternion", 1, 2),
    ("eulertoquaternion", 1, 2),
    ("qmultiply", 2, 2),
    ("qrotate", 2, 2),
    ("qinvert", 1, 1),
    ("slerp", 3, 3),
    ("dihedral", 2, 2),
    ("sphere", 2, 2),
    ("box", 2, 2),
    ("torus", 3, 3),
    ("gyroid", 2, 2),
    ("schwarz", 2, 2),
    ("diamond", 2, 2),
    ("len", 1, 1),
    ("find", 2, 2),
    ("reverse", 1, 1),
    ("sort", 1, 1),
    ("array", 0, 64),
    ("itoa", 1, 1),
    ("atoi", 1, 1),
    ("atof", 1, 1),
    ("strlen", 1, 1),
    ("concat", 1, 64),
    ("sprintf", 1, 64),
    ("startswith", 2, 2),
    ("endswith", 2, 2),
    ("error", 1, 64),
    ("ch", 1, 1),
    ("chf", 1, 1),
    ("chi", 1, 1),
    ("chv", 1, 1),
    ("chs", 1, 1),
    ("chp", 1, 1),
    ("npoints", 1, 1),
    ("nprimitives", 1, 1),
    ("nprims", 1, 1),
    ("nvertices", 1, 1),
    ("point", 3, 3),
    ("prim", 3, 3),
    ("vertex", 3, 3),
    ("primpoints", 2, 2),
    ("pointprims", 2, 2),
    ("primvertexcount", 2, 2),
    ("neighbours", 2, 2),
    ("neighbourcount", 2, 2),
    ("nearpoint", 2, 3),
    ("nearpoints", 3, 4),
    ("pcfind", 5, 5),
    ("inpointgroup", 3, 3),
    ("inprimgroup", 3, 3),
    ("addpoint", 2, 2),
    ("addprim", 2, 64),
    ("addvertex", 3, 3),
    ("removepoint", 2, 3),
    ("removeprim", 3, 3),
    ("setpointattrib", 4, 5),
    ("setprimattrib", 4, 5),
    ("setdetailattrib", 3, 4),
    ("detail", 2, 3),
    ("haspointattrib", 2, 2),
    ("hasprimattrib", 2, 2),
    ("hasvertexattrib", 2, 2),
    ("hasdetailattrib", 2, 2),
    ("setpointgroup", 4, 5),
    ("setprimgroup", 4, 5),
    ("primuv", 4, 4),
    ("qconvert", 1, 1),
    ("ident", 0, 0),
    ("transpose", 1, 1),
    ("invert", 1, 1),
    ("determinant", 1, 1),
    ("maketransform", 2, 5),
    ("xyzdist", 2, 4),
];

/// Functions that make or delete geometry: code calling them runs in
/// element order, on one thread.
const EDITING: [&str; 10] = [
    "addpoint",
    "addprim",
    "addvertex",
    "removepoint",
    "removeprim",
    "setpointattrib",
    "setprimattrib",
    "setdetailattrib",
    "setpointgroup",
    "setprimgroup",
];

/// Functions that change their first argument.
pub(super) const MUTATING: &[(&str, usize, usize)] = &[
    ("append", 2, 2),
    ("push", 2, 2),
    ("pop", 1, 2),
    ("insert", 3, 3),
    ("removeindex", 2, 2),
    ("resize", 2, 2),
];

struct Scope {
    names: Vec<(String, usize)>,
}

struct FrameScopes {
    scopes: Vec<Scope>,
    slot_ty: Vec<Option<Ty>>,
    ret: Option<Option<Ty>>,
    /// Slots something is stored into: a function's parameters among them
    /// are written back to the caller's variables.
    assigned: Vec<usize>,
}

struct Parser<'s> {
    src: &'s str,
    toks: Vec<(Tok, usize)>,
    at: usize,
    frames: Vec<FrameScopes>,
    funcs: Vec<Func>,
    attrs: Vec<AttrUse>,
    nesting: usize,
    /// Whether the code calls anything that makes or deletes geometry.
    edits: bool,
}

type PResult<T> = Result<T, (usize, String)>;

impl<'s> Parser<'s> {
    fn pos(&self) -> usize {
        self.toks
            .get(self.at)
            .map(|t| t.1)
            .unwrap_or(self.src.len())
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at).map(|t| &t.0)
    }

    fn peek_at(&self, k: usize) -> Option<&Tok> {
        self.toks.get(self.at + k).map(|t| &t.0)
    }

    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Some(Tok::P(q)) if *q == p)
    }

    fn eat(&mut self, p: &str) -> bool {
        if self.is(p) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, p: &str) -> PResult<()> {
        if self.eat(p) {
            Ok(())
        } else {
            Err((self.pos(), format!("expected {p:?}{}", self.found())))
        }
    }

    fn found(&self) -> String {
        match self.peek() {
            None => " at the end".into(),
            Some(t) => format!(", found {}", describe(t)),
        }
    }

    fn ident(&mut self) -> PResult<String> {
        match self.peek() {
            Some(Tok::Ident(n)) => {
                let n = n.clone();
                self.at += 1;
                Ok(n)
            }
            _ => Err((self.pos(), format!("expected a name{}", self.found()))),
        }
    }

    fn deeper(&mut self) -> PResult<()> {
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            return Err((self.pos(), format!("nested more than {MAX_NESTING} deep")));
        }
        Ok(())
    }

    fn frame(&mut self) -> &mut FrameScopes {
        self.frames.last_mut().unwrap()
    }

    fn declare(&mut self, name: &str, ty: Option<Ty>, at: usize) -> PResult<usize> {
        if is_reserved(name) {
            return Err((at, format!("{name:?} is a keyword")));
        }
        let f = self.frame();
        let scope = f.scopes.last_mut().unwrap();
        if scope.names.iter().any(|(n, _)| n == name) {
            return Err((at, format!("{name} is already declared here")));
        }
        let slot = f.slot_ty.len();
        f.slot_ty.push(ty);
        f.scopes
            .last_mut()
            .unwrap()
            .names
            .push((name.to_string(), slot));
        Ok(slot)
    }

    fn lookup(&self, name: &str) -> Option<usize> {
        let f = self.frames.last().unwrap();
        f.scopes.iter().rev().find_map(|s| {
            s.names
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, slot)| *slot)
        })
    }

    fn attr(&mut self, letter: Option<char>, name: &str, at: usize) -> PResult<usize> {
        let ty = match letter {
            None => None,
            Some('f') => Some(Ty::FLOAT),
            Some('i') => Some(Ty::INT),
            Some('v') => Some(Ty::VECTOR),
            Some('p') => Some(Ty::VECTOR4),
            Some('s') => Some(Ty::STR),
            Some('3') => Some(Ty::of(Base::Matrix3)),
            Some('4') => Some(Ty::of(Base::Matrix4)),
            Some('F') => Some(Ty::FLOAT.list()),
            Some('I') => Some(Ty::INT.list()),
            Some('V') => Some(Ty::VECTOR.list()),
            Some('S') => Some(Ty::STR.list()),
            Some(c) => return Err((at, format!("{c}@ attributes are not supported"))),
        };
        if let Some(k) = self.attrs.iter().position(|a| a.name == name) {
            if let (Some(t), Some(prev)) = (ty, self.attrs[k].ty)
                && t != prev
            {
                return Err((
                    at,
                    format!("@{name} is used as a {} and a {}", prev.name(), t.name()),
                ));
            }
            if self.attrs[k].ty.is_none() {
                self.attrs[k].ty = ty;
            }
            return Ok(k);
        }
        self.attrs.push(AttrUse {
            name: name.into(),
            ty,
            at,
            written: false,
        });
        Ok(self.attrs.len() - 1)
    }

    // ---- statements ----

    fn program(mut self) -> PResult<Program> {
        let mut body = Vec::new();
        while self.peek().is_some() {
            if let Some(f) = self.function()? {
                self.funcs.push(f);
                continue;
            }
            body.push(self.statement()?);
        }
        let main = self.frames.pop().unwrap();
        Ok(Program {
            src: self.src.to_string(),
            body,
            slot_ty: main.slot_ty,
            funcs: self.funcs,
            attrs: self.attrs,
            edits: self.edits,
        })
    }

    /// A type: `float`, `int[]`.
    fn type_here(&self) -> Option<(Ty, usize)> {
        let Some(Tok::Ident(w)) = self.peek() else {
            return None;
        };
        let mut ty = Ty::from_keyword(w)?;
        if matches!(self.peek_at(1), Some(Tok::P("[")))
            && matches!(self.peek_at(2), Some(Tok::P("]")))
        {
            ty.array = true;
            return Some((ty, 3));
        }
        Some((ty, 1))
    }

    /// Whether a declaration starts here: a type, then a name.
    fn declaration_here(&self) -> bool {
        self.type_here()
            .is_some_and(|(_, n)| matches!(self.peek_at(n), Some(Tok::Ident(_))))
    }

    /// A function definition, if one starts here.
    fn function(&mut self) -> PResult<Option<Func>> {
        let start = self.pos();
        let (ret, skip) = match self.peek() {
            Some(Tok::Ident(w)) if w == "void" => (None, 1),
            _ => match self.type_here() {
                Some((t, n)) => (Some(t), n),
                None => return Ok(None),
            },
        };
        if !matches!(self.peek_at(skip), Some(Tok::Ident(_)))
            || !matches!(self.peek_at(skip + 1), Some(Tok::P("(")))
        {
            return Ok(None);
        }
        self.at += skip;
        let name = self.ident()?;
        if FUNCTIONS.iter().chain(MUTATING).any(|(n, _, _)| *n == name)
            || self.funcs.iter().any(|f| f.name == name)
        {
            return Err((start, format!("a function {name} already exists")));
        }
        self.expect("(")?;
        self.frames.push(FrameScopes {
            scopes: vec![Scope { names: Vec::new() }],
            slot_ty: Vec::new(),
            ret: Some(ret),
            assigned: Vec::new(),
        });
        let mut params = Vec::new();
        let mut ty = None;
        while !self.is(")") {
            if let Some((t, n)) = self.type_here() {
                ty = Some(t);
                self.at += n;
            } else if ty.is_none() {
                return Err((
                    self.pos(),
                    format!("expected a parameter type{}", self.found()),
                ));
            }
            let at = self.pos();
            let pname = self.ident()?;
            let mut pty = ty;
            if self.is("[") && matches!(self.peek_at(1), Some(Tok::P("]"))) {
                self.at += 2;
                pty = pty.map(|t| Ty { array: true, ..t });
            }
            let slot = self.declare(&pname, pty, at)?;
            params.push((slot, pty));
            if !self.eat(",") && !self.eat(";") {
                break;
            }
        }
        self.expect(")")?;
        // Registered before its body is read, so it can call itself.
        self.funcs.push(Func {
            name: name.clone(),
            params,
            writes: Vec::new(),
            ret,
            body: Vec::new(),
            slot_ty: Vec::new(),
        });
        let index = self.funcs.len() - 1;
        let body = match self.block()?.s {
            S::Block(b) => b,
            _ => unreachable!(),
        };
        let frame = self.frames.pop().unwrap();
        let mut f = self.funcs.pop().unwrap();
        debug_assert_eq!(index, self.funcs.len());
        f.body = body;
        f.writes = f
            .params
            .iter()
            .map(|(slot, _)| frame.assigned.contains(slot))
            .collect();
        f.slot_ty = frame.slot_ty;
        Ok(Some(f))
    }

    fn block(&mut self) -> PResult<Stmt> {
        let at = self.pos();
        self.expect("{")?;
        self.deeper()?;
        self.frame().scopes.push(Scope { names: Vec::new() });
        let mut body = Vec::new();
        while !self.is("}") {
            if self.peek().is_none() {
                return Err((at, "a { that is never closed".into()));
            }
            body.push(self.statement()?);
        }
        self.at += 1;
        self.frame().scopes.pop();
        self.nesting -= 1;
        Ok(Stmt {
            at,
            s: S::Block(body),
        })
    }

    /// A statement as its own scope (an `if`'s or a loop's body).
    fn body(&mut self) -> PResult<Stmt> {
        self.frame().scopes.push(Scope { names: Vec::new() });
        let s = self.statement();
        self.frame().scopes.pop();
        s
    }

    fn statement(&mut self) -> PResult<Stmt> {
        let at = self.pos();
        if self.is("{") {
            return self.block();
        }
        if self.eat(";") {
            return Ok(Stmt { at, s: S::Nop });
        }
        if let Some(Tok::Ident(w)) = self.peek() {
            let w = w.clone();
            match w.as_str() {
                "if" => {
                    self.at += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    let then = self.body()?;
                    let other = if matches!(self.peek(), Some(Tok::Ident(e)) if e == "else") {
                        self.at += 1;
                        Some(Box::new(self.body()?))
                    } else {
                        None
                    };
                    return Ok(Stmt {
                        at,
                        s: S::If(c, Box::new(then), other),
                    });
                }
                "while" => {
                    self.at += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    let b = self.body()?;
                    return Ok(Stmt {
                        at,
                        s: S::While(c, Box::new(b)),
                    });
                }
                "do" => {
                    self.at += 1;
                    let b = self.body()?;
                    match self.peek() {
                        Some(Tok::Ident(w)) if w == "while" => self.at += 1,
                        _ => return Err((self.pos(), format!("expected while{}", self.found()))),
                    }
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    self.end_statement()?;
                    return Ok(Stmt {
                        at,
                        s: S::Do(Box::new(b), c),
                    });
                }
                "for" => {
                    self.at += 1;
                    self.expect("(")?;
                    self.frame().scopes.push(Scope { names: Vec::new() });
                    let init = if self.eat(";") {
                        Vec::new()
                    } else if self.declaration_here() {
                        vec![self.declaration()?]
                    } else {
                        let first = self.expr()?;
                        let mut list = vec![Stmt {
                            at: first.at,
                            s: S::Expr(first),
                        }];
                        while self.eat(",") {
                            let e = self.expr()?;
                            list.push(Stmt {
                                at: e.at,
                                s: S::Expr(e),
                            });
                        }
                        self.expect(";")?;
                        list
                    };
                    let cond = if self.is(";") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect(";")?;
                    let step = if self.is(")") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect(")")?;
                    let b = self.body()?;
                    self.frame().scopes.pop();
                    return Ok(Stmt {
                        at,
                        s: S::For(init, cond, step, Box::new(b)),
                    });
                }
                "foreach" => {
                    self.at += 1;
                    self.expect("(")?;
                    self.frame().scopes.push(Scope { names: Vec::new() });
                    let mut names = Vec::new();
                    while names.len() < 2 {
                        let (ty, skip) = match self.type_here() {
                            Some((t, n)) => (Some(t), n),
                            None => (None, 0),
                        };
                        if !(matches!(self.peek_at(skip), Some(Tok::Ident(_)))
                            && matches!(self.peek_at(skip + 1), Some(Tok::P(";"))))
                        {
                            break;
                        }
                        self.at += skip;
                        let nat = self.pos();
                        let n = self.ident()?;
                        self.at += 1;
                        names.push((ty, n, nat));
                    }
                    if names.is_empty() {
                        return Err((self.pos(), "expected foreach (type name; array)".into()));
                    }
                    let arr = self.expr()?;
                    self.expect(")")?;
                    let (index, item) = if names.len() == 2 {
                        let (ity, iname, iat) = names.remove(0);
                        if ity.is_some_and(|t| t != Ty::INT) {
                            return Err((iat, "a foreach index is an int".into()));
                        }
                        (
                            Some(self.declare(&iname, Some(Ty::INT), iat)?),
                            names.remove(0),
                        )
                    } else {
                        (None, names.remove(0))
                    };
                    let slot = self.declare(&item.1, item.0, item.2)?;
                    let b = self.body()?;
                    self.frame().scopes.pop();
                    return Ok(Stmt {
                        at,
                        s: S::Foreach(index, slot, item.0, arr, Box::new(b)),
                    });
                }
                "break" | "continue" => {
                    self.at += 1;
                    self.end_statement()?;
                    return Ok(Stmt {
                        at,
                        s: if w == "break" { S::Break } else { S::Continue },
                    });
                }
                "return" => {
                    self.at += 1;
                    let value = if self.is(";") || self.is("}") || self.peek().is_none() {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.end_statement()?;
                    if let Some(Some(ret)) = self.frame().ret
                        && value.is_none()
                    {
                        return Err((at, format!("this function returns a {}", ret.name())));
                    }
                    return Ok(Stmt {
                        at,
                        s: S::Return(value),
                    });
                }
                "const" => {
                    self.at += 1;
                    return self.statement();
                }
                "else" => return Err((at, "else without an if".into())),
                "void" | "matrix2" | "vector2" | "dict" | "bsdf" | "struct" => {
                    return Err((at, format!("{w} is not supported")));
                }
                _ => {}
            }
            if self.declaration_here() {
                if let Some((_, n)) = self.type_here()
                    && matches!(self.peek_at(n + 1), Some(Tok::P("(")))
                {
                    return Err((
                        at,
                        "functions are defined at the top, not inside a block".into(),
                    ));
                }
                return self.declaration();
            }
        }
        let e = self.expr()?;
        self.end_statement()?;
        Ok(Stmt { at, s: S::Expr(e) })
    }

    /// A `;`, which the last statement of the code may leave out.
    fn end_statement(&mut self) -> PResult<()> {
        if self.eat(";") || self.peek().is_none() || self.is("}") {
            return Ok(());
        }
        Err((self.pos(), format!("expected \";\"{}", self.found())))
    }

    fn declaration(&mut self) -> PResult<Stmt> {
        let at = self.pos();
        let (ty, n) = self.type_here().unwrap();
        self.at += n;
        let mut list = Vec::new();
        loop {
            let nat = self.pos();
            let name = self.ident()?;
            let mut t = ty;
            if self.is("[") && matches!(self.peek_at(1), Some(Tok::P("]"))) {
                self.at += 2;
                t.array = true;
            }
            // Declared after its value is read: `float x = x + 1` reads an
            // outer `x`.
            let init = if self.eat("=") {
                Some(self.assign()?)
            } else {
                None
            };
            let slot = self.declare(&name, Some(t), nat)?;
            list.push((slot, t, init));
            if !self.eat(",") {
                break;
            }
        }
        self.end_statement()?;
        Ok(Stmt {
            at,
            s: S::Decl(list),
        })
    }

    // ---- expressions ----

    fn expr(&mut self) -> PResult<Expr> {
        self.assign()
    }

    fn assign(&mut self) -> PResult<Expr> {
        self.deeper()?;
        let lhs = self.ternary()?;
        let op = match self.peek() {
            Some(Tok::P("=")) => Some(None),
            Some(Tok::P("+=")) => Some(Some(Op::Add)),
            Some(Tok::P("-=")) => Some(Some(Op::Sub)),
            Some(Tok::P("*=")) => Some(Some(Op::Mul)),
            Some(Tok::P("/=")) => Some(Some(Op::Div)),
            Some(Tok::P("%=")) => Some(Some(Op::Mod)),
            _ => None,
        };
        let out = match op {
            None => lhs,
            Some(op) => {
                let at = self.pos();
                self.at += 1;
                let place = self.place(lhs, at)?;
                let rhs = self.assign()?;
                Expr {
                    at,
                    e: E::Assign(place, op, Box::new(rhs)),
                }
            }
        };
        self.nesting -= 1;
        Ok(out)
    }

    /// An expression something can be stored into.
    fn place(&mut self, e: Expr, at: usize) -> PResult<Place> {
        let mut path = Vec::new();
        let mut cur = e;
        loop {
            match cur.e {
                E::Local(slot) => {
                    path.reverse();
                    self.frame().assigned.push(slot);
                    return Ok(Place {
                        root: Root::Local(slot),
                        path,
                    });
                }
                E::Attr(k) => {
                    self.attrs[k].written = true;
                    path.reverse();
                    return Ok(Place {
                        root: Root::Attr(k),
                        path,
                    });
                }
                E::Builtin(Bi::P) => {
                    let k = self.attr(None, "P", cur.at)?;
                    self.attrs[k].written = true;
                    path.reverse();
                    return Ok(Place {
                        root: Root::Attr(k),
                        path,
                    });
                }
                E::Comp(inner, c) => {
                    path.push(Sel::Comp(c));
                    cur = *inner;
                }
                E::Index(inner, i) => {
                    path.push(Sel::Index(*i));
                    cur = *inner;
                }
                _ => return Err((at, "this cannot be assigned to".into())),
            }
        }
    }

    fn ternary(&mut self) -> PResult<Expr> {
        let c = self.or()?;
        if self.is("?") {
            let at = self.pos();
            self.at += 1;
            let a = self.assign()?;
            self.expect(":")?;
            let b = self.assign()?;
            return Ok(Expr {
                at,
                e: E::Cond(Box::new(c), Box::new(a), Box::new(b)),
            });
        }
        Ok(c)
    }

    fn or(&mut self) -> PResult<Expr> {
        let mut a = self.and()?;
        while self.is("||") {
            let at = self.pos();
            self.at += 1;
            let b = self.and()?;
            a = Expr {
                at,
                e: E::Or(Box::new(a), Box::new(b)),
            };
        }
        Ok(a)
    }

    fn and(&mut self) -> PResult<Expr> {
        let mut a = self.equality()?;
        while self.is("&&") {
            let at = self.pos();
            self.at += 1;
            let b = self.equality()?;
            a = Expr {
                at,
                e: E::And(Box::new(a), Box::new(b)),
            };
        }
        Ok(a)
    }

    fn binary_level(
        &mut self,
        ops: &[(&str, Op)],
        next: fn(&mut Self) -> PResult<Expr>,
    ) -> PResult<Expr> {
        let mut a = next(self)?;
        'outer: loop {
            for (p, op) in ops {
                if self.is(p) {
                    let at = self.pos();
                    self.at += 1;
                    let b = next(self)?;
                    a = Expr {
                        at,
                        e: E::Bin(*op, Box::new(a), Box::new(b)),
                    };
                    continue 'outer;
                }
            }
            return Ok(a);
        }
    }

    fn equality(&mut self) -> PResult<Expr> {
        self.binary_level(&[("==", Op::Eq), ("!=", Op::Ne)], Self::relation)
    }

    fn relation(&mut self) -> PResult<Expr> {
        self.binary_level(
            &[("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)],
            Self::sum,
        )
    }

    fn sum(&mut self) -> PResult<Expr> {
        self.binary_level(&[("+", Op::Add), ("-", Op::Sub)], Self::product)
    }

    fn product(&mut self) -> PResult<Expr> {
        self.binary_level(
            &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Mod)],
            Self::unary,
        )
    }

    fn unary(&mut self) -> PResult<Expr> {
        let at = self.pos();
        self.deeper()?;
        let out = if self.eat("-") {
            let e = self.unary()?;
            match e.e {
                E::Lit(Val::Int(i)) => Expr {
                    at,
                    e: E::Lit(Val::Int(i.wrapping_neg())),
                },
                E::Lit(Val::Float(f)) => Expr {
                    at,
                    e: E::Lit(Val::Float(-f)),
                },
                _ => Expr {
                    at,
                    e: E::Neg(Box::new(e)),
                },
            }
        } else if self.eat("+") {
            self.unary()?
        } else if self.eat("!") {
            Expr {
                at,
                e: E::Not(Box::new(self.unary()?)),
            }
        } else if self.is("++") || self.is("--") {
            let step = if self.eat("++") {
                1
            } else {
                self.at += 1;
                -1
            };
            let target = self.unary()?;
            let place = self.place(target, at)?;
            Expr {
                at,
                e: E::Step(place, step, false),
            }
        } else {
            self.power()?
        };
        self.nesting -= 1;
        Ok(out)
    }

    fn power(&mut self) -> PResult<Expr> {
        let a = self.postfix()?;
        if self.is("^") {
            let at = self.pos();
            self.at += 1;
            let b = self.unary()?;
            return Ok(Expr {
                at,
                e: E::Bin(Op::Pow, Box::new(a), Box::new(b)),
            });
        }
        Ok(a)
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        loop {
            let at = self.pos();
            if self.eat(".") {
                let name = self.ident()?;
                let c = match name.as_str() {
                    "x" | "r" | "u" => 0,
                    "y" | "g" | "v" => 1,
                    "z" | "b" => 2,
                    "w" | "a" => 3,
                    other => {
                        return Err((at, format!("no component .{other}: use .x .y .z or .w")))
                    }
                };
                e = Expr {
                    at,
                    e: E::Comp(Box::new(e), c),
                };
            } else if self.eat("[") {
                let i = self.expr()?;
                self.expect("]")?;
                e = Expr {
                    at,
                    e: E::Index(Box::new(e), Box::new(i)),
                };
            } else if self.is("++") || self.is("--") {
                let step = if self.eat("++") {
                    1
                } else {
                    self.at += 1;
                    -1
                };
                let place = self.place(e, at)?;
                e = Expr {
                    at,
                    e: E::Step(place, step, true),
                };
            } else {
                return Ok(e);
            }
        }
    }

    fn args(&mut self) -> PResult<Vec<Expr>> {
        let mut a = Vec::new();
        if self.eat(")") {
            return Ok(a);
        }
        loop {
            a.push(self.assign()?);
            if self.eat(")") {
                return Ok(a);
            }
            self.expect(",")?;
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        let at = self.pos();
        let Some((tok, _)) = self.toks.get(self.at).cloned() else {
            return Err((at, "expected a value at the end".into()));
        };
        self.at += 1;
        match tok {
            Tok::Int(i) => Ok(Expr {
                at,
                e: E::Lit(Val::Int(i)),
            }),
            Tok::Float(f) => Ok(Expr {
                at,
                e: E::Lit(Val::Float(f)),
            }),
            Tok::Str(s) => Ok(Expr {
                at,
                e: E::Lit(Val::Str(Arc::from(s.as_str()))),
            }),
            Tok::Attr(letter, name) => {
                let k = self.attr(letter, &name, at)?;
                Ok(Expr { at, e: E::Attr(k) })
            }
            Tok::P("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::P("{") => {
                let mut items = Vec::new();
                if !self.eat("}") {
                    loop {
                        items.push(self.assign()?);
                        if self.eat("}") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                // Constants made once, not each time the code runs.
                let consts: Option<Vec<Val>> = items
                    .iter()
                    .map(|e| {
                        if let E::Lit(v) = &e.e {
                            Some(v.clone())
                        } else {
                            None
                        }
                    })
                    .collect();
                if let Some(vals) = consts
                    && let Ok(v) = list(vals)
                {
                    return Ok(Expr { at, e: E::Lit(v) });
                }
                Ok(Expr {
                    at,
                    e: E::List(items),
                })
            }
            Tok::Ident(name) => {
                if self.eat("(") {
                    let args = self.args()?;
                    return self.call(&name, args, at);
                }
                if let Some(slot) = self.lookup(&name) {
                    return Ok(Expr {
                        at,
                        e: E::Local(slot),
                    });
                }
                // `name = …` with no type: a new local, as the formula
                // language's wrangles had.
                if self.is("=") {
                    let slot = self.declare(&name, None, at)?;
                    return Ok(Expr {
                        at,
                        e: E::Local(slot),
                    });
                }
                let e = match name.as_str() {
                    "P" | "pos" | "position" => E::Builtin(Bi::P),
                    "N" | "normal" => E::Builtin(Bi::N),
                    "x" => E::Builtin(Bi::Comp(false, 0)),
                    "y" => E::Builtin(Bi::Comp(false, 1)),
                    "z" => E::Builtin(Bi::Comp(false, 2)),
                    "nx" => E::Builtin(Bi::Comp(true, 0)),
                    "ny" => E::Builtin(Bi::Comp(true, 1)),
                    "nz" => E::Builtin(Bi::Comp(true, 2)),
                    "i" | "index" => E::Builtin(Bi::Elem),
                    "id" => E::Builtin(Bi::Id),
                    "pi" | "PI" | "M_PI" => E::Lit(Val::Float(std::f32::consts::PI)),
                    "tau" => E::Lit(Val::Float(std::f32::consts::TAU)),
                    "e" | "M_E" => E::Lit(Val::Float(std::f32::consts::E)),
                    "true" => E::Lit(Val::Int(1)),
                    "false" => E::Lit(Val::Int(0)),
                    _ => return Err((at, format!("unknown name {name:?}"))),
                };
                Ok(Expr { at, e })
            }
            other => Err((at, format!("unexpected {}", describe(&other)))),
        }
    }

    fn call(&mut self, name: &str, mut args: Vec<Expr>, at: usize) -> PResult<Expr> {
        let arity = |(lo, hi): (usize, usize), n: usize| -> PResult<()> {
            if n < lo || n > hi {
                let want = if lo == hi {
                    format!("{lo}")
                } else if hi >= 64 {
                    format!("at least {lo}")
                } else {
                    format!("{lo} to {hi}")
                };
                return Err((
                    at,
                    format!(
                        "{name} takes {want} argument{}, not {n}",
                        if lo == 1 && hi == 1 { "" } else { "s" }
                    ),
                ));
            }
            Ok(())
        };
        if let Some(k) = self.funcs.iter().position(|f| f.name == name) {
            let n = self.funcs[k].params.len();
            arity((n, n), args.len())?;
            let writes = self.funcs[k].writes.clone();
            let places = args
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    if writes.get(i) == Some(&true) {
                        self.place(a.clone(), at).ok()
                    } else {
                        None
                    }
                })
                .collect();
            return Ok(Expr {
                at,
                e: E::User(k, args, places),
            });
        }
        if let Some(&(fname, lo, hi)) = MUTATING.iter().find(|(n, _, _)| *n == name) {
            arity((lo, hi), args.len())?;
            let first = args.remove(0);
            let place = self.place(first, at).map_err(|(a, _)| {
                (
                    a,
                    format!("{name} changes its first argument, which must be a variable"),
                )
            })?;
            return Ok(Expr {
                at,
                e: E::Mutate(fname, place, args),
            });
        }
        let Some(&(fname, lo, hi)) = FUNCTIONS.iter().find(|(n, _, _)| *n == name) else {
            return Err((at, format!("unknown function {name:?}")));
        };
        if EDITING.contains(&fname) {
            self.edits = true;
        }
        arity((lo, hi), args.len())?;
        if fname == "xyzdist" && args.len() > 2 {
            let outs = args.split_off(2);
            let places = outs
                .into_iter()
                .map(|e| {
                    self.place(e, at).map_err(|(a, _)| {
                        (
                            a,
                            "xyzdist gives the primitive and uv through variables".to_string(),
                        )
                    })
                })
                .collect::<PResult<Vec<_>>>()?;
            return Ok(Expr {
                at,
                e: E::CallOut(fname, args, places),
            });
        }
        Ok(Expr {
            at,
            e: E::Call(fname, args),
        })
    }
}

fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "if" | "else"
            | "for"
            | "foreach"
            | "while"
            | "do"
            | "break"
            | "continue"
            | "return"
            | "int"
            | "float"
            | "vector"
            | "vector4"
            | "string"
            | "matrix"
            | "matrix3"
            | "void"
            | "const"
    )
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Int(i) => format!("{i}"),
        Tok::Float(f) => format!("{f}"),
        Tok::Str(s) => format!("{s:?}"),
        Tok::Ident(n) => n.clone(),
        Tok::Attr(_, n) => format!("@{n}"),
        Tok::P(p) => format!("{p:?}"),
    }
}

/// Wrangle code, parsed once and run on any geometry.
#[derive(Debug)]
pub struct Program {
    src: String,
    body: Vec<Stmt>,
    slot_ty: Vec<Option<Ty>>,
    funcs: Vec<Func>,
    attrs: Vec<AttrUse>,
    edits: bool,
}

impl Program {
    /// Parses `src`; errors say where (`line 3, column 14: …`).
    pub fn parse(src: &str) -> Result<Program, String> {
        let toks = lex(src).map_err(|(at, m)| format!("{}: {m}", where_is(src, at)))?;
        let p = Parser {
            src,
            toks,
            at: 0,
            frames: vec![FrameScopes {
                scopes: vec![Scope { names: Vec::new() }],
                slot_ty: Vec::new(),
                ret: None,
                assigned: Vec::new(),
            }],
            funcs: Vec::new(),
            attrs: Vec::new(),
            nesting: 0,
            edits: false,
        };
        p.program()
            .map_err(|(at, m)| format!("{}: {m}", where_is(src, at)))
    }

    /// Runs the code over `over` of `geometry`. `inputs` are the second to
    /// fourth inputs (`point(1, …)`), `channels` what `ch` reads.
    pub fn run(
        &self,
        geometry: &Geometry,
        over: RunOver,
        inputs: &[Geometry],
        channels: &Channels,
    ) -> Result<Geometry, String> {
        let extra: Vec<View> = inputs
            .iter()
            .take(3)
            .map(|g| View::new(home(g), &g.detail))
            .collect();
        let mut g = geometry.clone();
        let mut pieces = Vec::new();
        // The geometry's own attributes go from each part's run into the
        // next, so what one part adds to the next adds to.
        let mut detail = geometry.detail.clone();
        let mut each = |src: Src, class: Class, g: &mut Geometry| -> Result<(), String> {
            let mut piece = self.run_part(src, class, &detail, &extra, channels)?;
            detail = std::mem::take(&mut piece.detail);
            pieces.push(piece);
            match src {
                Src::Mesh(_) => g.mesh = None,
                Src::Curves(_) => g.curves = None,
                Src::Points(_) => g.points = None,
                Src::Instances(_) => g.instances = None,
                Src::Empty => {}
            }
            Ok(())
        };
        match over {
            RunOver::Detail => each(home(geometry), Class::Detail, &mut g)?,
            RunOver::Points => {
                if let Some(m) = &geometry.mesh {
                    each(Src::Mesh(m), Class::Point, &mut g)?;
                }
                if let Some(c) = &geometry.curves {
                    each(Src::Curves(c), Class::Point, &mut g)?;
                }
                if let Some(p) = &geometry.points {
                    each(Src::Points(p), Class::Point, &mut g)?;
                }
            }
            RunOver::Primitives | RunOver::Faces | RunOver::Curves => {
                if let (Some(m), false) = (&geometry.mesh, over == RunOver::Curves) {
                    each(Src::Mesh(m), Class::Prim, &mut g)?;
                }
                if let (Some(c), false) = (&geometry.curves, over == RunOver::Faces) {
                    each(Src::Curves(c), Class::Prim, &mut g)?;
                }
            }
            RunOver::Vertices => {
                if let Some(m) = &geometry.mesh {
                    each(Src::Mesh(m), Class::Vertex, &mut g)?;
                }
                if let Some(c) = &geometry.curves {
                    each(Src::Curves(c), Class::Vertex, &mut g)?;
                }
            }
            RunOver::Instances => {
                if let Some(i) = &geometry.instances {
                    each(Src::Instances(i), Class::Point, &mut g)?;
                }
            }
        }
        if pieces.is_empty() {
            return Ok(g);
        }
        pieces.insert(0, g);
        let mut out = super::nodes::join(&pieces);
        out.detail = detail;
        Ok(out)
    }

    fn run_part(
        &self,
        src: Src,
        class: Class,
        detail: &Attributes,
        extra: &[View],
        channels: &Channels,
    ) -> Result<Geometry, String> {
        let view = View::new(src, detail);
        let at_err = |at: usize, m: String| format!("{}: {m}", where_is(&self.src, at));
        let bound = self
            .attrs
            .iter()
            .map(|a| bind(a, class, &view).map_err(|m| at_err(a.at, m)))
            .collect::<Result<Vec<_>, _>>()?;
        let n = match class {
            Class::Point => view.t.npoints(),
            Class::Prim => view.t.nprims(),
            Class::Vertex => view.t.verts.len(),
            Class::Detail => 1,
        };
        // Each @name as it came in, found once.
        let asrc: Vec<Option<Arc<Column>>> = bound
            .iter()
            .map(|b| match b {
                Bound::Named { name, .. } => view.column(name, class),
                _ => None,
            })
            .collect();
        let mut inputs: Vec<&View> = vec![&view];
        inputs.extend(extra.iter());
        // Code that only writes its own elements' attributes runs in parts
        // at once; code that makes or deletes geometry runs in order, so
        // what it makes is numbered as it would be.
        // An attribute whose type its first write fixes needs that write to
        // come first, as in one run in order.
        let typed = self
            .attrs
            .iter()
            .zip(&bound)
            .all(|(a, b)| !a.written || !matches!(b, Bound::Named { ty: None, .. }));
        let parallel = cfg!(all(feature = "parallel", not(target_arch = "wasm32")))
            && !self.edits
            && typed
            && class != Class::Detail
            && n >= 4096;
        let parts: Vec<(usize, usize)> = if parallel {
            let size = (n / (parallelism() * 4)).max(1024);
            (0..n).step_by(size).map(|b| (b, size.min(n - b))).collect()
        } else {
            vec![(0, n)]
        };
        let run = |&(base, len): &(usize, usize)| {
            self.run_chunk(&inputs, class, n, base, len, bound.clone(), &asrc, channels)
        };
        #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
        let results: Vec<_> = if parallel {
            use rayon::prelude::*;
            parts.par_iter().map(run).collect()
        } else {
            parts.iter().map(run).collect()
        };
        #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
        let results: Vec<_> = parts.iter().map(run).collect();
        let mut chunks = Vec::with_capacity(results.len());
        for r in results {
            match r {
                Ok(c) => chunks.push(c),
                Err(RunErr { at, elem, msg }) => {
                    let what = match class {
                        Class::Point if src.is_instances() => format!(" (instance {elem})"),
                        Class::Point => format!(" (point {elem})"),
                        Class::Prim => format!(" (primitive {elem})"),
                        Class::Vertex => format!(" (vertex {elem})"),
                        Class::Detail => String::new(),
                    };
                    return Err(format!("{}{what}", at_err(at, msg)));
                }
            }
        }
        let out = merge(chunks, &parts, &view, class, n, &asrc)?;
        out.finish(view.t.clone())
    }

    /// Runs elements `base..base + len`.
    #[allow(clippy::too_many_arguments)]
    fn run_chunk<'p>(
        &'p self,
        inputs: &[&'p View],
        class: Class,
        n: usize,
        base: usize,
        len: usize,
        bound: Vec<Bound>,
        asrc: &'p [Option<Arc<Column>>],
        channels: &'p Channels,
    ) -> Result<Chunk, RunErr> {
        let attrs = bound.len();
        let mut ex = Exec {
            prog: self,
            inputs: inputs.to_vec(),
            class,
            n,
            elem: 0,
            base,
            len,
            bound,
            abufs: vec![None; attrs],
            asrc,
            out: Out::default(),
            channels,
            steps: 0,
            depth: 0,
            nest: 0,
        };
        let mut frame: Vec<Val> = Vec::new();
        for e in base..base + len {
            ex.elem = e;
            ex.steps = 0;
            ex.depth = 0;
            ex.nest = 0;
            frame.clear();
            frame.extend(
                self.slot_ty
                    .iter()
                    .map(|t| t.map(|t| t.default()).unwrap_or(Val::Float(0.0))),
            );
            if let Err(RtErr { at, msg }) = ex.block(&self.body, &mut frame, &self.slot_ty) {
                return Err(RunErr { at, elem: e, msg });
            }
        }
        Ok(Chunk {
            out: ex.out,
            abufs: ex.abufs,
            bound: ex.bound,
        })
    }
}

/// How many threads parts of a wrangle run on.
fn parallelism() -> usize {
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    {
        rayon::current_num_threads().max(1)
    }
    #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
    {
        1
    }
}

/// A run's error: where in the code, on which element.
struct RunErr {
    at: usize,
    elem: usize,
    msg: String,
}

/// What a run over some elements left: its buffers (for those elements)
/// and its edits.
struct Chunk {
    out: Out,
    abufs: Vec<Option<Column>>,
    bound: Vec<Bound>,
}

/// The parts' buffers put together over all `n` elements; the edits are
/// the one part's (code that edits runs in one part).
fn merge(
    mut chunks: Vec<Chunk>,
    parts: &[(usize, usize)],
    view: &View,
    class: Class,
    n: usize,
    asrc: &[Option<Arc<Column>>],
) -> Result<Out, String> {
    let mut out = Out::default();
    if chunks.iter().any(|c| c.out.pos.is_some()) {
        let mut full = view.t.pos.clone();
        for (c, &(b, l)) in chunks.iter().zip(parts) {
            if let Some(p) = &c.out.pos {
                full[b..b + l].copy_from_slice(p);
            }
        }
        out.pos = Some(full);
    }
    if chunks.iter().any(|c| c.out.xforms.is_some()) {
        let mut full: Vec<[f32; 16]> = view
            .t
            .inst
            .as_ref()
            .map(|i| i.transforms.iter().map(|t| t.elements).collect())
            .unwrap_or_default();
        for (c, &(b, l)) in chunks.iter().zip(parts) {
            if let Some(x) = &c.out.xforms {
                full[b..b + l].copy_from_slice(x);
            }
        }
        out.xforms = Some(full);
    }
    for k in 0..asrc.len() {
        // The type the first part to write it gave it.
        let Some(first) = chunks.iter().position(|c| c.abufs[k].is_some()) else {
            continue;
        };
        let Bound::Named {
            name,
            ty: Some(ty),
            group,
        } = &chunks[first].bound[k]
        else {
            continue;
        };
        let (name, ty, group) = (name.clone(), *ty, *group);
        let mut full = match &asrc[k] {
            Some(c) => convert_column(c, ty, group)?,
            None if name == "normal"
                && !group
                && class != Class::Detail
                && view.normals(class).len() == n =>
            {
                convert_column(
                    &Column::Vector(view.normals(class).clone().into()),
                    ty,
                    false,
                )?
            }
            None => new_column(ty, group, n)?,
        };
        for (c, &(b, _)) in chunks.iter().zip(parts) {
            if let Some(col) = &c.abufs[k] {
                let col = convert_column(col, ty, group)?;
                for j in 0..col.len() {
                    set_cell(&mut full, b + j, &cell(&col, j))?;
                }
            }
        }
        out.bufs.insert((class, name), full);
    }
    if chunks.len() == 1 {
        let c = chunks.pop().unwrap().out;
        out.sets = c.sets;
        out.new_points = c.new_points;
        out.new_prims = c.new_prims;
        out.dead_points = c.dead_points;
        out.dead_prims = c.dead_prims;
    }
    Ok(out)
}

/// What a wrangle runs over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOver {
    /// Once, for the whole geometry: where loops make points and
    /// primitives.
    Detail,
    /// Every point: of the mesh, the curves and the point cloud, each in
    /// turn.
    Points,
    /// Every face and every curve.
    Primitives,
    /// Every face only.
    Faces,
    /// Every curve only.
    Curves,
    /// Every face corner (and curve point).
    Vertices,
    /// Every instance, as a point: `@P` is its translation.
    Instances,
}

impl RunOver {
    /// Houdini's names (`Points`, `Primitives`, `Vertices`, `Detail`) or
    /// Blender's domains (`Point`, `Face`, `Corner`, `Curve`, `Instance`).
    pub fn from_name(name: &str) -> Option<RunOver> {
        Some(match name {
            "Detail" | "DETAIL" | "Detail (only once)" => RunOver::Detail,
            "Points" => RunOver::Points,
            "Primitives" | "PRIMITIVES" | "Prims" => RunOver::Primitives,
            "Vertices" | "VERTICES" => RunOver::Vertices,
            "Instances" | "INSTANCES" => RunOver::Instances,
            other => match Domain::from_name(other)? {
                Domain::Point => RunOver::Points,
                Domain::Face => RunOver::Faces,
                Domain::Curve => RunOver::Curves,
                Domain::Corner => RunOver::Vertices,
                Domain::Instance => RunOver::Instances,
                Domain::Edge => return None,
            },
        })
    }

    /// A Blender domain's wrangle (`Edge` has none).
    pub fn from_domain(domain: Domain) -> Result<RunOver, String> {
        Ok(match domain {
            Domain::Point => RunOver::Points,
            Domain::Face => RunOver::Faces,
            Domain::Curve => RunOver::Curves,
            Domain::Corner => RunOver::Vertices,
            Domain::Instance => RunOver::Instances,
            Domain::Edge => return Err("a wrangle cannot run over edges".into()),
        })
    }
}

/// The wrangle's parameters, which `ch`, `chf`, `chi`, `chv` and `chs`
/// read. `Time`, `Frame` and `TimeInc` are `@Time`, `@Frame` and
/// `@TimeInc`.
#[derive(Clone, Debug, Default)]
pub struct Channels {
    pub values: BTreeMap<String, Value>,
    pub strings: BTreeMap<String, String>,
}

/// Runs `code` once over `over` of `geometry`: see [`Program::run`].
pub fn wrangle(geometry: &Geometry, over: RunOver, code: &str) -> Result<Geometry, String> {
    Program::parse(code)?.run(geometry, over, &[], &Channels::default())
}

// ---- geometry -------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Class {
    Point,
    Prim,
    Vertex,
    Detail,
}

/// The component a run reads and writes.
#[derive(Clone, Copy)]
enum Src<'g> {
    Mesh(&'g Mesh),
    Curves(&'g Curves),
    Points(&'g PointCloud),
    Instances(&'g Instances),
    Empty,
}

impl Src<'_> {
    fn is_instances(&self) -> bool {
        matches!(self, Src::Instances(_))
    }
}

/// A geometry's main component, as Houdini sees one geometry: the mesh,
/// else the curves, the points, the instances.
fn home(g: &Geometry) -> Src<'_> {
    if let Some(m) = &g.mesh {
        Src::Mesh(m)
    } else if let Some(c) = &g.curves {
        Src::Curves(c)
    } else if let Some(p) = &g.points {
        Src::Points(p)
    } else if let Some(i) = &g.instances {
        Src::Instances(i)
    } else {
        Src::Empty
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Home {
    Mesh,
    Curves,
    Points,
    Instances,
}

/// A component as Houdini's tables: points, primitives (each a run of
/// vertices, each vertex naming a point) and their attributes.
#[derive(Clone)]
struct Tables {
    home: Home,
    pos: Vec<Vector3>,
    pa: Attributes,
    offsets: Vec<u32>,
    verts: Vec<u32>,
    closed: Vec<bool>,
    /// Lines (curves) rather than polygons (faces).
    line: Vec<bool>,
    ra: Attributes,
    /// Vertex attributes: a mesh's corners'.
    va: Attributes,
    loose: Vec<[u32; 2]>,
    inst: Option<Instances>,
    /// The geometry's own attributes: one value each.
    da: Attributes,
}

impl Tables {
    fn new(src: Src) -> Tables {
        let mut t = Tables {
            home: Home::Points,
            pos: Vec::new(),
            pa: Attributes::new(),
            offsets: vec![0],
            verts: Vec::new(),
            closed: Vec::new(),
            line: Vec::new(),
            ra: Attributes::new(),
            va: Attributes::new(),
            loose: Vec::new(),
            inst: None,
            da: Attributes::new(),
        };
        match src {
            Src::Mesh(m) => {
                t.home = Home::Mesh;
                t.pos = m.positions.to_vec();
                t.pa = m.point_attributes.clone();
                if !m.face_offsets.is_empty() {
                    t.offsets = m.face_offsets.to_vec();
                }
                t.verts = m.corner_verts.to_vec();
                t.closed = vec![true; m.faces_len()];
                t.line = vec![false; m.faces_len()];
                t.ra = m.face_attributes.clone();
                t.va = m.corner_attributes.clone();
                t.loose = m.loose_edges.to_vec();
            }
            Src::Curves(c) => {
                t.home = Home::Curves;
                t.pos = c.positions.to_vec();
                t.pa = c.point_attributes.clone();
                if !c.curve_offsets.is_empty() {
                    t.offsets = c.curve_offsets.to_vec();
                }
                t.verts = (0..c.positions.len() as u32).collect();
                t.closed = c.cyclic.to_vec();
                t.line = vec![true; c.curves_len()];
                t.ra = c.curve_attributes.clone();
            }
            Src::Points(p) => {
                t.pos = p.positions.to_vec();
                t.pa = p.attributes.clone();
            }
            Src::Instances(i) => {
                t.home = Home::Instances;
                t.pos = i
                    .transforms
                    .iter()
                    .map(|m| Vector3::new(m.elements[12], m.elements[13], m.elements[14]))
                    .collect();
                t.pa = i.attributes.clone();
                t.inst = Some(i.clone());
            }
            Src::Empty => {}
        }
        t
    }

    fn npoints(&self) -> usize {
        self.pos.len()
    }

    fn nprims(&self) -> usize {
        self.offsets.len() - 1
    }

    fn prim(&self, p: usize) -> &[u32] {
        &self.verts[self.offsets[p] as usize..self.offsets[p + 1] as usize]
    }

    fn class_len(&self, class: Class) -> usize {
        match class {
            Class::Point => self.npoints(),
            Class::Prim => self.nprims(),
            Class::Vertex => self.verts.len(),
            Class::Detail => 1,
        }
    }

    /// A class's attributes: curves keep vertex attributes on their points.
    fn attrs_mut(&mut self, class: Class) -> &mut Attributes {
        match class {
            Class::Detail => &mut self.da,
            Class::Prim => &mut self.ra,
            Class::Vertex if self.home == Home::Mesh => &mut self.va,
            _ => &mut self.pa,
        }
    }

    fn attrs(&self, class: Class) -> &Attributes {
        match class {
            Class::Detail => &self.da,
            Class::Prim => &self.ra,
            Class::Vertex if self.home == Home::Mesh => &self.va,
            _ => &self.pa,
        }
    }

    /// The tables as geometry, without the dead points and primitives (and
    /// the primitives using dead points). Faces stay a mesh, lines curves;
    /// a primitive of the other kind becomes the other component, with
    /// copies of its points.
    fn into_geometry(
        self,
        point_alive: &[bool],
        prim_alive: &[bool],
        old_points: usize,
    ) -> Geometry {
        let t = self;
        let alive: Vec<usize> = (0..t.nprims())
            .filter(|&p| prim_alive[p] && t.prim(p).iter().all(|&v| point_alive[v as usize]))
            .collect();
        let polys: Vec<usize> = alive
            .iter()
            .copied()
            .filter(|&p| !t.line[p] && t.prim(p).len() >= 3)
            .collect();
        let lines: Vec<usize> = alive
            .iter()
            .copied()
            .filter(|&p| t.line[p] || (2..3).contains(&t.prim(p).len()))
            .collect();
        let mut used = vec![false; t.npoints()];
        for &p in &alive {
            for &v in t.prim(p) {
                used[v as usize] = true;
            }
        }
        let mut g = Geometry::default();
        match t.home {
            Home::Mesh => {
                let kept: Vec<usize> = (0..t.npoints()).filter(|&i| point_alive[i]).collect();
                g.mesh = Some(t.mesh(&kept, &polys));
            }
            Home::Curves | Home::Points | Home::Instances => {
                if !polys.is_empty() {
                    let mut in_poly = vec![false; t.npoints()];
                    for &p in &polys {
                        for &v in t.prim(p) {
                            in_poly[v as usize] = true;
                        }
                    }
                    let kept: Vec<usize> = (0..t.npoints()).filter(|&i| in_poly[i]).collect();
                    g.mesh = Some(t.mesh(&kept, &polys));
                }
                // Points that are only points: the cloud's own, and new
                // ones no primitive took.
                let lone: Vec<usize> = (0..t.npoints())
                    .filter(|&i| {
                        point_alive[i]
                            && (if i < old_points {
                                t.home == Home::Points
                            } else {
                                !used[i]
                            })
                    })
                    .collect();
                if t.home == Home::Instances {
                    let inst = t.inst.as_ref().unwrap();
                    let kept: Vec<usize> = (0..old_points).filter(|&i| point_alive[i]).collect();
                    let transforms = kept
                        .iter()
                        .map(|&i| {
                            let mut m = inst.transforms[i];
                            m.elements[12] = t.pos[i].x;
                            m.elements[13] = t.pos[i].y;
                            m.elements[14] = t.pos[i].z;
                            m
                        })
                        .collect();
                    g.instances = Some(Instances {
                        references: inst.references.clone(),
                        reference_index: kept.iter().map(|&i| inst.reference_index[i]).collect(),
                        transforms,
                        attributes: t
                            .pa
                            .iter()
                            .map(|(k, c)| (k.clone(), c.gather(&kept)))
                            .collect(),
                    });
                }
                if !lone.is_empty() || (t.home == Home::Points && old_points > 0) {
                    g.points = Some(PointCloud {
                        positions: lone.iter().map(|&i| t.pos[i]).collect(),
                        attributes: t
                            .pa
                            .iter()
                            .map(|(k, c)| (k.clone(), c.gather(&lone)))
                            .collect(),
                    });
                }
            }
        }
        if !lines.is_empty() || t.home == Home::Curves {
            let mut c = Curves {
                curve_offsets: vec![0].into(),
                ..Default::default()
            };
            let mut pts = Vec::new();
            for &p in &lines {
                pts.extend(t.prim(p).iter().map(|&v| v as usize));
                c.curve_offsets.push(pts.len() as u32);
                c.cyclic.push(t.line[p] && t.closed[p]);
            }
            c.positions = pts.iter().map(|&i| t.pos[i]).collect();
            c.point_attributes =
                t.pa.iter()
                    .map(|(k, col)| (k.clone(), col.gather(&pts)))
                    .collect();
            c.curve_attributes =
                t.ra.iter()
                    .map(|(k, col)| (k.clone(), col.gather(&lines)))
                    .collect();
            g.curves = Some(c);
        }
        g
    }

    /// A mesh of the points `kept` and the faces `polys`.
    fn mesh(&self, kept: &[usize], polys: &[usize]) -> Mesh {
        let mut remap = vec![u32::MAX; self.npoints()];
        for (n, &i) in kept.iter().enumerate() {
            remap[i] = n as u32;
        }
        let mut m = Mesh {
            positions: kept.iter().map(|&i| self.pos[i]).collect(),
            face_offsets: vec![0].into(),
            ..Default::default()
        };
        m.point_attributes = self
            .pa
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(kept)))
            .collect();
        m.face_attributes = self
            .ra
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(polys)))
            .collect();
        let corners: Vec<usize> = polys
            .iter()
            .flat_map(|&p| self.offsets[p] as usize..self.offsets[p + 1] as usize)
            .collect();
        m.corner_attributes = self
            .va
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&corners)))
            .collect();
        for &p in polys {
            m.corner_verts
                .extend(self.prim(p).iter().map(|&v| remap[v as usize]));
            m.face_offsets.push(m.corner_verts.len() as u32);
        }
        m.loose_edges = self
            .loose
            .iter()
            .filter(|e| remap[e[0] as usize] != u32::MAX && remap[e[1] as usize] != u32::MAX)
            .map(|e| [remap[e[0] as usize], remap[e[1] as usize]])
            .collect();
        m
    }
}

/// A component read by a run, with what it is asked for worked out once.
struct View<'g> {
    t: Tables,
    src: Src<'g>,
    /// Attributes read in a class they do not live in, moved there.
    /// By class, then name: looked up by `&str`, so a read allocates
    /// nothing.
    cols: Mutex<[HashMap<String, Option<Arc<Column>>>; 4]>,
    point_prims: OnceLock<Vec<Vec<u32>>>,
    vertex_prim: OnceLock<Vec<u32>>,
    normals: [OnceLock<Vec<Vector3>>; 3],
    /// Points sorted by x, for nearest-point searches.
    by_x: OnceLock<Vec<(f32, u32)>>,
}

impl<'g> View<'g> {
    /// `src` with the attributes of the geometry it is part of.
    fn new(src: Src<'g>, detail: &Attributes) -> View<'g> {
        let mut t = Tables::new(src);
        t.da = detail.clone();
        View {
            t,
            src,
            cols: Mutex::new(Default::default()),
            point_prims: OnceLock::new(),
            vertex_prim: OnceLock::new(),
            normals: Default::default(),
            by_x: OnceLock::new(),
        }
    }

    fn len(&self, class: Class) -> usize {
        self.t.class_len(class)
    }

    fn point_prims(&self) -> &Vec<Vec<u32>> {
        self.point_prims.get_or_init(|| {
            let mut out = vec![Vec::new(); self.t.npoints()];
            for p in 0..self.t.nprims() {
                for &v in self.t.prim(p) {
                    if out[v as usize].last() != Some(&(p as u32)) {
                        out[v as usize].push(p as u32);
                    }
                }
            }
            out
        })
    }

    fn vertex_prim(&self) -> &Vec<u32> {
        self.vertex_prim.get_or_init(|| {
            let mut out = vec![0; self.t.verts.len()];
            for p in 0..self.t.nprims() {
                for v in self.t.offsets[p]..self.t.offsets[p + 1] {
                    out[v as usize] = p as u32;
                }
            }
            out
        })
    }

    /// The vertex's point.
    fn vertex_point(&self, v: usize) -> usize {
        self.t.verts[v] as usize
    }

    fn centroid(&self, p: usize) -> Vector3 {
        let pts = self.t.prim(p);
        if pts.is_empty() {
            return Vector3::ZERO;
        }
        pts.iter()
            .fold(Vector3::ZERO, |a, &v| a + self.t.pos[v as usize])
            * (1.0 / pts.len() as f32)
    }

    fn position(&self, class: Class, i: usize) -> Vector3 {
        match class {
            Class::Point => self.t.pos[i],
            Class::Prim => self.centroid(i),
            Class::Vertex => self.t.pos[self.vertex_point(i)],
            Class::Detail => Vector3::ZERO,
        }
    }

    /// Computed normals, when there is no `normal` attribute.
    fn normals(&self, class: Class) -> &Vec<Vector3> {
        let k = match class {
            Class::Point | Class::Detail => 0,
            Class::Prim => 1,
            Class::Vertex => 2,
        };
        self.normals[k].get_or_init(|| match self.src {
            Src::Mesh(m) => {
                let d = [Domain::Point, Domain::Face, Domain::Corner][k];
                MeshContext { mesh: m, domain: d }.normal()
            }
            Src::Curves(c) => {
                let d = if class == Class::Prim {
                    Domain::Curve
                } else {
                    Domain::Point
                };
                CurveContext {
                    curves: c,
                    domain: d,
                }
                .normal()
            }
            Src::Points(p) => PointContext(p).normal(),
            Src::Instances(i) => InstanceContext(i).normal(),
            Src::Empty => Vec::new(),
        })
    }

    fn normal(&self, class: Class, i: usize) -> Vector3 {
        if let Some(c) = self.column("normal", class) {
            return c.get(i).as_vector();
        }
        self.normals(class).get(i).copied().unwrap_or(Vector3::UP)
    }

    /// The attribute `name` per element of `class`: its own, or moved from
    /// the class it lives in (averaged to coarser classes).
    fn column(&self, name: &str, class: Class) -> Option<Arc<Column>> {
        if let Some(c) = self.cols.lock().unwrap()[class as usize].get(name) {
            return c.clone();
        }
        let t = &self.t;
        let own = t.attrs(class).get(name);
        let moved = if let Some(c) = own {
            Some(c.clone())
        } else if class == Class::Detail {
            // The geometry's attributes are its own: nothing is moved up.
            None
        } else {
            let from = [Class::Point, Class::Prim, Class::Vertex]
                .into_iter()
                .filter(|c| *c != class)
                .find(|c| t.attrs(*c).contains_key(name));
            from.map(|from| {
                let c = &t.attrs(from)[name];
                let curves = t.home == Home::Curves;
                match (from, class) {
                    (Class::Point, Class::Prim) => c.mean_of(
                        &(0..t.nprims())
                            .map(|p| t.prim(p).iter().map(|&v| v as usize).collect())
                            .collect::<Vec<_>>(),
                    ),
                    (Class::Point, Class::Vertex) => {
                        c.gather(&t.verts.iter().map(|&v| v as usize).collect::<Vec<_>>())
                    }
                    (Class::Prim, Class::Point) => c.mean_of(
                        &self
                            .point_prims()
                            .iter()
                            .map(|ps| ps.iter().map(|&p| p as usize).collect())
                            .collect::<Vec<_>>(),
                    ),
                    (Class::Prim, Class::Vertex) => c.gather(
                        &self
                            .vertex_prim()
                            .iter()
                            .map(|&p| p as usize)
                            .collect::<Vec<_>>(),
                    ),
                    (Class::Vertex, Class::Point) if !curves => {
                        let mut groups = vec![Vec::new(); t.npoints()];
                        for (v, &p) in t.verts.iter().enumerate() {
                            groups[p as usize].push(v);
                        }
                        c.mean_of(&groups)
                    }
                    (Class::Vertex, Class::Prim) => c.mean_of(
                        &(0..t.nprims())
                            .map(|p| (t.offsets[p] as usize..t.offsets[p + 1] as usize).collect())
                            .collect::<Vec<_>>(),
                    ),
                    _ => c.clone(),
                }
            })
        };
        let moved = moved.filter(|c| c.len() == self.len(class)).map(Arc::new);
        self.cols.lock().unwrap()[class as usize].insert(name.to_string(), moved.clone());
        moved
    }

    /// An attribute's value at element `i` of `class` by Houdini's name,
    /// `P` and `N` included; `None` if there is no such attribute or
    /// element.
    fn read(&self, name: &str, class: Class, i: usize) -> Option<Val> {
        if i >= self.len(class) {
            return None;
        }
        if class == Class::Detail {
            return self.column(name, class).map(|c| cell(&c, 0));
        }
        let (name, group) = threers_name(name);
        match name {
            "P" => Some(Val::Vec(self.position(class, i))),
            "normal" if !group => Some(Val::Vec(self.normal(class, i))),
            _ => self.column(name, class).map(|c| cell(&c, i)),
        }
    }

    fn sorted_by_x(&self) -> &Vec<(f32, u32)> {
        self.by_x.get_or_init(|| {
            let mut v: Vec<(f32, u32)> = self
                .t
                .pos
                .iter()
                .enumerate()
                .map(|(i, p)| (p.x, i as u32))
                .collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            v
        })
    }

    /// Points within `radius` of `p`, nearest first, at most `max`.
    fn near(&self, p: Vector3, radius: f32, max: usize) -> Vec<i32> {
        let xs = self.sorted_by_x();
        let r2 = radius * radius;
        let mut found: Vec<(f32, u32)> = Vec::new();
        if radius.is_finite() {
            let lo = xs.partition_point(|e| e.0 < p.x - radius);
            for &(x, i) in &xs[lo..] {
                if x > p.x + radius {
                    break;
                }
                let d = (self.t.pos[i as usize] - p).length_sq();
                if d <= r2 {
                    found.push((d, i));
                }
            }
            found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            found.truncate(max);
        } else {
            // Out from p along x, until the gap in x alone is more than the
            // farthest of the `max` best.
            let start = xs.partition_point(|e| e.0 < p.x);
            let (mut l, mut r) = (start, start);
            loop {
                let worst = if found.len() >= max {
                    found.last().map(|f| f.0).unwrap_or(f32::INFINITY)
                } else {
                    f32::INFINITY
                };
                let dl = if l > 0 {
                    p.x - xs[l - 1].0
                } else {
                    f32::INFINITY
                };
                let dr = if r < xs.len() {
                    xs[r].0 - p.x
                } else {
                    f32::INFINITY
                };
                let (gap, take) = if dl <= dr {
                    (dl, l.wrapping_sub(1))
                } else {
                    (dr, r)
                };
                if gap == f32::INFINITY || gap * gap > worst {
                    break;
                }
                if dl <= dr {
                    l -= 1;
                } else {
                    r += 1;
                }
                let i = xs[take].1;
                let d = (self.t.pos[i as usize] - p).length_sq();
                let at = found.partition_point(|f| f.0 < d || (f.0 == d && f.1 < i));
                if at < max {
                    found.insert(at, (d, i));
                    found.truncate(max);
                }
            }
        }
        found.into_iter().map(|(_, i)| i as i32).collect()
    }

    /// The vertices (indices into `verts`) and weights giving the point at
    /// `uv` on primitive `p`. Polygons are fans of triangles from their
    /// first vertex, `u = k + b1`, `v = b2` on triangle `k` — on a
    /// triangle, Houdini's barycentric uv; lines are parametric in `u`,
    /// 0 to 1 over their vertices.
    fn prim_weights(&self, p: usize, uv: Vector3) -> Vec<(usize, f32)> {
        let (s, e) = (self.t.offsets[p] as usize, self.t.offsets[p + 1] as usize);
        let n = e - s;
        if n == 0 {
            return Vec::new();
        }
        if n == 1 {
            return vec![(s, 1.0)];
        }
        if self.t.line[p] || n == 2 {
            let segs = if self.t.closed[p] && self.t.line[p] {
                n
            } else {
                n - 1
            };
            let x = (uv.x.clamp(0.0, 1.0) * segs as f32).min(segs as f32);
            let j = (x.floor() as usize).min(segs - 1);
            let t = x - j as f32;
            return vec![(s + j, 1.0 - t), (s + (j + 1) % n, t)];
        }
        let k = (uv.x.floor().max(0.0) as usize).min(n - 3);
        let (b1, b2) = (uv.x - k as f32, uv.y);
        vec![(s, 1.0 - b1 - b2), (s + k + 1, b1), (s + k + 2, b2)]
    }

    /// An attribute (or `P`) at `uv` on primitive `p`, interpolated.
    fn at_uv(&self, name: &str, p: usize, uv: Vector3) -> Option<Val> {
        if p >= self.t.nprims() {
            return None;
        }
        let weights = self.prim_weights(p, uv);
        let (tname, _) = threers_name(name);
        // Per vertex: a vertex attribute, else the vertex's point's.
        let value = |v: usize| -> Option<Value> {
            if name == "P" {
                return Some(Value::Vector(self.t.pos[self.t.verts[v] as usize]));
            }
            if let Some(c) = self.t.va.get(tname).filter(|_| self.t.home == Home::Mesh) {
                return Some(c.get(v));
            }
            if let Some(c) = self.t.pa.get(tname) {
                return Some(c.get(self.t.verts[v] as usize));
            }
            if tname == "normal" {
                return self
                    .normals(Class::Vertex)
                    .get(v)
                    .map(|n| Value::Vector(*n));
            }
            None
        };
        if name != "P"
            && !self.t.va.contains_key(tname)
            && !self.t.pa.contains_key(tname)
            && tname != "normal"
        {
            return self.t.ra.get(tname).map(|c| cell(c, p));
        }
        let vals: Vec<(Value, f32)> = weights
            .iter()
            .map(|&(v, w)| value(v).map(|x| (x, w)))
            .collect::<Option<_>>()?;
        Some(match vals[0].0 {
            Value::Float(_) => Val::Float(vals.iter().map(|(x, w)| x.as_float() * w).sum()),
            Value::Vector(_) => Val::Vec(
                vals.iter()
                    .fold(Vector3::ZERO, |a, (x, w)| a + x.as_vector() * *w),
            ),
            Value::Color(_) => {
                let mut c = [0.0; 4];
                for (x, w) in &vals {
                    let x = x.as_color();
                    for k in 0..4 {
                        c[k] += x[k] * w;
                    }
                }
                Val::Vec4(c)
            }
            // Integers and booleans: the nearest vertex's.
            _ => Val::from_value(vals.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0),
        })
    }

    /// The nearest point on any primitive to `q`: its distance, the
    /// primitive and the uv there (see [`prim_weights`](Self::prim_weights)).
    /// Geometry without primitives gives its nearest point, primitive −1.
    fn closest(&self, q: Vector3) -> Option<(f32, i32, Vector3)> {
        let t = &self.t;
        let mut best: Option<(f32, i32, Vector3)> = None;
        let mut offer = |d2: f32, p: usize, uv: Vector3| {
            if best.is_none_or(|b| d2 < b.0) {
                best = Some((d2, p as i32, uv));
            }
        };
        for p in 0..t.nprims() {
            let pts: Vec<Vector3> = t.prim(p).iter().map(|&v| t.pos[v as usize]).collect();
            let n = pts.len();
            if n == 0 {
                continue;
            }
            if n == 1 {
                offer((pts[0] - q).length_sq(), p, Vector3::ZERO);
            } else if t.line[p] || n == 2 {
                let segs = if t.closed[p] && t.line[p] { n } else { n - 1 };
                for j in 0..segs {
                    let (a, b) = (pts[j], pts[(j + 1) % n]);
                    let ab = b - a;
                    let s = if ab.length_sq() > 0.0 {
                        ((q - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let c = a + ab * s;
                    offer(
                        (c - q).length_sq(),
                        p,
                        Vector3::new((j as f32 + s) / segs as f32, 0.0, 0.0),
                    );
                }
            } else {
                for k in 0..n - 2 {
                    let (c, b1, b2) = closest_on_triangle(q, pts[0], pts[k + 1], pts[k + 2]);
                    offer((c - q).length_sq(), p, Vector3::new(k as f32 + b1, b2, 0.0));
                }
            }
        }
        if best.is_none() && !t.pos.is_empty() {
            let i = self.near(q, f32::INFINITY, 1)[0] as usize;
            return Some(((t.pos[i] - q).length(), -1, Vector3::ZERO));
        }
        best.map(|(d2, p, uv)| (d2.sqrt(), p, uv))
    }

    /// Points joined to `pt` by an edge.
    fn neighbours(&self, pt: usize) -> Vec<i32> {
        let mut out: Vec<i32> = Vec::new();
        let mut add = |q: u32| {
            if q as usize != pt && !out.contains(&(q as i32)) {
                out.push(q as i32);
            }
        };
        for &p in &self.point_prims()[pt] {
            let p = p as usize;
            let pts = self.t.prim(p);
            let n = pts.len();
            let wrap = self.t.closed[p] && n > 2;
            for (k, &v) in pts.iter().enumerate() {
                if v as usize != pt {
                    continue;
                }
                if k > 0 {
                    add(pts[k - 1]);
                } else if wrap {
                    add(pts[n - 1]);
                }
                if k + 1 < n {
                    add(pts[k + 1]);
                } else if wrap {
                    add(pts[0]);
                }
            }
        }
        for e in &self.t.loose {
            if e[0] as usize == pt {
                add(e[1]);
            } else if e[1] as usize == pt {
                add(e[0]);
            }
        }
        out.sort_unstable();
        out
    }
}

/// The point of triangle `abc` nearest `p`, and its barycentric weights on
/// `b` and `c` (Ericson, Real-Time Collision Detection, 5.1.5).
fn closest_on_triangle(p: Vector3, a: Vector3, b: Vector3, c: Vector3) -> (Vector3, f32, f32) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, 0.0, 0.0);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, 1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, v, 0.0);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, 0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, 0.0, w);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, 1.0 - w, w);
    }
    let denom = va + vb + vc;
    if denom == 0.0 {
        return (a, 0.0, 0.0);
    }
    let (v, w) = (vb / denom, vc / denom);
    (a + ab * v + ac * w, v, w)
}

/// Houdini's attribute name as threers': `Cd` is `color`, `group_top` the
/// selection `top`.
fn threers_name(name: &str) -> (&str, bool) {
    if let Some(g) = name.strip_prefix("group_") {
        return (g, true);
    }
    (
        match name {
            "Cd" => "color",
            "N" => "normal",
            "v" => "velocity",
            "life" => "lifetime",
            other => other,
        },
        false,
    )
}

/// The type Houdini gives an attribute by its name.
fn known_type(name: &str) -> Option<Ty> {
    Some(match name {
        "P" | "N" | "Cd" | "v" | "up" | "uv" | "scale" | "trans" | "pivot" | "accel" | "force"
        | "rest" | "color" | "normal" | "velocity" => Ty::VECTOR,
        "orient" | "rot" => Ty::VECTOR4,
        "id" | "material_index" => Ty::INT,
        "pscale" | "Alpha" | "age" | "life" | "lifetime" | "radius" => Ty::FLOAT,
        _ => return None,
    })
}

/// What `@name` reads and writes in one run.
#[derive(Clone, Debug)]
enum Bound {
    P,
    N,
    /// An instance's whole transform.
    Transform,
    Num(Count),
    Channel(&'static str, f32),
    Named {
        name: String,
        ty: Option<Ty>,
        group: bool,
    },
}

#[derive(Clone, Copy, Debug)]
enum Count {
    PtNum,
    PrimNum,
    VtxNum,
    ElemNum,
    NumPt,
    NumPrim,
    NumVtx,
    NumElem,
}

fn bind(a: &AttrUse, class: Class, view: &View) -> Result<Bound, String> {
    let read_only = |b: Bound| {
        if a.written {
            Err(format!("@{} cannot be written", a.name))
        } else {
            Ok(b)
        }
    };
    let count = |c: Count| read_only(Bound::Num(c));
    match a.name.as_str() {
        "ptnum" => return count(Count::PtNum),
        "primnum" => return count(Count::PrimNum),
        "vtxnum" => return count(Count::VtxNum),
        "elemnum" => return count(Count::ElemNum),
        "numpt" => return count(Count::NumPt),
        "numprim" => return count(Count::NumPrim),
        "numvtx" => return count(Count::NumVtx),
        "numelem" => return count(Count::NumElem),
        "Time" => return read_only(Bound::Channel("Time", 0.0)),
        "Frame" => return read_only(Bound::Channel("Frame", 1.0)),
        "TimeInc" => return read_only(Bound::Channel("TimeInc", 1.0 / 24.0)),
        _ => {}
    }
    if class == Class::Detail {
        // The geometry's own attribute, by the name as written.
        let ty =
            a.ty.or_else(|| view.column(&a.name, class).map(|c| column_ty(&c)));
        return Ok(Bound::Named {
            name: a.name.clone(),
            ty,
            group: false,
        });
    }
    if a.name == "P" {
        if a.ty.is_some_and(|t| t != Ty::VECTOR) {
            return Err("@P is a vector".into());
        }
        if a.written && class != Class::Point {
            return Err("@P is written on points (and instances)".into());
        }
        return Ok(Bound::P);
    }
    if a.name == "transform" && class == Class::Point && view.t.home == Home::Instances {
        return Ok(Bound::Transform);
    }
    if a.name == "N" && !a.written && a.ty.is_none_or(|t| t == Ty::VECTOR) {
        return Ok(Bound::N);
    }
    let (name, group) = threers_name(&a.name);
    if group && a.ty.is_some_and(|t| t != Ty::INT) {
        return Err(format!("@{} is a group: an int", a.name));
    }
    let ty = if group {
        Some(Ty::INT)
    } else {
        a.ty.or_else(|| known_type(&a.name))
            .or_else(|| view.column(name, class).map(|c| column_ty(&c)))
    };
    if let Some(t) = ty {
        datum_kind(t).map_err(|m| format!("@{}: {m}", a.name))?;
    }
    Ok(Bound::Named {
        name: name.to_string(),
        ty,
        group,
    })
}

// ---- running --------------------------------------------------------------------

struct RtErr {
    at: usize,
    msg: String,
}

trait At<T> {
    fn at(self, at: usize) -> Result<T, RtErr>;
}

impl<T> At<T> for Result<T, String> {
    fn at(self, at: usize) -> Result<T, RtErr> {
        self.map_err(|msg| RtErr { at, msg })
    }
}

enum Flow {
    Next,
    Break,
    Continue,
    Return(Option<Val>),
}

/// What a run changes, applied when every element has run.
#[derive(Default)]
struct Out {
    pos: Option<Vec<Vector3>>,
    /// Instances' transforms, when `@transform` was written.
    xforms: Option<Vec<[f32; 16]>>,
    bufs: BTreeMap<(Class, String), Column>,
    sets: Vec<(Class, String, bool, usize, Val, bool)>,
    new_points: Vec<(Vector3, Option<usize>)>,
    new_prims: Vec<(bool, Vec<u32>)>,
    dead_points: Vec<usize>,
    dead_prims: Vec<(usize, bool)>,
}

impl Out {
    fn finish(self, mut t: Tables) -> Result<Geometry, String> {
        let old_points = t.npoints();
        if let Some(p) = self.pos {
            t.pos = p;
        }
        if let (Some(x), Some(inst)) = (self.xforms, &mut t.inst) {
            for (m, e) in inst.transforms.iter_mut().zip(x) {
                m.elements = e;
            }
        }
        for ((class, name), col) in self.bufs {
            // An attribute lives in one class of elements; the geometry's
            // own are apart from those.
            for c in [Class::Point, Class::Prim, Class::Vertex] {
                if class != Class::Detail && !std::ptr::eq(t.attrs(c), t.attrs(class)) {
                    t.attrs_mut(c).remove(&name);
                }
            }
            t.attrs_mut(class).insert(name, col);
        }
        // New points: copies of a point's attributes, or zeros.
        for (p, from) in &self.new_points {
            for col in t.pa.values_mut() {
                let from = from.filter(|&f| f < col.len());
                push_cell(col, from);
            }
            t.pos.push(*p);
        }
        for (line, pts) in &self.new_prims {
            for col in t.ra.values_mut() {
                push_cell(col, None);
            }
            if t.home == Home::Mesh {
                for col in t.va.values_mut() {
                    for _ in pts {
                        push_cell(col, None);
                    }
                }
            }
            t.verts.extend(pts);
            t.offsets.push(t.verts.len() as u32);
            t.closed.push(!*line);
            t.line.push(*line);
        }
        for (class, name, group, i, v, add) in self.sets {
            if class == Class::Point && name == "P" {
                if i < t.pos.len() {
                    let p = v.vector()?;
                    t.pos[i] = if add { t.pos[i] + p } else { p };
                }
                continue;
            }
            let n = t.class_len(class);
            if i >= n {
                continue;
            }
            let attrs = t.attrs_mut(class);
            if !attrs.contains_key(&name) {
                let ty = if group {
                    Ty::INT
                } else {
                    known_type(&name).unwrap_or(v.ty())
                };
                attrs.insert(name.clone(), new_column(ty, group, n)?);
            }
            let col = attrs.get_mut(&name).unwrap();
            let v = if add {
                binop(Op::Add, cell(col, i), v)?
            } else {
                v
            };
            set_cell(col, i, &v)?;
        }
        let mut point_alive = vec![true; t.npoints()];
        let mut prim_alive = vec![true; t.nprims()];
        for &p in &self.dead_points {
            if p < point_alive.len() {
                point_alive[p] = false;
            }
        }
        let mut orphan_candidates = Vec::new();
        for &(p, and_points) in &self.dead_prims {
            if p < prim_alive.len() {
                prim_alive[p] = false;
                if and_points {
                    orphan_candidates.extend(t.prim(p).iter().map(|&v| v as usize));
                }
            }
        }
        // A removed point leaves the primitives using it, as in Houdini: a
        // polygon left with fewer than three vertices, or a line with
        // fewer than two, goes too.
        if point_alive.iter().any(|a| !a) {
            let mut kept = Vec::with_capacity(t.verts.len());
            let mut offsets = vec![0u32];
            for p in 0..t.nprims() {
                let before = kept.len();
                kept.extend(
                    (t.offsets[p] as usize..t.offsets[p + 1] as usize)
                        .filter(|&v| point_alive[t.verts[v] as usize]),
                );
                if kept.len() - before < if t.line[p] { 2 } else { 3 } {
                    prim_alive[p] = false;
                }
                offsets.push(kept.len() as u32);
            }
            t.verts = kept.iter().map(|&v| t.verts[v]).collect();
            for col in t.va.values_mut() {
                *col = col.gather(&kept);
            }
            t.offsets = offsets;
        }
        if !orphan_candidates.is_empty() {
            let mut still_used = vec![false; t.npoints()];
            for p in (0..t.nprims()).filter(|&p| prim_alive[p]) {
                for &v in t.prim(p) {
                    still_used[v as usize] = true;
                }
            }
            for v in orphan_candidates {
                if !still_used[v] {
                    point_alive[v] = false;
                }
            }
        }
        let detail = std::mem::take(&mut t.da);
        let mut g = t.into_geometry(&point_alive, &prim_alive, old_points);
        g.detail = detail;
        Ok(g)
    }
}

struct Exec<'p, 'g> {
    prog: &'p Program,
    /// Input 0 (the component as it was) and the others.
    inputs: Vec<&'p View<'g>>,
    class: Class,
    n: usize,
    elem: usize,
    /// The elements this run covers: `base..base + len`. Buffers below
    /// hold those alone, so runs over parts can go in parallel.
    base: usize,
    len: usize,
    bound: Vec<Bound>,
    /// Each `@name`'s values as written in this run, and as it came in.
    abufs: Vec<Option<Column>>,
    asrc: &'p [Option<Arc<Column>>],
    out: Out,
    channels: &'p Channels,
    steps: u64,
    depth: usize,
    nest: usize,
}

impl<'p, 'g> Exec<'p, 'g> {
    fn view(&self) -> &'p View<'g> {
        self.inputs[0]
    }

    fn tick(&mut self, at: usize) -> Result<(), RtErr> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(RtErr {
                at,
                msg: format!(
                    "more than {MAX_STEPS} loop steps for one element: a loop that never ends?"
                ),
            });
        }
        Ok(())
    }

    fn block(
        &mut self,
        body: &[Stmt],
        frame: &mut Vec<Val>,
        tys: &[Option<Ty>],
    ) -> Result<Flow, RtErr> {
        for s in body {
            match self.stmt(s, frame, tys)? {
                Flow::Next => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Next)
    }

    fn stmt(&mut self, s: &Stmt, frame: &mut Vec<Val>, tys: &[Option<Ty>]) -> Result<Flow, RtErr> {
        match &s.s {
            S::Nop => {}
            S::Expr(e) => {
                self.eval(e, frame, tys)?;
            }
            S::Decl(list) => {
                for (slot, ty, init) in list {
                    let v = match init {
                        Some(e) => {
                            let v = self.eval(e, frame, tys)?;
                            cast(v, *ty).at(e.at)?
                        }
                        None => ty.default(),
                    };
                    frame[*slot] = v;
                }
            }
            S::Block(b) => return self.block(b, frame, tys),
            S::If(c, a, b) => {
                if self.eval(c, frame, tys)?.truthy() {
                    return self.stmt(a, frame, tys);
                } else if let Some(b) = b {
                    return self.stmt(b, frame, tys);
                }
            }
            S::While(c, body) => {
                while self.eval(c, frame, tys)?.truthy() {
                    self.tick(s.at)?;
                    match self.stmt(body, frame, tys)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                }
            }
            S::Do(body, c) => loop {
                self.tick(s.at)?;
                match self.stmt(body, frame, tys)? {
                    Flow::Break => break,
                    Flow::Return(v) => return Ok(Flow::Return(v)),
                    _ => {}
                }
                if !self.eval(c, frame, tys)?.truthy() {
                    break;
                }
            },
            S::For(init, c, step, body) => {
                for i in init {
                    self.stmt(i, frame, tys)?;
                }
                loop {
                    if let Some(c) = c
                        && !self.eval(c, frame, tys)?.truthy()
                    {
                        break;
                    }
                    self.tick(s.at)?;
                    match self.stmt(body, frame, tys)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                    if let Some(step) = step {
                        self.eval(step, frame, tys)?;
                    }
                }
            }
            S::Foreach(index, slot, ty, arr, body) => {
                let a = self.eval(arr, frame, tys)?;
                let items: Vec<Val> = match a {
                    Val::Arr(a) => a.iter().cloned().collect(),
                    Val::Vec(v) => vec![Val::Float(v.x), Val::Float(v.y), Val::Float(v.z)],
                    Val::Vec4(v) => v.iter().map(|c| Val::Float(*c)).collect(),
                    other => {
                        return Err(RtErr {
                            at: arr.at,
                            msg: format!("foreach goes through an array, not a {}", other.kind()),
                        })
                    }
                };
                for (k, item) in items.into_iter().enumerate() {
                    self.tick(s.at)?;
                    if let Some(i) = index {
                        frame[*i] = Val::Int(k as i32);
                    }
                    frame[*slot] = match ty {
                        Some(t) => cast(item, *t).at(arr.at)?,
                        None => item,
                    };
                    match self.stmt(body, frame, tys)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                }
            }
            S::Break => return Ok(Flow::Break),
            S::Continue => return Ok(Flow::Continue),
            S::Return(e) => {
                let v = match e {
                    Some(e) => Some(self.eval(e, frame, tys)?),
                    None => None,
                };
                return Ok(Flow::Return(v));
            }
        }
        Ok(Flow::Next)
    }

    fn eval(&mut self, x: &Expr, frame: &mut Vec<Val>, tys: &[Option<Ty>]) -> Result<Val, RtErr> {
        self.nest += 1;
        if self.nest > MAX_EVAL_DEPTH {
            return Err(RtErr {
                at: x.at,
                msg: format!("evaluation nested more than {MAX_EVAL_DEPTH} deep (recursion?)"),
            });
        }
        let v = self.eval_inner(x, frame, tys);
        self.nest -= 1;
        v
    }

    fn eval_inner(
        &mut self,
        x: &Expr,
        frame: &mut Vec<Val>,
        tys: &[Option<Ty>],
    ) -> Result<Val, RtErr> {
        let at = x.at;
        Ok(match &x.e {
            E::Lit(v) => v.clone(),
            E::Local(s) => frame[*s].clone(),
            E::Attr(k) => self.read_attr(*k).at(at)?,
            E::Builtin(b) => self.builtin(*b),
            E::Neg(a) => match self.eval(a, frame, tys)? {
                Val::Int(i) => Val::Int(i.wrapping_neg()),
                Val::Float(f) => Val::Float(-f),
                Val::Vec(v) => Val::Vec(-v),
                Val::Vec4(v) => Val::Vec4(v.map(|c| -c)),
                Val::Mat3(m) => Val::Mat3(m.map(|c| -c)),
                Val::Mat4(m) => Val::Mat4(m.map(|c| -c)),
                other => {
                    return Err(RtErr {
                        at,
                        msg: format!("cannot negate a {}", other.kind()),
                    })
                }
            },
            E::Not(a) => Val::Int(!self.eval(a, frame, tys)?.truthy() as i32),
            E::Bin(op, a, b) => {
                let a = self.eval(a, frame, tys)?;
                let b = self.eval(b, frame, tys)?;
                binop(*op, a, b).at(at)?
            }
            E::And(a, b) => Val::Int(
                (self.eval(a, frame, tys)?.truthy() && self.eval(b, frame, tys)?.truthy()) as i32,
            ),
            E::Or(a, b) => Val::Int(
                (self.eval(a, frame, tys)?.truthy() || self.eval(b, frame, tys)?.truthy()) as i32,
            ),
            E::Cond(c, a, b) => {
                if self.eval(c, frame, tys)?.truthy() {
                    self.eval(a, frame, tys)?
                } else {
                    self.eval(b, frame, tys)?
                }
            }
            E::Index(a, i) => {
                let a = self.eval(a, frame, tys)?;
                let i = self.eval(i, frame, tys)?.int().at(at)?;
                index(&a, i).at(at)?
            }
            E::Comp(a, c) => {
                let a = self.eval(a, frame, tys)?;
                component(&a, *c).at(at)?
            }
            E::List(items) => {
                let vals = items
                    .iter()
                    .map(|e| self.eval(e, frame, tys))
                    .collect::<Result<Vec<_>, _>>()?;
                list(vals).at(at)?
            }
            E::Assign(place, op, rhs) => {
                let r = self.eval(rhs, frame, tys)?;
                self.store(place, *op, r, frame, tys, at)?
            }
            E::Step(place, step, post) => {
                let old = self.load(place, frame, tys, at)?;
                let new = self.store(place, Some(Op::Add), Val::Int(*step), frame, tys, at)?;
                if *post {
                    old
                } else {
                    new
                }
            }
            E::Call(name, args) => {
                // Up to four arguments on the stack: a call allocates
                // nothing.
                if args.len() <= 4 {
                    let mut buf: [Val; 4] = std::array::from_fn(|_| Val::Int(0));
                    for (slot, e) in buf.iter_mut().zip(args) {
                        *slot = self.eval(e, frame, tys)?;
                    }
                    self.call(name, &buf[..args.len()]).at(at)?
                } else {
                    let vals = args
                        .iter()
                        .map(|e| self.eval(e, frame, tys))
                        .collect::<Result<Vec<_>, _>>()?;
                    self.call(name, &vals).at(at)?
                }
            }
            E::Mutate(name, place, args) => {
                let vals = args
                    .iter()
                    .map(|e| self.eval(e, frame, tys))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut arr = self.load(place, frame, tys, at)?;
                let out = mutate(name, &mut arr, vals).at(at)?;
                self.store(place, None, arr, frame, tys, at)?;
                out
            }
            E::CallOut(name, args, places) => {
                let vals = args
                    .iter()
                    .map(|e| self.eval(e, frame, tys))
                    .collect::<Result<Vec<_>, _>>()?;
                let (v, outs) = self.call_out(name, vals).at(at)?;
                for (place, out) in places.iter().zip(outs) {
                    self.store(place, None, out, frame, tys, at)?;
                }
                v
            }
            E::User(k, args, places) => {
                let prog = self.prog;
                let f = &prog.funcs[*k];
                let vals = args
                    .iter()
                    .map(|e| self.eval(e, frame, tys))
                    .collect::<Result<Vec<_>, _>>()?;
                self.depth += 1;
                if self.depth > MAX_CALL_DEPTH {
                    return Err(RtErr {
                        at,
                        msg: format!("functions called more than {MAX_CALL_DEPTH} deep"),
                    });
                }
                self.tick(at)?;
                let mut inner: Vec<Val> = f
                    .slot_ty
                    .iter()
                    .map(|t| t.map(|t| t.default()).unwrap_or(Val::Float(0.0)))
                    .collect();
                for ((slot, ty), v) in f.params.iter().zip(vals) {
                    inner[*slot] = match ty {
                        Some(t) => cast(v, *t).at(at)?,
                        None => v,
                    };
                }
                let flow = self.block(&f.body, &mut inner, &f.slot_ty)?;
                self.depth -= 1;
                // Parameters the body wrote go back, as VEX passes by
                // reference.
                for ((slot, _), place) in f.params.iter().zip(places) {
                    if let Some(place) = place {
                        self.store(place, None, inner[*slot].clone(), frame, tys, at)?;
                    }
                }
                match (flow, f.ret) {
                    (Flow::Return(Some(v)), Some(t)) => cast(v, t).at(at)?,
                    (_, Some(t)) => {
                        return Err(RtErr {
                            at,
                            msg: format!("{} ended without returning a {}", f.name, t.name()),
                        });
                    }
                    (_, None) => Val::Int(0),
                }
            }
        })
    }

    fn builtin(&self, b: Bi) -> Val {
        match b {
            Bi::P => Val::Vec(self.own_position()),
            Bi::N => Val::Vec(self.view().normal(self.class, self.elem)),
            Bi::Comp(normal, c) => {
                let v = if normal {
                    self.view().normal(self.class, self.elem)
                } else {
                    self.own_position()
                };
                Val::Float([v.x, v.y, v.z][c])
            }
            Bi::Elem => Val::Int(self.elem as i32),
            Bi::Id => match self.view().column("id", self.class) {
                Some(c) => cell(&c, self.elem),
                None => Val::Int(self.elem as i32),
            },
        }
    }

    fn own_position(&self) -> Vector3 {
        if self.class == Class::Detail {
            return Vector3::ZERO;
        }
        match (&self.out.pos, self.class) {
            (Some(p), Class::Point) => p[self.elem - self.base],
            _ => self.view().position(self.class, self.elem),
        }
    }

    fn read_attr(&self, k: usize) -> Result<Val, String> {
        let v = self.view();
        let e = self.elem;
        let t = &v.t;
        Ok(match &self.bound[k] {
            Bound::P => Val::Vec(self.own_position()),
            Bound::Transform => {
                let mut m = match &self.out.xforms {
                    Some(x) => x[e - self.base],
                    None => t
                        .inst
                        .as_ref()
                        .map(|i| i.transforms[e].elements)
                        .unwrap_or(IDENTITY4),
                };
                let p = self.own_position();
                m[12..15].copy_from_slice(&[p.x, p.y, p.z]);
                Val::Mat4(m)
            }
            Bound::N => Val::Vec(v.normal(self.class, e)),
            Bound::Num(c) => Val::Int(match c {
                Count::PtNum => match self.class {
                    Class::Point => e as i32,
                    Class::Vertex => v.vertex_point(e) as i32,
                    _ => -1,
                },
                Count::PrimNum => match self.class {
                    Class::Prim => e as i32,
                    Class::Vertex => v.vertex_prim()[e] as i32,
                    _ => -1,
                },
                Count::VtxNum => match self.class {
                    Class::Vertex => e as i32,
                    _ => -1,
                },
                Count::ElemNum => e as i32,
                Count::NumPt => t.npoints() as i32,
                Count::NumPrim => t.nprims() as i32,
                Count::NumVtx => t.verts.len() as i32,
                Count::NumElem => self.n as i32,
            }),
            Bound::Channel(name, default) => match self.channels.values.get(*name) {
                Some(v) => Val::Float(v.as_float()),
                None => Val::Float(*default),
            },
            Bound::Named { name, ty, group } => {
                let raw = match &self.abufs[k] {
                    Some(c) => Some(cell(c, e - self.base)),
                    None => self.asrc[k].as_ref().map(|c| cell(c, e)),
                };
                let v = match (raw, ty) {
                    (Some(r), Some(t)) => cast(r, *t)?,
                    (Some(r), None) => r,
                    (None, _) if name == "normal" && !group && self.class != Class::Detail => {
                        Val::Vec(v.normal(self.class, e))
                    }
                    (None, Some(t)) => t.default(),
                    (None, None) => Val::Float(0.0),
                };
                v.clone_group(*group)
            }
        })
    }

    fn write_attr(&mut self, k: usize, v: Val) -> Result<Val, String> {
        let e = self.elem;
        let (b, l) = (self.base, self.len);
        match self.bound[k] {
            Bound::P => {
                let p = v.vector()?;
                let view = self.view();
                let pos = self
                    .out
                    .pos
                    .get_or_insert_with(|| view.t.pos[b..b + l].to_vec());
                pos[e - b] = p;
                Ok(Val::Vec(p))
            }
            Bound::Transform => {
                let Val::Mat4(m) = cast(v, Ty::of(Base::Matrix4))? else {
                    unreachable!()
                };
                let view = self.view();
                let xf = self.out.xforms.get_or_insert_with(|| {
                    view.t
                        .inst
                        .as_ref()
                        .map(|i| i.transforms[b..b + l].iter().map(|t| t.elements).collect())
                        .unwrap_or_default()
                });
                xf[e - b] = m;
                let pos = self
                    .out
                    .pos
                    .get_or_insert_with(|| view.t.pos[b..b + l].to_vec());
                pos[e - b] = Vector3::new(m[12], m[13], m[14]);
                Ok(Val::Mat4(m))
            }
            Bound::N => unreachable!("@N written binds as normal"),
            Bound::Num(_) | Bound::Channel(..) => Err("this attribute cannot be written".into()),
            Bound::Named { group, .. } => {
                if self.abufs[k].is_none() {
                    self.start_buffer(k, &v)?;
                }
                let col = self.abufs[k].as_mut().unwrap();
                set_cell(col, e - b, &v)?;
                Ok(cell(col, e - b).clone_group(group))
            }
        }
    }

    /// The first write to `@name` in this run: its values for the run's
    /// elements as they came in, as the type it is (or the type of `v`).
    fn start_buffer(&mut self, k: usize, v: &Val) -> Result<(), String> {
        let Bound::Named { name, ty, group } = &self.bound[k] else {
            unreachable!()
        };
        let group = *group;
        let ty = ty.unwrap_or_else(|| v.ty());
        datum_kind(ty).map_err(|m| format!("@{name}: {m}"))?;
        let view = self.view();
        let (b, l) = (self.base, self.len);
        let col = match &self.asrc[k] {
            Some(c) => convert_column(&c.gather(&(b..b + l).collect::<Vec<_>>()), ty, group)?,
            // Normals start as the computed ones.
            None if name == "normal"
                && !group
                && self.class != Class::Detail
                && view.normals(self.class).len() == view.len(self.class) =>
            {
                convert_column(
                    &Column::Vector(view.normals(self.class)[b..b + l].to_vec().into()),
                    ty,
                    false,
                )?
            }
            None => new_column(ty, group, l)?,
        };
        if let Bound::Named {
            ty: slot @ None, ..
        } = &mut self.bound[k]
        {
            *slot = Some(ty);
        }
        self.abufs[k] = Some(col);
        Ok(())
    }

    /// The whole value a place starts from.
    fn load(
        &mut self,
        p: &Place,
        frame: &mut Vec<Val>,
        tys: &[Option<Ty>],
        at: usize,
    ) -> Result<Val, RtErr> {
        let root = match p.root {
            Root::Local(s) => frame[s].clone(),
            Root::Attr(k) => self.read_attr(k).at(at)?,
        };
        let mut v = root;
        for sel in &p.path {
            v = match sel {
                Sel::Comp(c) => component(&v, *c).at(at)?,
                Sel::Index(i) => {
                    let i = self.eval(i, frame, tys)?.int().at(at)?;
                    index(&v, i).at(at)?
                }
            };
        }
        Ok(v)
    }

    /// Stores `r` (or the old value `op` `r`) into a place; gives what was
    /// stored.
    fn store(
        &mut self,
        p: &Place,
        op: Option<Op>,
        r: Val,
        frame: &mut Vec<Val>,
        tys: &[Option<Ty>],
        at: usize,
    ) -> Result<Val, RtErr> {
        let mut sels = Vec::with_capacity(p.path.len());
        for s in &p.path {
            sels.push(match s {
                Sel::Comp(c) => *c as i32,
                Sel::Index(i) => self.eval(i, frame, tys)?.int().at(at)?,
            });
        }
        let mut root = match p.root {
            Root::Local(s) => frame[s].clone(),
            Root::Attr(k) => self.read_attr(k).at(at)?,
        };
        let new = match op {
            None => r,
            Some(op) => {
                let mut old = root.clone();
                for &s in &sels {
                    old = index(&old, s).at(at)?;
                }
                binop(op, old, r).at(at)?
            }
        };
        let stored = set_path(&mut root, &sels, new).at(at)?;
        match p.root {
            Root::Local(s) => {
                frame[s] = match tys[s] {
                    Some(t) => cast(root, t).at(at)?,
                    None => root,
                };
                Ok(if sels.is_empty() {
                    frame[s].clone()
                } else {
                    stored
                })
            }
            Root::Attr(k) => {
                let written = self.write_attr(k, root).at(at)?;
                Ok(if sels.is_empty() { written } else { stored })
            }
        }
    }

    fn input(&self, v: &Val) -> Result<&'p View<'g>, String> {
        let i = match v {
            Val::Int(i) => *i,
            Val::Float(f) => *f as i32,
            Val::Str(s) => s
                .strip_prefix("opinput:")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| format!("no input {s:?}"))?,
            other => return Err(format!("an input is a number, not a {}", other.kind())),
        };
        if i < 0 || i as usize >= self.inputs.len() {
            return Err(format!("input {i} is not connected"));
        }
        Ok(self.inputs[i as usize])
    }

    /// Built-ins that also give values through arguments.
    fn call_out(&mut self, name: &str, a: Vec<Val>) -> Result<(Val, Vec<Val>), String> {
        match name {
            "xyzdist" => {
                let v = self.input(&a[0])?;
                Ok(match v.closest(a[1].vector()?) {
                    Some((d, p, uv)) => (Val::Float(d), vec![Val::Int(p), Val::Vec(uv)]),
                    None => (
                        Val::Float(-1.0),
                        vec![Val::Int(-1), Val::Vec(Vector3::ZERO)],
                    ),
                })
            }
            other => Err(format!("{other} gives nothing through its arguments")),
        }
    }

    fn writable(&self, v: &Val) -> Result<(), String> {
        match v {
            Val::Int(0) => Ok(()),
            Val::Float(f) if *f == 0.0 => Ok(()),
            Val::Str(s) if &**s == "geoself" || &**s == "opinput:0" => Ok(()),
            _ => Err("only geometry 0 (the wrangle's own) can be changed".into()),
        }
    }

    fn call(&mut self, name: &str, a: &[Val]) -> Result<Val, String> {
        let view = self.view();
        let int = |k: usize| a[k].int();
        Ok(match name {
            "ch" | "chf" => Val::Float(
                self.channels
                    .values
                    .get(&*a[0].string()?)
                    .map(|v| v.as_float())
                    .unwrap_or(0.0),
            ),
            "chi" => Val::Int(
                self.channels
                    .values
                    .get(&*a[0].string()?)
                    .map(|v| v.as_int())
                    .unwrap_or(0),
            ),
            "chv" => Val::Vec(
                self.channels
                    .values
                    .get(&*a[0].string()?)
                    .map(|v| v.as_vector())
                    .unwrap_or(Vector3::ZERO),
            ),
            "chp" => Val::Vec4(
                self.channels
                    .values
                    .get(&*a[0].string()?)
                    .map(|v| v.as_color())
                    .unwrap_or([0.0; 4]),
            ),
            "chs" => Val::Str(Arc::from(
                self.channels
                    .strings
                    .get(&*a[0].string()?)
                    .map(|s| s.as_str())
                    .unwrap_or(""),
            )),
            "error" => {
                let msg = if a.len() == 1 {
                    a[0].string()?.to_string()
                } else {
                    sprintf(&a[0].string()?, &a[1..])?
                };
                return Err(msg);
            }
            "npoints" => Val::Int(self.input(&a[0])?.t.npoints() as i32),
            "nprimitives" | "nprims" => Val::Int(self.input(&a[0])?.t.nprims() as i32),
            "nvertices" => Val::Int(self.input(&a[0])?.t.verts.len() as i32),
            "point" | "prim" | "vertex" => {
                let v = self.input(&a[0])?;
                let class = match name {
                    "point" => Class::Point,
                    "prim" => Class::Prim,
                    _ => Class::Vertex,
                };
                let attr = a[1].string()?;
                let i = int(2)?;
                let found = if i < 0 {
                    None
                } else {
                    v.read(&attr, class, i as usize)
                };
                found.unwrap_or_else(|| {
                    known_type(&attr)
                        .map(|t| t.default())
                        .unwrap_or(Val::Float(0.0))
                })
            }
            "primpoints" => {
                let v = self.input(&a[0])?;
                let p = int(1)?;
                ints(if p >= 0 && (p as usize) < v.t.nprims() {
                    v.t.prim(p as usize).iter().map(|&x| x as i32).collect()
                } else {
                    Vec::new()
                })
            }
            "primvertexcount" => {
                let v = self.input(&a[0])?;
                let p = int(1)?;
                Val::Int(if p >= 0 && (p as usize) < v.t.nprims() {
                    v.t.prim(p as usize).len() as i32
                } else {
                    0
                })
            }
            "pointprims" => {
                let v = self.input(&a[0])?;
                let p = int(1)?;
                ints(if p >= 0 && (p as usize) < v.t.npoints() {
                    v.point_prims()[p as usize]
                        .iter()
                        .map(|&x| x as i32)
                        .collect()
                } else {
                    Vec::new()
                })
            }
            "neighbours" | "neighbourcount" => {
                let v = self.input(&a[0])?;
                let p = int(1)?;
                let list = if p >= 0 && (p as usize) < v.t.npoints() {
                    v.neighbours(p as usize)
                } else {
                    Vec::new()
                };
                if name == "neighbourcount" {
                    Val::Int(list.len() as i32)
                } else {
                    ints(list)
                }
            }
            "nearpoint" => {
                let v = self.input(&a[0])?;
                let r = if a.len() > 2 {
                    a[2].float()?
                } else {
                    f32::INFINITY
                };
                Val::Int(v.near(a[1].vector()?, r, 1).first().copied().unwrap_or(-1))
            }
            "nearpoints" => {
                let v = self.input(&a[0])?;
                let max = if a.len() > 3 {
                    int(3)?.max(0) as usize
                } else {
                    usize::MAX
                };
                ints(v.near(a[1].vector()?, a[2].float()?, max))
            }
            "pcfind" => {
                let v = self.input(&a[0])?;
                if &*a[1].string()? != "P" {
                    return Err("pcfind searches by \"P\" only".into());
                }
                ints(v.near(a[2].vector()?, a[3].float()?, int(4)?.max(0) as usize))
            }
            "inpointgroup" | "inprimgroup" => {
                let v = self.input(&a[0])?;
                let class = if name == "inpointgroup" {
                    Class::Point
                } else {
                    Class::Prim
                };
                let g = a[1].string()?;
                let i = int(2)?;
                let hit = i >= 0
                    && v.column(&g, class)
                        .is_some_and(|c| (i as usize) < c.len() && c.get(i as usize).as_bool());
                Val::Int(hit as i32)
            }
            "primuv" => {
                let v = self.input(&a[0])?;
                let attr = a[1].string()?;
                let p = int(2)?;
                if p < 0 {
                    return Ok(known_type(&attr)
                        .map(|t| t.default())
                        .unwrap_or(Val::Float(0.0)));
                }
                v.at_uv(&attr, p as usize, a[3].vector()?)
                    .unwrap_or_else(|| {
                        known_type(&attr)
                            .map(|t| t.default())
                            .unwrap_or(Val::Float(0.0))
                    })
            }
            "xyzdist" => self.call_out("xyzdist", a.to_vec())?.0,
            "addpoint" => {
                self.writable(&a[0])?;
                let n = view.t.npoints() + self.out.new_points.len();
                match &a[1] {
                    Val::Int(from) => {
                        let from = *from;
                        let p = if from >= 0 && (from as usize) < view.t.npoints() {
                            view.t.pos[from as usize]
                        } else {
                            return Ok(Val::Int(-1));
                        };
                        self.out.new_points.push((p, Some(from as usize)));
                    }
                    other => self.out.new_points.push((other.vector()?, None)),
                }
                Val::Int(n as i32)
            }
            "addprim" => {
                self.writable(&a[0])?;
                let line = match &*a[1].string()? {
                    "poly" => false,
                    "polyline" => true,
                    other => {
                        return Err(format!(
                            "addprim makes \"poly\" or \"polyline\", not {other:?}"
                        ))
                    }
                };
                let total = view.t.npoints() + self.out.new_points.len();
                let mut pts = Vec::new();
                for v in &a[2..] {
                    match v {
                        Val::Int(_) | Val::Float(_) => pts.push(v.int()?),
                        list => {
                            for p in items(list)? {
                                pts.push(p.int()?);
                            }
                        }
                    }
                }
                if let Some(bad) = pts.iter().find(|&&p| p < 0 || p as usize >= total) {
                    return Err(format!("addprim: there is no point {bad}"));
                }
                let n = view.t.nprims() + self.out.new_prims.len();
                self.out
                    .new_prims
                    .push((line, pts.into_iter().map(|p| p as u32).collect()));
                Val::Int(n as i32)
            }
            "addvertex" => {
                self.writable(&a[0])?;
                let p = int(1)?;
                let base = view.t.nprims();
                let total = view.t.npoints() + self.out.new_points.len();
                let pt = int(2)?;
                if pt < 0 || pt as usize >= total {
                    return Err(format!("addvertex: there is no point {pt}"));
                }
                if p < base as i32 || p as usize >= base + self.out.new_prims.len() {
                    return Err(format!(
                        "addvertex adds to primitives this wrangle made, not {p}"
                    ));
                }
                self.out.new_prims[p as usize - base].1.push(pt as u32);
                Val::Int(
                    (view.t.verts.len()
                        + self.out.new_prims.iter().map(|p| p.1.len()).sum::<usize>())
                        as i32
                        - 1,
                )
            }
            "removepoint" => {
                self.writable(&a[0])?;
                self.out.dead_points.push(int(1)?.max(0) as usize);
                Val::Int(0)
            }
            "removeprim" => {
                self.writable(&a[0])?;
                self.out
                    .dead_prims
                    .push((int(1)?.max(0) as usize, a[2].truthy()));
                Val::Int(0)
            }
            "detail" => {
                let v = self.input(&a[0])?;
                let attr = a[1].string()?;
                v.read(&attr, Class::Detail, 0).unwrap_or(Val::Float(0.0))
            }
            "haspointattrib" | "hasprimattrib" | "hasvertexattrib" | "hasdetailattrib" => {
                let v = self.input(&a[0])?;
                let class = match name {
                    "haspointattrib" => Class::Point,
                    "hasprimattrib" => Class::Prim,
                    "hasvertexattrib" => Class::Vertex,
                    _ => Class::Detail,
                };
                let attr = a[1].string()?;
                let found = if class == Class::Detail {
                    v.t.da.contains_key(&*attr)
                } else {
                    let (tname, _) = threers_name(&attr);
                    tname == "P" || v.t.attrs(class).contains_key(tname)
                };
                Val::Int(found as i32)
            }
            "setdetailattrib" => {
                self.writable(&a[0])?;
                let add = match a.get(3) {
                    None => false,
                    Some(m) => match &*m.string()? {
                        "set" => false,
                        "add" => true,
                        other => return Err(format!("mode {other:?}: use \"set\" or \"add\"")),
                    },
                };
                self.out.sets.push((
                    Class::Detail,
                    a[1].string()?.to_string(),
                    false,
                    0,
                    a[2].clone(),
                    add,
                ));
                Val::Int(0)
            }
            "setpointattrib" | "setprimattrib" | "setpointgroup" | "setprimgroup" => {
                self.writable(&a[0])?;
                let class = if name.starts_with("setpoint") {
                    Class::Point
                } else {
                    Class::Prim
                };
                let group = name.ends_with("group");
                let attr = a[1].string()?;
                let (tname, is_group) = threers_name(&attr);
                let group = group || is_group;
                let i = int(2)?;
                let add = match a.get(4) {
                    None => false,
                    Some(m) => match &*m.string()? {
                        "set" => false,
                        "add" => true,
                        other => return Err(format!("mode {other:?}: use \"set\" or \"add\"")),
                    },
                };
                if i >= 0 {
                    self.out.sets.push((
                        class,
                        tname.to_string(),
                        group,
                        i as usize,
                        a[3].clone(),
                        add,
                    ));
                }
                Val::Int(i)
            }
            _ => pure(name, a)?,
        })
    }
}

trait CloneGroup {
    fn clone_group(self, group: bool) -> Val;
}

impl CloneGroup for Val {
    /// A group reads as 0 or 1.
    fn clone_group(self, group: bool) -> Val {
        if group {
            Val::Int(self.truthy() as i32)
        } else {
            self
        }
    }
}

/// An array's items; a vector's or vector4's components, since `{3, 1,
/// 2}` reads as a vector.
fn items(v: &Val) -> Result<Vec<Val>, String> {
    Ok(match v {
        Val::Arr(a) => a.iter().cloned().collect(),
        Val::Vec(p) => vec![Val::Float(p.x), Val::Float(p.y), Val::Float(p.z)],
        Val::Vec4(p) => p.iter().map(|c| Val::Float(*c)).collect(),
        other => return Err(format!("expected an array, not a {}", other.kind())),
    })
}

fn ints(v: Vec<i32>) -> Val {
    Val::Arr(Arc::new(v.into_iter().map(Val::Int).collect()))
}

fn component(v: &Val, c: usize) -> Result<Val, String> {
    match v {
        Val::Vec(_) | Val::Vec4(_) => index(v, c as i32),
        other => Err(format!(
            "a {} has no .{}",
            other.kind(),
            ["x", "y", "z", "w"][c]
        )),
    }
}

/// Element `i` of an array (from the end if negative; past the end a
/// zero), vector or string.
fn index(v: &Val, i: i32) -> Result<Val, String> {
    Ok(match v {
        Val::Vec(v) => Val::Float(match i {
            0 => v.x,
            1 => v.y,
            2 => v.z,
            _ => return Err(format!("a vector has no component {i}")),
        }),
        Val::Vec4(v) => Val::Float(
            *v.get(i as usize)
                .filter(|_| i >= 0)
                .ok_or_else(|| format!("a vector4 has no component {i}"))?,
        ),
        Val::Arr(a) => {
            let k = if i < 0 {
                a.len() as i64 + i as i64
            } else {
                i as i64
            };
            match a.get(k as usize).filter(|_| k >= 0) {
                Some(x) => x.clone(),
                None => a
                    .first()
                    .map(|x| x.ty().default())
                    .unwrap_or(Val::Float(0.0)),
            }
        }
        Val::Str(s) => Val::Str(Arc::from(
            s.chars()
                .nth(i.max(0) as usize)
                .map(|c| c.to_string())
                .unwrap_or_default()
                .as_str(),
        )),
        other => return Err(format!("a {} cannot be indexed", other.kind())),
    })
}

/// Sets `root`'s element at the path `sels` to `v`; gives what was set.
fn set_path(root: &mut Val, sels: &[i32], v: Val) -> Result<Val, String> {
    let Some((&first, rest)) = sels.split_first() else {
        *root = v.clone();
        return Ok(v);
    };
    match root {
        Val::Vec(vec) => {
            if !rest.is_empty() {
                return Err("a vector's component has no components".into());
            }
            let f = v.float()?;
            match first {
                0 => vec.x = f,
                1 => vec.y = f,
                2 => vec.z = f,
                _ => return Err(format!("a vector has no component {first}")),
            }
            Ok(Val::Float(f))
        }
        Val::Vec4(vec) => {
            if !rest.is_empty() || !(0..4).contains(&first) {
                return Err(format!("a vector4 has no component {first}"));
            }
            let f = v.float()?;
            vec[first as usize] = f;
            Ok(Val::Float(f))
        }
        Val::Arr(a) => {
            let items = Arc::make_mut(a);
            let k = if first < 0 {
                items.len() as i64 + first as i64
            } else {
                first as i64
            };
            if k < 0 {
                return Err(format!("index {first} is before the array's start"));
            }
            let k = k as usize;
            if k >= items.len() {
                if k >= MAX_LEN {
                    return Err(format!(
                        "index {k} is past the longest array allowed ({MAX_LEN})"
                    ));
                }
                let fill = items
                    .first()
                    .map(|x| x.ty().default())
                    .unwrap_or_else(|| v.ty().default());
                items.resize(k + 1, fill);
            }
            let elem_ty = items
                .iter()
                .enumerate()
                .find(|(j, _)| *j != k)
                .map(|(_, x)| x.ty());
            let v = match elem_ty {
                Some(t) if rest.is_empty() => cast(v, t)?,
                _ => v,
            };
            set_path(&mut items[k], rest, v)
        }
        other => Err(format!("a {} cannot be indexed", other.kind())),
    }
}

/// `{a, b, c}`: a vector of three numbers, a vector4 of four, else an
/// array.
fn list(vals: Vec<Val>) -> Result<Val, String> {
    let numbers = vals
        .iter()
        .all(|v| matches!(v, Val::Int(_) | Val::Float(_)));
    Ok(match (numbers, vals.len()) {
        (true, 3) => Val::Vec(Vector3::new(
            vals[0].float()?,
            vals[1].float()?,
            vals[2].float()?,
        )),
        (true, 4) => Val::Vec4([
            vals[0].float()?,
            vals[1].float()?,
            vals[2].float()?,
            vals[3].float()?,
        ]),
        _ => {
            let ty = vals
                .iter()
                .find(|v| matches!(v, Val::Float(_)))
                .or(vals.first())
                .map(|v| v.ty());
            match ty {
                Some(t) => Val::Arr(Arc::new(
                    vals.into_iter()
                        .map(|v| cast(v, t))
                        .collect::<Result<_, _>>()?,
                )),
                None => Val::Arr(Arc::new(Vec::new())),
            }
        }
    })
}

fn binop(op: Op, a: Val, b: Val) -> Result<Val, String> {
    use Val::*;
    let cmp = |o: std::cmp::Ordering| -> Val {
        use std::cmp::Ordering::*;
        Int(match op {
            Op::Eq => o == Equal,
            Op::Ne => o != Equal,
            Op::Lt => o == Less,
            Op::Le => o != Greater,
            Op::Gt => o == Greater,
            _ => o != Less,
        } as i32)
    };
    let is_cmp = matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge);
    if let Some(r) = matrix_op(op, &a, &b) {
        return r;
    }
    Ok(match (&a, &b) {
        (Int(x), Int(y)) => {
            let (x, y) = (*x, *y);
            match op {
                Op::Add => Int(x.wrapping_add(y)),
                Op::Sub => Int(x.wrapping_sub(y)),
                Op::Mul => Int(x.wrapping_mul(y)),
                Op::Div => Int(if y == 0 { 0 } else { x.wrapping_div(y) }),
                Op::Mod => Int(if y == 0 { 0 } else { x.wrapping_rem(y) }),
                Op::Pow => Float((x as f32).powf(y as f32)),
                _ => cmp(x.cmp(&y)),
            }
        }
        (Int(_) | Float(_), Int(_) | Float(_)) => {
            let (x, y) = (a.float()?, b.float()?);
            if is_cmp {
                return Ok(cmp(x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Less)));
            }
            Float(scalar(op, x, y))
        }
        (Str(x), Str(y)) => match op {
            Op::Add if x.len() + y.len() > MAX_LEN => {
                return Err(format!(
                    "a string longer than the longest allowed ({MAX_LEN})"
                ))
            }
            Op::Add => Str(Arc::from(format!("{x}{y}").as_str())),
            _ if is_cmp => cmp(x.cmp(y)),
            _ => return Err("strings only add and compare".into()),
        },
        (Vec(_) | Int(_) | Float(_), Vec(_) | Int(_) | Float(_)) => {
            let (x, y) = (a.vector()?, b.vector()?);
            if is_cmp {
                return match op {
                    Op::Eq => Ok(Int((x == y) as i32)),
                    Op::Ne => Ok(Int((x != y) as i32)),
                    _ => Err("vectors do not compare by size: compare their lengths".into()),
                };
            }
            Vec(Vector3::new(
                scalar(op, x.x, y.x),
                scalar(op, x.y, y.y),
                scalar(op, x.z, y.z),
            ))
        }
        (Vec4(_) | Int(_) | Float(_), Vec4(_) | Int(_) | Float(_)) => {
            let (x, y) = (a.vec4()?, b.vec4()?);
            if is_cmp {
                return match op {
                    Op::Eq => Ok(Int((x == y) as i32)),
                    Op::Ne => Ok(Int((x != y) as i32)),
                    _ => Err("vector4s do not compare by size".into()),
                };
            }
            Vec4([0, 1, 2, 3].map(|k| scalar(op, x[k], y[k])))
        }
        (Arr(x), Arr(y)) if matches!(op, Op::Eq | Op::Ne) => {
            Int(((x == y) == (op == Op::Eq)) as i32)
        }
        _ => {
            return Err(format!(
                "cannot {} a {} and a {}",
                op_name(op),
                a.kind(),
                b.kind()
            ))
        }
    })
}

/// Matrices: `v * m` (row vectors, as VEX), `a * b` (a then b), sums,
/// scaling and equality. `None` if neither side is a matrix.
fn matrix_op(op: Op, a: &Val, b: &Val) -> Option<Result<Val, String>> {
    use Val::*;
    let (n, x, y): (usize, std::vec::Vec<f32>, Option<std::vec::Vec<f32>>) = match (a, b) {
        (Mat3(x), Mat3(y)) => (3, x.to_vec(), Some(y.to_vec())),
        (Mat4(x), Mat4(y)) => (4, x.to_vec(), Some(y.to_vec())),
        (Mat3(x), Int(_) | Float(_)) | (Int(_) | Float(_), Mat3(x)) => (3, x.to_vec(), None),
        (Mat4(x), Int(_) | Float(_)) | (Int(_) | Float(_), Mat4(x)) => (4, x.to_vec(), None),
        (Vec(v), Mat3(m)) if op == Op::Mul => {
            let r = |j: usize| v.x * m[j] + v.y * m[3 + j] + v.z * m[6 + j];
            return Some(Ok(Vec(Vector3::new(r(0), r(1), r(2)))));
        }
        (Vec(v), Mat4(m)) if op == Op::Mul => {
            let r = |j: usize| v.x * m[j] + v.y * m[4 + j] + v.z * m[8 + j] + m[12 + j];
            return Some(Ok(Vec(Vector3::new(r(0), r(1), r(2)))));
        }
        (Vec4(v), Mat4(m)) if op == Op::Mul => {
            let r = |j: usize| v[0] * m[j] + v[1] * m[4 + j] + v[2] * m[8 + j] + v[3] * m[12 + j];
            return Some(Ok(Vec4([r(0), r(1), r(2), r(3)])));
        }
        (Mat3(_) | Mat4(_), _) | (_, Mat3(_) | Mat4(_)) => {
            return Some(Err(format!(
                "cannot {} a {} and a {}",
                op_name(op),
                a.kind(),
                b.kind()
            )));
        }
        _ => return None,
    };
    let wrap = |v: std::vec::Vec<f32>| {
        if n == 3 {
            Mat3(v.try_into().unwrap())
        } else {
            Mat4(v.try_into().unwrap())
        }
    };
    Some(match (op, y) {
        (Op::Mul, Some(y)) => Ok(wrap(mat_mul(&x, &y, n))),
        (Op::Add, Some(y)) => Ok(wrap(x.iter().zip(&y).map(|(p, q)| p + q).collect())),
        (Op::Sub, Some(y)) => Ok(wrap(x.iter().zip(&y).map(|(p, q)| p - q).collect())),
        (Op::Eq, Some(y)) => Ok(Int((x == y) as i32)),
        (Op::Ne, Some(y)) => Ok(Int((x != y) as i32)),
        (Op::Mul | Op::Div, None) => {
            let k = if matches!(a, Int(_) | Float(_)) {
                a.float()
            } else {
                b.float()
            };
            let k = match k {
                Ok(k) => k,
                Err(e) => return Some(Err(e)),
            };
            if op == Op::Div && matches!(a, Int(_) | Float(_)) {
                return Some(Err("cannot divide by a matrix: invert it".into()));
            }
            let k = if op == Op::Div {
                if k == 0.0 {
                    0.0
                } else {
                    1.0 / k
                }
            } else {
                k
            };
            Ok(wrap(x.iter().map(|c| c * k).collect()))
        }
        _ => Err(format!(
            "cannot {} a {} and a {}",
            op_name(op),
            a.kind(),
            b.kind()
        )),
    })
}

fn mat_mul(a: &[f32], b: &[f32], n: usize) -> Vec<f32> {
    let mut out = vec![0.0; n * n];
    for r in 0..n {
        for c in 0..n {
            out[r * n + c] = (0..n).map(|k| a[r * n + k] * b[k * n + c]).sum();
        }
    }
    out
}

/// The inverse by Gauss–Jordan elimination; `None` if singular.
fn mat_invert(m: &[f32], n: usize) -> Option<Vec<f32>> {
    let mut a: Vec<f64> = m.iter().map(|&x| x as f64).collect();
    let mut inv: Vec<f64> = (0..n * n)
        .map(|i| if i % (n + 1) == 0 { 1.0 } else { 0.0 })
        .collect();
    for col in 0..n {
        let pivot =
            (col..n).max_by(|&p, &q| a[p * n + col].abs().total_cmp(&a[q * n + col].abs()))?;
        if a[pivot * n + col].abs() < 1e-12 {
            return None;
        }
        for k in 0..n {
            a.swap(col * n + k, pivot * n + k);
            inv.swap(col * n + k, pivot * n + k);
        }
        let d = a[col * n + col];
        for k in 0..n {
            a[col * n + k] /= d;
            inv[col * n + k] /= d;
        }
        for r in 0..n {
            if r != col {
                let f = a[r * n + col];
                for k in 0..n {
                    a[r * n + k] -= f * a[col * n + k];
                    inv[r * n + k] -= f * inv[col * n + k];
                }
            }
        }
    }
    Some(inv.into_iter().map(|x| x as f32).collect())
}

fn mat_det(m: &[f32], n: usize) -> f32 {
    if n == 3 {
        return m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
            + m[2] * (m[3] * m[7] - m[4] * m[6]);
    }
    // Expansion along the first row into 3 × 3 minors.
    (0..4)
        .map(|c| {
            let minor: Vec<f32> = (1..4)
                .flat_map(|r| (0..4).filter(move |&k| k != c).map(move |k| m[r * 4 + k]))
                .collect();
            let sign = if c % 2 == 0 { 1.0 } else { -1.0 };
            sign * m[c] * mat_det(&minor, 3)
        })
        .sum()
}

/// A rotation as VEX's row-major matrix3: threers' column-major 3 × 3,
/// which is the same numbers.
fn rotation_matrix(q: Quaternion) -> [f32; 9] {
    let m = crate::math::Matrix4::from_quaternion(q.normalize()).elements;
    [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]]
}

/// Houdini's Euler rotation, in its XYZ order: X turned first, then Y,
/// then Z.
fn euler_xyz_houdini(r: Vector3) -> Quaternion {
    let qx = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), r.x);
    let qy = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), r.y);
    let qz = Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), r.z);
    qz.multiply(qy).multiply(qx)
}

fn op_name(op: Op) -> &'static str {
    match op {
        Op::Add => "add",
        Op::Sub => "subtract",
        Op::Mul => "multiply",
        Op::Div => "divide",
        Op::Mod => "take the remainder of",
        Op::Pow => "raise",
        _ => "compare",
    }
}

/// VEX's arithmetic: dividing by zero gives zero.
fn scalar(op: Op, x: f32, y: f32) -> f32 {
    match op {
        Op::Add => x + y,
        Op::Sub => x - y,
        Op::Mul => x * y,
        Op::Div => {
            if y == 0.0 {
                0.0
            } else {
                x / y
            }
        }
        Op::Mod => {
            if y == 0.0 {
                0.0
            } else {
                x % y
            }
        }
        Op::Pow => x.powf(y),
        _ => unreachable!(),
    }
}

fn mutate(name: &str, target: &mut Val, a: Vec<Val>) -> Result<Val, String> {
    let Val::Arr(arr) = target else {
        return Err(format!("{name} changes an array, not a {}", target.kind()));
    };
    let elem_ty = arr.first().map(|v| v.ty());
    let items = Arc::make_mut(arr);
    let fit = |v: Val| match elem_ty {
        Some(t) => cast(v, t),
        None => Ok(v),
    };
    Ok(match name {
        "append" | "push" => {
            let more = match &a[0] {
                Val::Arr(m) if name == "append" => m.len(),
                _ => 1,
            };
            if items.len() + more > MAX_LEN {
                return Err(format!(
                    "an array longer than the longest allowed ({MAX_LEN})"
                ));
            }
            match &a[0] {
                Val::Arr(more) if name == "append" => {
                    for v in more.iter() {
                        items.push(fit(v.clone())?);
                    }
                }
                v => items.push(fit(v.clone())?),
            }
            Val::Int(items.len() as i32)
        }
        "pop" => {
            let i = match a.first() {
                Some(i) => i.int()?,
                None => -1,
            };
            let k = if i < 0 {
                items.len() as i64 + i as i64
            } else {
                i as i64
            };
            if k < 0 || k as usize >= items.len() {
                elem_ty.map(|t| t.default()).unwrap_or(Val::Float(0.0))
            } else {
                items.remove(k as usize)
            }
        }
        "insert" => {
            let i = a[0].int()?.max(0) as usize;
            let v = fit(a[1].clone())?;
            if i >= MAX_LEN {
                return Err(format!(
                    "index {i} is past the longest array allowed ({MAX_LEN})"
                ));
            }
            if i > items.len() {
                let fill = v.ty().default();
                items.resize(i, fill);
            }
            items.insert(i, v);
            Val::Int(items.len() as i32)
        }
        "removeindex" => {
            let i = a[0].int()?;
            let k = if i < 0 {
                items.len() as i64 + i as i64
            } else {
                i as i64
            };
            if k >= 0 && (k as usize) < items.len() {
                items.remove(k as usize)
            } else {
                Val::Int(0)
            }
        }
        _ => {
            let n = a[0].int()?.max(0) as usize;
            if n > MAX_LEN {
                return Err(format!(
                    "{n} is longer than the longest array allowed ({MAX_LEN})"
                ));
            }
            let fill = elem_ty.map(|t| t.default()).unwrap_or(Val::Float(0.0));
            items.resize(n, fill);
            Val::Int(n as i32)
        }
    })
}

/// Hash of a value's bits, for `rand`.
fn seed_bits(v: &Val) -> Result<u32, String> {
    Ok(match v {
        Val::Int(i) => (*i as u32).wrapping_mul(0x9E37_79B1) ^ 0x5bd1_e995,
        Val::Float(f) => f.to_bits(),
        Val::Vec(p) => {
            p.x.to_bits()
                ^ p.y.to_bits().rotate_left(11).wrapping_mul(0x85EB_CA77)
                ^ p.z.to_bits().rotate_left(22).wrapping_mul(0xC2B2_AE3D)
        }
        Val::Vec4(p) => p.iter().enumerate().fold(0u32, |h, (k, c)| {
            h ^ c
                .to_bits()
                .rotate_left(8 * k as u32)
                .wrapping_mul(0x2C1B_3C6D)
        }),
        other => {
            return Err(format!(
                "rand takes a number or vector, not a {}",
                other.kind()
            ))
        }
    })
}

fn quat(v: [f32; 4]) -> Quaternion {
    Quaternion::new(v[0], v[1], v[2], v[3])
}

fn qval(q: Quaternion) -> Val {
    Val::Vec4([q.x, q.y, q.z, q.w])
}

/// Functions of their arguments alone.
fn pure(name: &str, a: &[Val]) -> Result<Val, String> {
    let f = |k: usize| a[k].float();
    // Per component, for numbers, vectors and vector4s alike.
    let map1 = |g: fn(f32) -> f32| -> Result<Val, String> {
        Ok(match &a[0] {
            Val::Int(_) | Val::Float(_) => Val::Float(g(a[0].float()?)),
            Val::Vec(v) => Val::Vec(Vector3::new(g(v.x), g(v.y), g(v.z))),
            Val::Vec4(v) => Val::Vec4(v.map(g)),
            other => {
                return Err(format!(
                    "{name} takes a number or vector, not a {}",
                    other.kind()
                ))
            }
        })
    };
    let lerp = |x: &Val, y: &Val, t: &Val| -> Result<Val, String> {
        let d = binop(Op::Sub, y.clone(), x.clone())?;
        binop(Op::Add, x.clone(), binop(Op::Mul, d, t.clone())?)
    };
    let fit = |v: f32, omin: f32, omax: f32, nmin: f32, nmax: f32, clamp: bool| {
        let t = if omax == omin {
            0.0
        } else {
            (v - omin) / (omax - omin)
        };
        let t = if clamp { t.clamp(0.0, 1.0) } else { t };
        nmin + (nmax - nmin) * t
    };
    let smooth = |e0: f32, e1: f32, x: f32| {
        let t = if e1 == e0 {
            (x >= e1) as i32 as f32
        } else {
            ((x - e0) / (e1 - e0)).clamp(0.0, 1.0)
        };
        t * t * (3.0 - 2.0 * t)
    };
    Ok(match name {
        "abs" => match &a[0] {
            Val::Int(i) => Val::Int(i.wrapping_abs()),
            _ => map1(f32::abs)?,
        },
        "floor" => map1(f32::floor)?,
        "ceil" => map1(f32::ceil)?,
        "frac" | "fract" => map1(|x| x - x.floor())?,
        "round" | "rint" => map1(f32::round)?,
        "trunc" => map1(f32::trunc)?,
        "sign" => map1(|x| {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        })?,
        "sqrt" => map1(|x| x.max(0.0).sqrt())?,
        "exp" => map1(f32::exp)?,
        "log" => map1(|x| if x > 0.0 { x.ln() } else { 0.0 })?,
        "log10" => map1(|x| if x > 0.0 { x.log10() } else { 0.0 })?,
        "sin" => map1(f32::sin)?,
        "cos" => map1(f32::cos)?,
        "tan" => map1(f32::tan)?,
        "asin" => map1(|x| x.clamp(-1.0, 1.0).asin())?,
        "acos" => map1(|x| x.clamp(-1.0, 1.0).acos())?,
        "atan" if a.len() == 2 => Val::Float(f(0)?.atan2(f(1)?)),
        "atan" => map1(f32::atan)?,
        "atan2" => Val::Float(f(0)?.atan2(f(1)?)),
        "sinh" => map1(f32::sinh)?,
        "cosh" => map1(f32::cosh)?,
        "tanh" => map1(f32::tanh)?,
        "radians" => map1(f32::to_radians)?,
        "degrees" => map1(f32::to_degrees)?,
        "pow" => binop(Op::Pow, a[0].clone(), a[1].clone())?,
        "mod" => binop(Op::Mod, a[0].clone(), a[1].clone())?,
        "min" | "max" => {
            let list: Vec<Val> = if a.len() == 1 {
                items(&a[0])?
            } else {
                a.to_vec()
            };
            let mut it = list.into_iter();
            let Some(mut best) = it.next() else {
                return Ok(Val::Float(0.0));
            };
            for v in it {
                best = match (&best, &v) {
                    (Val::Int(x), Val::Int(y)) => {
                        Val::Int(if name == "min" { *x.min(y) } else { *x.max(y) })
                    }
                    (Val::Int(_) | Val::Float(_), Val::Int(_) | Val::Float(_)) => {
                        let (x, y) = (best.float()?, v.float()?);
                        Val::Float(if name == "min" { x.min(y) } else { x.max(y) })
                    }
                    _ => {
                        let (x, y) = (best.vector()?, v.vector()?);
                        Val::Vec(if name == "min" { x.min(y) } else { x.max(y) })
                    }
                };
            }
            best
        }
        "clamp" => match (&a[0], &a[1], &a[2]) {
            (Val::Vec(v), _, _) => {
                let (l, h) = (a[1].vector()?, a[2].vector()?);
                Val::Vec(Vector3::new(
                    v.x.max(l.x).min(h.x.max(l.x)),
                    v.y.max(l.y).min(h.y.max(l.y)),
                    v.z.max(l.z).min(h.z.max(l.z)),
                ))
            }
            (Val::Int(x), Val::Int(l), Val::Int(h)) => Val::Int((*x).max(*l).min((*h).max(*l))),
            _ => {
                let (x, l, h) = (f(0)?, f(1)?, f(2)?);
                Val::Float(x.max(l).min(h.max(l)))
            }
        },
        "fit" | "efit" => {
            let clamp = name == "fit";
            match &a[0] {
                Val::Vec(v) => {
                    let (omin, omax, nmin, nmax) = (
                        a[1].vector()?,
                        a[2].vector()?,
                        a[3].vector()?,
                        a[4].vector()?,
                    );
                    Val::Vec(Vector3::new(
                        fit(v.x, omin.x, omax.x, nmin.x, nmax.x, clamp),
                        fit(v.y, omin.y, omax.y, nmin.y, nmax.y, clamp),
                        fit(v.z, omin.z, omax.z, nmin.z, nmax.z, clamp),
                    ))
                }
                _ => Val::Float(fit(f(0)?, f(1)?, f(2)?, f(3)?, f(4)?, clamp)),
            }
        }
        "fit01" => Val::Float(fit(f(0)?, 0.0, 1.0, f(1)?, f(2)?, true)),
        "fit10" => Val::Float(fit(f(0)?, 1.0, 0.0, f(1)?, f(2)?, true)),
        "fit11" => Val::Float(fit(f(0)?, -1.0, 1.0, f(1)?, f(2)?, true)),
        "lerp" | "mix" => {
            if let (Val::Vec4(p), Val::Vec4(q)) = (&a[0], &a[1]) {
                let t = f(2)?;
                Val::Vec4([0, 1, 2, 3].map(|k| p[k] + (q[k] - p[k]) * t))
            } else {
                lerp(&a[0], &a[1], &a[2])?
            }
        }
        "smooth" => {
            let t = smooth(f(0)?, f(1)?, f(2)?);
            match a.get(3) {
                Some(r) => {
                    let r = r.float()?;
                    Val::Float(if r == 1.0 { t } else { t.powf(r) })
                }
                None => Val::Float(t),
            }
        }
        "smoothstep" => Val::Float(smooth(f(0)?, f(1)?, f(2)?)),
        "step" => Val::Float((f(1)? >= f(0)?) as i32 as f32),
        "select" => {
            if a[0].truthy() {
                a[1].clone()
            } else {
                a[2].clone()
            }
        }
        "avg" => {
            let items: Vec<Val> = match (&a[0], a.len()) {
                (Val::Arr(x), 1) => x.iter().cloned().collect(),
                (Val::Vec(v), 1) => return Ok(Val::Float((v.x + v.y + v.z) / 3.0)),
                _ => a.to_vec(),
            };
            if items.is_empty() {
                return Ok(Val::Float(0.0));
            }
            let n = items.len() as f32;
            let s = items
                .into_iter()
                .try_fold(Val::Float(0.0), |s, v| binop(Op::Add, s, v))?;
            binop(Op::Div, s, Val::Float(n))?
        }
        "sum" => match &a[0] {
            Val::Vec(v) => Val::Float(v.x + v.y + v.z),
            Val::Arr(x) => x
                .iter()
                .cloned()
                .try_fold(Val::Int(0), |s, v| binop(Op::Add, s, v))?,
            other => other.clone(),
        },
        "length" => match &a[0] {
            Val::Vec4(v) => Val::Float(v.iter().map(|c| c * c).sum::<f32>().sqrt()),
            Val::Int(_) | Val::Float(_) => Val::Float(f(0)?.abs()),
            v => Val::Float(v.vector()?.length()),
        },
        "length2" => Val::Float(a[0].vector()?.length_sq()),
        "normalize" => match &a[0] {
            Val::Vec4(v) => qval(quat(*v).normalize()),
            v => {
                let v = v.vector()?;
                Val::Vec(if v.length() > 0.0 {
                    v.normalize()
                } else {
                    Vector3::ZERO
                })
            }
        },
        "dot" => match (&a[0], &a[1]) {
            (Val::Vec4(p), Val::Vec4(q)) => Val::Float((0..4).map(|k| p[k] * q[k]).sum()),
            _ => Val::Float(a[0].vector()?.dot(a[1].vector()?)),
        },
        "cross" => Val::Vec(a[0].vector()?.cross(a[1].vector()?)),
        "distance" => Val::Float((a[0].vector()? - a[1].vector()?).length()),
        "distance2" => Val::Float((a[0].vector()? - a[1].vector()?).length_sq()),
        "set" | "vec" | "vector" | "vector4" => match a.len() {
            1 if name == "vector4" => Val::Vec4(a[0].vec4()?),
            1 if name == "set" => a[0].clone(),
            1 => Val::Vec(a[0].vector()?),
            2 => return Err(format!("{name} takes 1, 3 or 4 numbers")),
            3 if name != "vector4" => Val::Vec(Vector3::new(f(0)?, f(1)?, f(2)?)),
            _ => Val::Vec4([
                f(0)?,
                f(1)?,
                f(2)?,
                a.get(3).map(|v| v.float()).transpose()?.unwrap_or(0.0),
            ]),
        },
        "float" => Val::Float(match &a[0] {
            Val::Str(s) => s.trim().parse().unwrap_or(0.0),
            v => v.float()?,
        }),
        "int" => Val::Int(match &a[0] {
            Val::Str(s) => s.trim().parse().unwrap_or(0),
            v => v.int()?,
        }),
        "getcomp" if a.len() == 2 => index(&a[0], a[1].int()?)?,
        "rand" | "random" => {
            let seed = match a.get(1) {
                Some(s) => s.int()? as u32,
                None => 0,
            };
            let h = seed_bits(&a[0])?;
            match &a[0] {
                Val::Vec(_) | Val::Vec4(_) => Val::Vec(Vector3::new(
                    hash01(h, seed, 0),
                    hash01(h, seed, 1),
                    hash01(h, seed, 2),
                )),
                _ => Val::Float(hash01(h, seed, 0)),
            }
        }
        "noise" => {
            let p = a[0].vector()?;
            let s = match a.get(1) {
                Some(s) => s.float()?,
                None => 1.0,
            };
            Val::Float(fbm(p * s))
        }
        "curlnoise" => {
            // The curl of three offset noise fields, by central differences.
            let p = a[0].vector()?;
            let h = 1e-2;
            let field = |q: Vector3| {
                Vector3::new(
                    fbm(q),
                    fbm(q + Vector3::new(31.4, 47.2, 12.8)),
                    fbm(q + Vector3::new(-19.1, 7.7, 53.3)),
                )
            };
            let d = |axis: Vector3| (field(p + axis * h) - field(p - axis * h)) * (1.0 / (2.0 * h));
            let (dx, dy, dz) = (
                d(Vector3::new(1.0, 0.0, 0.0)),
                d(Vector3::new(0.0, 1.0, 0.0)),
                d(Vector3::new(0.0, 0.0, 1.0)),
            );
            Val::Vec(Vector3::new(dy.z - dz.y, dz.x - dx.z, dx.y - dy.x))
        }
        "quaternion" if matches!(a[0], Val::Mat3(_)) => {
            let Val::Mat3(m) = a[0] else { unreachable!() };
            let mut e = crate::math::Matrix4::identity();
            for r in 0..3 {
                for c in 0..3 {
                    e.elements[r * 4 + c] = m[r * 3 + c];
                }
            }
            qval(Quaternion::from_rotation_matrix(&e).normalize())
        }
        "qconvert" => Val::Mat3(rotation_matrix(quat(a[0].vec4()?))),
        "ident" => Val::Mat4(IDENTITY4),
        "transpose" | "invert" | "determinant" => {
            let (n, m): (usize, Vec<f32>) = match &a[0] {
                Val::Mat3(m) => (3, m.to_vec()),
                Val::Mat4(m) => (4, m.to_vec()),
                Val::Vec4(q) if name == "invert" => return Ok(qval(quat(*q).invert())),
                Val::Int(_) | Val::Float(_) if name == "invert" => {
                    let x = a[0].float()?;
                    return Ok(Val::Float(if x == 0.0 { 0.0 } else { 1.0 / x }));
                }
                other => return Err(format!("{name} takes a matrix, not a {}", other.kind())),
            };
            let out = match name {
                "determinant" => return Ok(Val::Float(mat_det(&m, n))),
                "transpose" => (0..n * n).map(|i| m[(i % n) * n + i / n]).collect(),
                // A singular matrix inverts to zeros, as VEX's does.
                _ => mat_invert(&m, n).unwrap_or_else(|| vec![0.0; n * n]),
            };
            if n == 3 {
                Val::Mat3(out.try_into().unwrap())
            } else {
                Val::Mat4(out.try_into().unwrap())
            }
        }
        "maketransform" => match a.len() {
            // A rotation turning +Z to `zaxis` with +Y toward `yaxis`, and a
            // translation with a third argument.
            2 | 3 => {
                let (z, y) = (a[0].vector()?, a[1].vector()?);
                if z.length() == 0.0 || z.cross(y).length() < 1e-9 {
                    return Err("maketransform: the axes are zero or parallel".into());
                }
                let z = z.normalize();
                let x = y.cross(z).normalize();
                let y = z.cross(x);
                let r = [x.x, x.y, x.z, y.x, y.y, y.z, z.x, z.y, z.z];
                if a.len() == 2 {
                    Val::Mat3(r)
                } else {
                    let t = a[2].vector()?;
                    Val::Mat4([
                        r[0], r[1], r[2], 0.0, r[3], r[4], r[5], 0.0, r[6], r[7], r[8], 0.0, t.x,
                        t.y, t.z, 1.0,
                    ])
                }
            }
            // maketransform(trs, xyz, t, r, s): scale, then rotate (degrees,
            // X first), then translate.
            _ => {
                if a[0].int()? != 0 || a[1].int()? != 0 {
                    return Err("maketransform takes the SRT and XYZ orders (0, 0) only".into());
                }
                let (t, r) = (a[2].vector()?, a[3].vector()?);
                let s = match a.get(4) {
                    Some(s) => s.vector()?,
                    None => Vector3::ONE,
                };
                let q = euler_xyz_houdini(Vector3::new(
                    r.x.to_radians(),
                    r.y.to_radians(),
                    r.z.to_radians(),
                ));
                Val::Mat4(crate::math::Matrix4::compose(t, q, s).elements)
            }
        },
        "getcomp" if a.len() == 3 => {
            let (r, c) = (a[1].int()?, a[2].int()?);
            let (n, m): (i32, Vec<f32>) = match &a[0] {
                Val::Mat3(m) => (3, m.to_vec()),
                Val::Mat4(m) => (4, m.to_vec()),
                other => {
                    return Err(format!(
                        "getcomp with a row and column takes a matrix, not a {}",
                        other.kind()
                    ))
                }
            };
            if !(0..n).contains(&r) || !(0..n).contains(&c) {
                return Err(format!("no component ({r}, {c}) in a {}", a[0].kind()));
            }
            Val::Float(m[(r * n + c) as usize])
        }
        "quaternion" => {
            if a.len() == 2 {
                let axis = a[1].vector()?;
                let axis = if axis.length() > 0.0 {
                    axis.normalize()
                } else {
                    Vector3::UP
                };
                qval(Quaternion::from_axis_angle(axis, f(0)?))
            } else {
                let v = a[0].vector()?;
                let angle = v.length();
                qval(if angle > 0.0 {
                    Quaternion::from_axis_angle(v * (1.0 / angle), angle)
                } else {
                    Quaternion::IDENTITY
                })
            }
        }
        "eulertoquaternion" => {
            if a.len() == 2 && a[1].int()? != 0 {
                return Err("eulertoquaternion takes the XYZ order (0) only".into());
            }
            qval(euler_xyz_houdini(a[0].vector()?))
        }
        "qmultiply" => qval(quat(a[0].vec4()?).multiply(quat(a[1].vec4()?))),
        "qrotate" => Val::Vec(a[1].vector()?.apply_quaternion(quat(a[0].vec4()?))),
        "qinvert" => qval(quat(a[0].vec4()?).invert()),
        "slerp" => qval(quat(a[0].vec4()?).slerp(quat(a[1].vec4()?), f(2)?)),
        "dihedral" => {
            let (u, v) = (a[0].vector()?, a[1].vector()?);
            if u.length() == 0.0 || v.length() == 0.0 {
                return Ok(qval(Quaternion::IDENTITY));
            }
            qval(Quaternion::from_unit_vectors(u.normalize(), v.normalize()))
        }
        "sphere" => Val::Float(a[0].vector()?.length() - f(1)?),
        "box" => {
            let p = a[0].vector()?;
            let s = a[1].vector()? * 0.5;
            let q = Vector3::new(p.x.abs() - s.x, p.y.abs() - s.y, p.z.abs() - s.z);
            Val::Float(q.max(Vector3::ZERO).length() + q.x.max(q.y).max(q.z).min(0.0))
        }
        "torus" => {
            let p = a[0].vector()?;
            let ring = Vector3::new(p.x, 0.0, p.z).length() - f(1)?;
            Val::Float(Vector3::new(ring, p.y, 0.0).length() - f(2)?)
        }
        "gyroid" | "schwarz" | "diamond" => {
            let k = std::f32::consts::TAU;
            let cells = f(1)?;
            let q = a[0].vector()? * (cells * k);
            let (sx, sy, sz) = (q.x.sin(), q.y.sin(), q.z.sin());
            let (cx, cy, cz) = (q.x.cos(), q.y.cos(), q.z.cos());
            let v = match name {
                "gyroid" => sx * cy + sy * cz + sz * cx,
                "schwarz" => cx + cy + cz,
                _ => sx * sy * sz + sx * cy * cz + cx * sy * cz + cx * cy * sz,
            };
            Val::Float(if cells == 0.0 {
                0.0
            } else {
                v / (cells * k * 1.5)
            })
        }
        "len" => Val::Int(match &a[0] {
            Val::Arr(x) => x.len() as i32,
            Val::Str(s) => s.chars().count() as i32,
            Val::Vec(_) => 3,
            Val::Vec4(_) => 4,
            _ => 1,
        }),
        "find" => match &a[0] {
            Val::Str(_) => Val::Int({
                let s = a[0].string()?;
                s.find(&*a[1].string()?)
                    .map(|i| s[..i].chars().count() as i32)
                    .unwrap_or(-1)
            }),
            v => Val::Int(
                items(v)?
                    .iter()
                    .position(|v| {
                        binop(Op::Eq, v.clone(), a[1].clone())
                            .map(|r| r.truthy())
                            .unwrap_or(false)
                    })
                    .map(|i| i as i32)
                    .unwrap_or(-1),
            ),
        },
        "reverse" => match &a[0] {
            Val::Arr(x) => Val::Arr(Arc::new(x.iter().rev().cloned().collect())),
            Val::Str(s) => Val::Str(Arc::from(s.chars().rev().collect::<String>().as_str())),
            other => other.clone(),
        },
        "sort" => {
            let mut x: Vec<Val> = items(&a[0])?;
            if x.iter().all(|v| matches!(v, Val::Int(_))) {
                x.sort_by_key(|v| v.int().unwrap_or(0));
            } else if x.iter().all(|v| matches!(v, Val::Int(_) | Val::Float(_))) {
                x.sort_by(|p, q| {
                    p.float()
                        .unwrap_or(0.0)
                        .total_cmp(&q.float().unwrap_or(0.0))
                });
            } else if x.iter().all(|v| matches!(v, Val::Str(_))) {
                x.sort_by_key(|p| p.string().unwrap_or_default());
            } else {
                return Err("sort orders numbers or strings".into());
            }
            Val::Arr(Arc::new(x))
        }
        "array" => list(a.to_vec()).map(|v| match v {
            Val::Vec(p) => Val::Arr(Arc::new(vec![
                Val::Float(p.x),
                Val::Float(p.y),
                Val::Float(p.z),
            ])),
            Val::Vec4(p) => Val::Arr(Arc::new(p.iter().map(|c| Val::Float(*c)).collect())),
            other => other,
        })?,
        "itoa" => Val::Str(Arc::from(a[0].int()?.to_string().as_str())),
        "atoi" => Val::Int(a[0].string()?.trim().parse().unwrap_or(0)),
        "atof" => Val::Float(a[0].string()?.trim().parse().unwrap_or(0.0)),
        "strlen" => Val::Int(a[0].string()?.chars().count() as i32),
        "concat"
            if a.iter()
                .map(|v| v.string().map(|s| s.len()).unwrap_or(0))
                .sum::<usize>()
                > MAX_LEN =>
        {
            return Err(format!(
                "a string longer than the longest allowed ({MAX_LEN})"
            ));
        }
        "concat" => Val::Str(Arc::from(
            a.iter()
                .map(|v| v.string().map(|s| s.to_string()))
                .collect::<Result<String, _>>()?
                .as_str(),
        )),
        "sprintf" => Val::Str(Arc::from(sprintf(&a[0].string()?, &a[1..])?.as_str())),
        "startswith" => Val::Int(a[0].string()?.starts_with(&*a[1].string()?) as i32),
        "endswith" => Val::Int(a[0].string()?.ends_with(&*a[1].string()?) as i32),
        other => return Err(format!("{other} is not available here")),
    })
}

/// `printf`-style formatting: `%d %i %f %g %s %%`, with a width and a
/// precision (`%5.2f`).
fn sprintf(fmt: &str, args: &[Val]) -> Result<String, String> {
    let mut out = String::new();
    let mut it = args.iter();
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut spec = String::new();
        while let Some(&d) = chars.peek() {
            if d.is_ascii_digit() || d == '.' || d == '-' {
                spec.push(d);
                chars.next();
            } else {
                break;
            }
        }
        let Some(conv) = chars.next() else {
            return Err("sprintf: a % at the end".into());
        };
        if conv == '%' {
            out.push('%');
            continue;
        }
        let left = spec.starts_with('-');
        let spec = spec.trim_start_matches('-');
        let (width, prec) = match spec.split_once('.') {
            Some((w, p)) => (
                w.parse::<usize>().unwrap_or(0),
                p.parse::<usize>().ok().map(|p| p.min(100)),
            ),
            None => (spec.parse::<usize>().unwrap_or(0), None),
        };
        let v = it.next().ok_or("sprintf: more %s than values")?;
        let text = match conv {
            'd' | 'i' => v.int()?.to_string(),
            'f' | 'g' | 'e' => {
                let one = |x: f32| match (conv, prec) {
                    ('e', p) => format!("{:.*e}", p.unwrap_or(6), x),
                    (_, Some(p)) => format!("{x:.p$}"),
                    ('f', None) => format!("{x:.6}"),
                    _ => format!("{x}"),
                };
                match v {
                    Val::Vec(p) => format!("{{{}, {}, {}}}", one(p.x), one(p.y), one(p.z)),
                    Val::Vec4(p) => format!(
                        "{{{}, {}, {}, {}}}",
                        one(p[0]),
                        one(p[1]),
                        one(p[2]),
                        one(p[3])
                    ),
                    v => one(v.float()?),
                }
            }
            's' => match v {
                Val::Str(s) => s.to_string(),
                Val::Int(i) => i.to_string(),
                Val::Float(f) => f.to_string(),
                Val::Vec(p) => format!("{{{}, {}, {}}}", p.x, p.y, p.z),
                other => format!("<{}>", other.kind()),
            },
            other => return Err(format!("sprintf: %{other} is not supported")),
        };
        let pad = width.min(1000).saturating_sub(text.chars().count());
        if left {
            out.push_str(&text);
            out.extend(std::iter::repeat_n(' ', pad));
        } else {
            out.extend(std::iter::repeat_n(' ', pad));
            out.push_str(&text);
        }
    }
    Ok(out)
}
