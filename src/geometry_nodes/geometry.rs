//! What flows along geometry sockets: Blender's geometry set — a mesh, a
//! point cloud, curves and instances, any of them present — and the named
//! attributes each carries per domain.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::{Matrix4, Quaternion, Vector3};

/// An array shared between geometries until one of them changes it, as
/// Blender shares attribute arrays: cloning a geometry copies no elements,
/// and the first write to a shared array copies just that array.
///
/// It reads as the `Vec` inside. Writing through it (`a[i] = …`,
/// `a.push(…)`) makes it this geometry's own first; in a loop, take
/// [`make_mut`](Self::make_mut) once rather than writing through it each
/// time.
pub struct Shared<T>(Arc<Vec<T>>);

impl<T: Clone> Shared<T> {
    pub fn new(v: Vec<T>) -> Self {
        Shared(Arc::new(v))
    }

    /// The array to write to, copied first if another geometry shares it.
    pub fn make_mut(&mut self) -> &mut Vec<T> {
        Arc::make_mut(&mut self.0)
    }

    /// The `Vec` itself, copied only if it is shared.
    pub fn into_vec(self) -> Vec<T> {
        Arc::try_unwrap(self.0).unwrap_or_else(|a| (*a).clone())
    }

    /// Whether `self` and `other` are the same array, not just equal ones.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The array's identity: equal for the same array while it lives.
    pub fn addr(&self) -> usize {
        Arc::as_ptr(&self.0) as *const () as usize
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Shared(Arc::new(Vec::new()))
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl<T: PartialEq> PartialEq<Vec<T>> for Shared<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        *self.0 == *other
    }
}

impl<T: PartialEq, const N: usize> PartialEq<[T; N]> for Shared<T> {
    fn eq(&self, other: &[T; N]) -> bool {
        self.0[..] == other[..]
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        self.make_mut()
    }
}

impl<T: Clone> From<Vec<T>> for Shared<T> {
    fn from(v: Vec<T>) -> Self {
        Shared::new(v)
    }
}

impl<T: Clone, const N: usize> From<[T; N]> for Shared<T> {
    fn from(a: [T; N]) -> Self {
        Shared::new(a.into())
    }
}

impl<T: Clone> From<Shared<T>> for Vec<T> {
    fn from(s: Shared<T>) -> Self {
        s.into_vec()
    }
}

impl<T: Clone> FromIterator<T> for Shared<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Shared::new(iter.into_iter().collect())
    }
}

impl<T: Clone> IntoIterator for Shared<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

impl<'a, T> IntoIterator for &'a Shared<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut Shared<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.make_mut().iter_mut()
    }
}

impl<T: Clone> Extend<T> for Shared<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        self.make_mut().extend(iter)
    }
}

impl<'a, T: Clone + 'a> Extend<&'a T> for Shared<T> {
    fn extend<I: IntoIterator<Item = &'a T>>(&mut self, iter: I) {
        self.make_mut().extend(iter.into_iter().cloned())
    }
}

/// Where an attribute lives: one value per point, edge, face or face corner
/// of a mesh, per curve, or per instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Domain {
    Point,
    Edge,
    Face,
    Corner,
    Curve,
    Instance,
}

impl Domain {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Point" | "POINT" => Self::Point,
            "Edge" | "EDGE" => Self::Edge,
            "Face" | "FACE" => Self::Face,
            "Corner" | "CORNER" | "FACE_CORNER" => Self::Corner,
            "Curve" | "CURVE" | "SPLINE" => Self::Curve,
            "Instance" | "INSTANCE" => Self::Instance,
            _ => return None,
        })
    }
}

/// One value of a field or an attribute.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Float(f32),
    Int(i32),
    Bool(bool),
    Vector(Vector3),
    Color([f32; 4]),
    /// A rotation, as Blender's Rotation socket: a unit quaternion. Read as
    /// a vector it is its Euler angles (XYZ, radians), and a vector read as
    /// a rotation is taken as Euler angles, so nodes made for Eulers take
    /// rotations and the other way round.
    Rotation(Quaternion),
}

impl Value {
    pub fn as_float(&self) -> f32 {
        match *self {
            Value::Float(f) => f,
            Value::Int(i) => i as f32,
            Value::Bool(b) => b as i32 as f32,
            Value::Vector(v) => (v.x + v.y + v.z) / 3.0,
            Value::Color(c) => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2],
            // Its angle.
            Value::Rotation(q) => 2.0 * q.w.abs().min(1.0).acos(),
        }
    }

    pub fn as_int(&self) -> i32 {
        match *self {
            Value::Int(i) => i,
            other => other.as_float().round() as i32,
        }
    }

    pub fn as_bool(&self) -> bool {
        match *self {
            Value::Bool(b) => b,
            other => other.as_float() != 0.0,
        }
    }

    pub fn as_vector(&self) -> Vector3 {
        match *self {
            Value::Vector(v) => v,
            Value::Color(c) => Vector3::new(c[0], c[1], c[2]),
            Value::Rotation(q) => {
                let e = crate::math::Euler::from_quaternion(q, crate::math::EulerOrder::XYZ);
                Vector3::new(e.x, e.y, e.z)
            }
            other => {
                let f = other.as_float();
                Vector3::new(f, f, f)
            }
        }
    }

    pub fn as_color(&self) -> [f32; 4] {
        match *self {
            Value::Color(c) => c,
            Value::Vector(v) => [v.x, v.y, v.z, 1.0],
            other => {
                let f = other.as_float();
                [f, f, f, 1.0]
            }
        }
    }

    /// As a rotation: a rotation itself, a vector as Euler angles (XYZ,
    /// radians), anything else none.
    pub fn as_rotation(&self) -> Quaternion {
        match *self {
            Value::Rotation(q) => q,
            Value::Vector(v) => Quaternion::from_euler(crate::math::Euler::new(v.x, v.y, v.z)),
            _ => Quaternion::IDENTITY,
        }
    }
}

/// A value of a kind only wrangles read and write: text, a matrix, or a
/// list. Matrices are row-major, for row vectors, as VEX's.
#[derive(Debug, Clone, PartialEq)]
pub enum Datum {
    Str(Arc<str>),
    Matrix3([f32; 9]),
    Matrix4([f32; 16]),
    Floats(Arc<[f32]>),
    Ints(Arc<[i32]>),
    Vectors(Arc<[Vector3]>),
    Strs(Arc<[Arc<str>]>),
}

/// Which kind of [`Datum`] a column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DatumKind {
    Str,
    Matrix3,
    Matrix4,
    Floats,
    Ints,
    Vectors,
    Strs,
}

impl DatumKind {
    /// What an element has before anything is written: no text, the
    /// identity, an empty list.
    pub fn zero(self) -> Datum {
        match self {
            DatumKind::Str => Datum::Str(Arc::from("")),
            DatumKind::Matrix3 => Datum::Matrix3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
            DatumKind::Matrix4 => Datum::Matrix4([
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
            DatumKind::Floats => Datum::Floats(Arc::from([])),
            DatumKind::Ints => Datum::Ints(Arc::from([])),
            DatumKind::Vectors => Datum::Vectors(Arc::from([])),
            DatumKind::Strs => Datum::Strs(Arc::from([])),
        }
    }
}

impl Datum {
    pub fn kind(&self) -> DatumKind {
        match self {
            Datum::Str(_) => DatumKind::Str,
            Datum::Matrix3(_) => DatumKind::Matrix3,
            Datum::Matrix4(_) => DatumKind::Matrix4,
            Datum::Floats(_) => DatumKind::Floats,
            Datum::Ints(_) => DatumKind::Ints,
            Datum::Vectors(_) => DatumKind::Vectors,
            Datum::Strs(_) => DatumKind::Strs,
        }
    }
}

/// An attribute's values, one per element of its domain.
#[derive(Debug, Clone, PartialEq)]
pub enum Column {
    Float(Shared<f32>),
    Int(Shared<i32>),
    Bool(Shared<bool>),
    Vector(Shared<Vector3>),
    Color(Shared<[f32; 4]>),
    Rotation(Shared<Quaternion>),
    /// Text, matrices or lists, all of one kind: what Houdini's string,
    /// matrix and array attributes are. Wrangles read and write them
    /// ([`Column::datum`]); other nodes carry them along — copied with their
    /// elements, the first or heaviest taken where values would be mixed —
    /// and read each as 0.
    Data(DatumKind, Shared<Datum>),
}

impl Column {
    pub fn len(&self) -> usize {
        match self {
            Column::Float(v) => v.len(),
            Column::Int(v) => v.len(),
            Column::Bool(v) => v.len(),
            Column::Vector(v) => v.len(),
            Column::Color(v) => v.len(),
            Column::Rotation(v) => v.len(),
            Column::Data(_, v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A column of text.
    pub fn strings<S: AsRef<str>>(values: impl IntoIterator<Item = S>) -> Column {
        Column::Data(
            DatumKind::Str,
            values
                .into_iter()
                .map(|s| Datum::Str(Arc::from(s.as_ref())))
                .collect(),
        )
    }

    /// Element `i` of a [`Column::Data`] column; `None` for any other.
    pub fn datum(&self, i: usize) -> Option<&Datum> {
        match self {
            Column::Data(_, v) => v.get(i),
            _ => None,
        }
    }

    /// Element `i` as text, for a column of text.
    pub fn string(&self, i: usize) -> Option<&str> {
        match self.datum(i)? {
            Datum::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn get(&self, i: usize) -> Value {
        match self {
            Column::Float(v) => Value::Float(v[i]),
            Column::Int(v) => Value::Int(v[i]),
            Column::Bool(v) => Value::Bool(v[i]),
            Column::Vector(v) => Value::Vector(v[i]),
            Column::Color(v) => Value::Color(v[i]),
            Column::Rotation(v) => Value::Rotation(v[i]),
            Column::Data(..) => Value::Float(0.0),
        }
    }

    /// A column of `values`, typed after the first (empty: floats).
    pub fn from_values(values: &[Value]) -> Column {
        match values.first() {
            None | Some(Value::Float(_)) => {
                Column::Float(values.iter().map(Value::as_float).collect())
            }
            Some(Value::Int(_)) => Column::Int(values.iter().map(Value::as_int).collect()),
            Some(Value::Bool(_)) => Column::Bool(values.iter().map(Value::as_bool).collect()),
            Some(Value::Vector(_)) => Column::Vector(values.iter().map(Value::as_vector).collect()),
            Some(Value::Color(_)) => Column::Color(values.iter().map(Value::as_color).collect()),
            Some(Value::Rotation(_)) => {
                Column::Rotation(values.iter().map(Value::as_rotation).collect())
            }
        }
    }

    pub fn values(&self) -> Vec<Value> {
        (0..self.len()).map(|i| self.get(i)).collect()
    }

    /// The values at `indices`, in that order.
    pub fn gather(&self, indices: &[usize]) -> Column {
        match self {
            Column::Float(v) => Column::Float(indices.iter().map(|&i| v[i]).collect()),
            Column::Int(v) => Column::Int(indices.iter().map(|&i| v[i]).collect()),
            Column::Bool(v) => Column::Bool(indices.iter().map(|&i| v[i]).collect()),
            Column::Vector(v) => Column::Vector(indices.iter().map(|&i| v[i]).collect()),
            Column::Color(v) => Column::Color(indices.iter().map(|&i| v[i]).collect()),
            Column::Rotation(v) => Column::Rotation(indices.iter().map(|&i| v[i]).collect()),
            Column::Data(k, v) => Column::Data(*k, indices.iter().map(|&i| v[i].clone()).collect()),
        }
    }

    /// Each output the mean of a group of inputs (`groups[o]` its indices):
    /// how an attribute moves to a coarser domain. Booleans are true if any
    /// is.
    pub fn mean_of(&self, groups: &[Vec<usize>]) -> Column {
        // Text and lists have no mean: the first of each group.
        if let Column::Data(k, v) = self {
            let first = |g: &Vec<usize>| g.first().map_or_else(|| k.zero(), |&i| v[i].clone());
            return Column::Data(*k, groups.iter().map(first).collect());
        }
        let mean = |idx: &Vec<usize>, f: &dyn Fn(usize) -> Value| -> Value {
            if idx.is_empty() {
                return f(usize::MAX);
            }
            match f(idx[0]) {
                Value::Bool(_) => Value::Bool(idx.iter().any(|&i| f(i).as_bool())),
                Value::Int(_) => Value::Int(
                    (idx.iter().map(|&i| f(i).as_int() as f64).sum::<f64>() / idx.len() as f64)
                        .round() as i32,
                ),
                Value::Float(_) => Value::Float(
                    idx.iter().map(|&i| f(i).as_float()).sum::<f32>() / idx.len() as f32,
                ),
                Value::Vector(_) => {
                    let s = idx.iter().fold(Vector3::ZERO, |a, &i| a + f(i).as_vector());
                    Value::Vector(s * (1.0 / idx.len() as f32))
                }
                Value::Color(_) => {
                    let mut s = [0.0f32; 4];
                    for &i in idx {
                        let c = f(i).as_color();
                        for k in 0..4 {
                            s[k] += c[k];
                        }
                    }
                    Value::Color(s.map(|x| x / idx.len() as f32))
                }
                Value::Rotation(_) => Value::Rotation(mean_rotation(
                    idx.iter().map(|&i| (f(i).as_rotation(), 1.0)),
                )),
            }
        };
        let zero = self.zero();
        let get = |i: usize| if i == usize::MAX { zero } else { self.get(i) };
        let out: Vec<Value> = groups.iter().map(|g| mean(g, &get)).collect();
        let mut col = Column::from_values(&out);
        if out.is_empty() {
            col = self.gather(&[]);
        }
        col
    }

    /// The zero of this column's type.
    pub fn zero(&self) -> Value {
        match self {
            Column::Float(_) => Value::Float(0.0),
            Column::Int(_) => Value::Int(0),
            Column::Bool(_) => Value::Bool(false),
            Column::Vector(_) => Value::Vector(Vector3::ZERO),
            Column::Color(_) => Value::Color([0.0; 4]),
            Column::Rotation(_) => Value::Rotation(Quaternion::IDENTITY),
            Column::Data(..) => Value::Float(0.0),
        }
    }

    /// `n` copies of `value`.
    pub fn filled(value: Value, n: usize) -> Column {
        Column::from_values(&vec![value; n.max(1)]).gather(&vec![0; n])
    }

    /// Each row a weighted mix of rows of this column: floats, vectors and
    /// colours summed by weight; integers and booleans from the heaviest.
    pub fn mix_rows(&self, rows: &[Vec<(usize, f32)>]) -> Column {
        let heaviest = |r: &Vec<(usize, f32)>| {
            r.iter()
                .fold(
                    (0usize, f32::MIN),
                    |b, &(i, w)| if w > b.1 { (i, w) } else { b },
                )
                .0
        };
        match self {
            Column::Float(v) => Column::Float(
                rows.iter()
                    .map(|r| r.iter().map(|&(i, w)| v[i] * w).sum())
                    .collect(),
            ),
            Column::Vector(v) => Column::Vector(
                rows.iter()
                    .map(|r| r.iter().fold(Vector3::ZERO, |a, &(i, w)| a + v[i] * w))
                    .collect(),
            ),
            Column::Color(v) => Column::Color(
                rows.iter()
                    .map(|r| {
                        r.iter().fold([0.0; 4], |a, &(i, w)| {
                            [0, 1, 2, 3].map(|k| a[k] + v[i][k] * w)
                        })
                    })
                    .collect(),
            ),
            Column::Rotation(v) => Column::Rotation(
                rows.iter()
                    .map(|r| mean_rotation(r.iter().map(|&(i, w)| (v[i], w))))
                    .collect(),
            ),
            other => other.gather(&rows.iter().map(heaviest).collect::<Vec<_>>()),
        }
    }

    /// `n` zeros (false, black, no text) in a column of this one's type.
    pub fn blank(&self, n: usize) -> Column {
        match self {
            Column::Data(k, _) => Column::Data(*k, vec![k.zero(); n].into()),
            _ => Column::filled(self.zero(), n),
        }
    }

    /// This column with `n` zeros (false, black) after it.
    pub fn append_default(&self, n: usize) -> Column {
        let mut out = self.clone();
        out.append(&self.blank(n), n);
        out
    }

    fn append(&mut self, other: &Column, len_other: usize) {
        let other = if other.len() == len_other {
            other.clone()
        } else {
            self.blank(len_other)
        };
        match (self, other) {
            (Column::Float(a), Column::Float(b)) => a.extend(b),
            (Column::Int(a), Column::Int(b)) => a.extend(b),
            (Column::Bool(a), Column::Bool(b)) => a.extend(b),
            (Column::Vector(a), Column::Vector(b)) => a.extend(b),
            (Column::Color(a), Column::Color(b)) => a.extend(b),
            (Column::Rotation(a), Column::Rotation(b)) => a.extend(b),
            (Column::Data(ka, a), Column::Data(kb, b)) if *ka == kb => a.extend(b.to_vec()),
            // Text joined to numbers, or the other way: each keeps its kind
            // and the other's elements get its zero.
            (Column::Data(k, a), _) => a.extend(std::iter::repeat_n(k.zero(), len_other)),
            (a, Column::Data(..)) => {
                let zeros = a.blank(len_other);
                a.append(&zeros, len_other);
            }
            (a, b) => {
                let mut v = a.values();
                let like = v.first().copied().unwrap_or(Value::Float(0.0));
                v.extend(b.values().into_iter().map(|x| convert(x, &like)));
                *a = Column::from_values(&v);
            }
        }
    }
}

fn convert(v: Value, like: &Value) -> Value {
    match like {
        Value::Float(_) => Value::Float(v.as_float()),
        Value::Int(_) => Value::Int(v.as_int()),
        Value::Bool(_) => Value::Bool(v.as_bool()),
        Value::Vector(_) => Value::Vector(v.as_vector()),
        Value::Color(_) => Value::Color(v.as_color()),
        Value::Rotation(_) => Value::Rotation(v.as_rotation()),
    }
}

/// The weighted mean of rotations: their quaternions summed, each turned
/// to the first's side (`q` and `−q` are one rotation), and normalised —
/// exact for nearby rotations, as attribute mixing needs.
pub fn mean_rotation(qs: impl Iterator<Item = (Quaternion, f32)>) -> Quaternion {
    let mut sum = [0.0f32; 4];
    let mut first: Option<Quaternion> = None;
    for (q, w) in qs {
        let f = *first.get_or_insert(q);
        let s = if f.dot(q) < 0.0 { -w } else { w };
        sum = [
            sum[0] + q.x * s,
            sum[1] + q.y * s,
            sum[2] + q.z * s,
            sum[3] + q.w * s,
        ];
    }
    let len = sum.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len < 1e-12 {
        return first.unwrap_or(Quaternion::IDENTITY);
    }
    Quaternion {
        x: sum[0] / len,
        y: sum[1] / len,
        z: sum[2] / len,
        w: sum[3] / len,
    }
}

/// Named attributes of one domain.
pub type Attributes = BTreeMap<String, Column>;

/// Joins `b`'s attributes onto `a`'s, element counts `na` and `nb`: an
/// attribute only one side has is filled with zeros on the other.
fn join_attributes(a: &mut Attributes, na: usize, b: &Attributes, nb: usize) {
    // Each name once: one both sides have must be appended once, not once
    // for each side.
    let names: std::collections::BTreeSet<String> = a.keys().chain(b.keys()).cloned().collect();
    for name in names {
        let ours = a.remove(&name);
        let theirs = b.get(&name);
        let mut col = match (ours, theirs) {
            (Some(c), _) => c,
            (None, Some(t)) => t.blank(na),
            (None, None) => continue,
        };
        match theirs {
            Some(t) => col.append(t, nb),
            None => {
                let z = col.blank(nb);
                col.append(&z, nb);
            }
        }
        a.insert(name, col);
    }
}

/// A polygon mesh: points, and faces of any number of corners, each corner
/// naming a point. Edges are derived from the faces.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub positions: Shared<Vector3>,
    /// Face `f`'s corners are `face_offsets[f]..face_offsets[f + 1]`.
    pub face_offsets: Shared<u32>,
    /// The point each corner uses.
    pub corner_verts: Shared<u32>,
    /// Edges that belong to no face (a line mesh's), as point pairs; face
    /// edges are derived.
    pub loose_edges: Shared<[u32; 2]>,
    pub point_attributes: Attributes,
    pub face_attributes: Attributes,
    pub corner_attributes: Attributes,
}

impl Mesh {
    pub fn new(positions: Vec<Vector3>, faces: &[Vec<u32>]) -> Self {
        let mut face_offsets = vec![0u32];
        let mut corner_verts = Vec::new();
        for f in faces {
            corner_verts.extend_from_slice(f);
            face_offsets.push(corner_verts.len() as u32);
        }
        Self {
            positions: positions.into(),
            face_offsets: face_offsets.into(),
            corner_verts: corner_verts.into(),
            ..Default::default()
        }
    }

    pub fn faces_len(&self) -> usize {
        self.face_offsets.len().saturating_sub(1)
    }

    pub fn face(&self, f: usize) -> &[u32] {
        &self.corner_verts[self.face_offsets[f] as usize..self.face_offsets[f + 1] as usize]
    }

    pub fn corner_range(&self, f: usize) -> std::ops::Range<usize> {
        self.face_offsets[f] as usize..self.face_offsets[f + 1] as usize
    }

    /// Every edge once — the faces' and the loose ones — as sorted point
    /// pairs, in the order first met.
    pub fn edges(&self) -> Vec<[u32; 2]> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        let mut add = |a: u32, b: u32| {
            let e = [a.min(b), a.max(b)];
            if a != b && seen.insert(e) {
                out.push(e);
            }
        };
        for f in 0..self.faces_len() {
            let face = self.face(f);
            for i in 0..face.len() {
                add(face[i], face[(i + 1) % face.len()]);
            }
        }
        for e in &self.loose_edges {
            add(e[0], e[1]);
        }
        out
    }

    /// Newell's normal of each face (any polygon, even a bent one), unit.
    pub fn face_normals(&self) -> Vec<Vector3> {
        (0..self.faces_len())
            .map(|f| {
                let face = self.face(f);
                let mut n = Vector3::ZERO;
                for i in 0..face.len() {
                    let a = self.positions[face[i] as usize];
                    let b = self.positions[face[(i + 1) % face.len()] as usize];
                    n.x += (a.y - b.y) * (a.z + b.z);
                    n.y += (a.z - b.z) * (a.x + b.x);
                    n.z += (a.x - b.x) * (a.y + b.y);
                }
                n.normalize()
            })
            .collect()
    }

    pub fn face_centers(&self) -> Vec<Vector3> {
        (0..self.faces_len())
            .map(|f| {
                let face = self.face(f);
                let s = face
                    .iter()
                    .fold(Vector3::ZERO, |a, &v| a + self.positions[v as usize]);
                s * (1.0 / face.len().max(1) as f32)
            })
            .collect()
    }

    /// Each face's area, as the fan of triangles from its first corner.
    pub fn face_areas(&self) -> Vec<f32> {
        (0..self.faces_len())
            .map(|f| {
                let face = self.face(f);
                let p0 = self.positions[face[0] as usize];
                (1..face.len().saturating_sub(1))
                    .map(|i| {
                        let a = self.positions[face[i] as usize] - p0;
                        let b = self.positions[face[i + 1] as usize] - p0;
                        a.cross(b).length() * 0.5
                    })
                    .sum()
            })
            .collect()
    }

    /// Point normals: the area-weighted mean of the faces around each point.
    pub fn point_normals(&self) -> Vec<Vector3> {
        let fn_ = self.face_normals();
        let areas = self.face_areas();
        let mut out = vec![Vector3::ZERO; self.positions.len()];
        for f in 0..self.faces_len() {
            for &v in self.face(f) {
                out[v as usize] = out[v as usize] + fn_[f] * areas[f].max(1e-12);
            }
        }
        out.iter()
            .map(|n| {
                if n.length() > 0.0 {
                    n.normalize()
                } else {
                    Vector3::UP
                }
            })
            .collect()
    }

    /// Each face's corners grouped by face, and each point's corners: for
    /// moving attributes between domains.
    pub fn point_corners(&self) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.positions.len()];
        for (c, &v) in self.corner_verts.iter().enumerate() {
            out[v as usize].push(c);
        }
        out
    }

    pub fn point_faces(&self) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.positions.len()];
        for f in 0..self.faces_len() {
            for &v in self.face(f) {
                out[v as usize].push(f);
            }
        }
        out
    }

    pub fn domain_size(&self, domain: Domain) -> usize {
        match domain {
            Domain::Point => self.positions.len(),
            Domain::Edge => self.edges().len(),
            Domain::Face => self.faces_len(),
            Domain::Corner => self.corner_verts.len(),
            _ => 0,
        }
    }

    pub fn attributes(&self, domain: Domain) -> Option<&Attributes> {
        match domain {
            Domain::Point => Some(&self.point_attributes),
            Domain::Face => Some(&self.face_attributes),
            Domain::Corner => Some(&self.corner_attributes),
            _ => None,
        }
    }

    pub fn attributes_mut(&mut self, domain: Domain) -> Option<&mut Attributes> {
        match domain {
            Domain::Point => Some(&mut self.point_attributes),
            Domain::Face => Some(&mut self.face_attributes),
            Domain::Corner => Some(&mut self.corner_attributes),
            _ => None,
        }
    }

    /// A column moved from domain `from` to `to`, as Blender's implicit
    /// domain interpolation does: points to faces and edges by the mean of
    /// their points, faces to points by the mean of the faces around them,
    /// corners by their point or face.
    pub fn adapt(&self, col: &Column, from: Domain, to: Domain) -> Column {
        if from == to {
            return col.clone();
        }
        let faces: Vec<Vec<usize>> = (0..self.faces_len())
            .map(|f| self.face(f).iter().map(|&v| v as usize).collect())
            .collect();
        match (from, to) {
            (Domain::Point, Domain::Face) => col.mean_of(&faces),
            (Domain::Point, Domain::Corner) => col.gather(
                &self
                    .corner_verts
                    .iter()
                    .map(|&v| v as usize)
                    .collect::<Vec<_>>(),
            ),
            (Domain::Point, Domain::Edge) => col.mean_of(
                &self
                    .edges()
                    .iter()
                    .map(|e| vec![e[0] as usize, e[1] as usize])
                    .collect::<Vec<_>>(),
            ),
            (Domain::Face, Domain::Point) => col.mean_of(&self.point_faces()),
            (Domain::Face, Domain::Corner) => {
                let idx: Vec<usize> = (0..self.faces_len())
                    .flat_map(|f| self.corner_range(f).map(move |_| f))
                    .collect();
                col.gather(&idx)
            }
            (Domain::Corner, Domain::Point) => col.mean_of(&self.point_corners()),
            (Domain::Corner, Domain::Face) => col.mean_of(
                &(0..self.faces_len())
                    .map(|f| self.corner_range(f).collect())
                    .collect::<Vec<_>>(),
            ),
            // Each point the mean of its edges' values (the general arm
            // below would route Edge → Point through itself).
            (Domain::Edge, Domain::Point) => {
                let mut groups = vec![Vec::new(); self.positions.len()];
                for (e, [a, b]) in self.edges().iter().enumerate() {
                    groups[*a as usize].push(e);
                    groups[*b as usize].push(e);
                }
                col.mean_of(&groups)
            }
            (a, b) => {
                let through = self.adapt(col, a, Domain::Point);
                self.adapt(&through, Domain::Point, b)
            }
        }
    }

    /// Fan triangles of every face, as corner indices.
    pub fn triangle_corners(&self) -> Vec<[usize; 3]> {
        let mut out = Vec::new();
        for f in 0..self.faces_len() {
            let r = self.corner_range(f);
            let base = r.start;
            for i in 1..r.len().saturating_sub(1) {
                out.push([base, base + i, base + i + 1]);
            }
        }
        out
    }

    pub fn transform(&mut self, m: &Matrix4) {
        for p in &mut self.positions {
            *p = p.apply_matrix4(m);
        }
        if m.determinant() < 0.0 {
            self.flip_faces();
        }
    }

    /// Every face's winding reversed, so it faces the other way.
    pub fn flip_faces(&mut self) {
        // Each face's corners reversed: one permutation for every column.
        let mut perm: Vec<usize> = (0..self.corner_verts.len()).collect();
        for f in 0..self.faces_len() {
            perm[self.corner_range(f)].reverse();
        }
        self.corner_verts = perm.iter().map(|&c| self.corner_verts[c]).collect();
        for col in self.corner_attributes.values_mut() {
            *col = col.gather(&perm);
        }
    }

    /// This mesh and `other` as one, `other`'s points and corners renumbered
    /// after this one's.
    pub fn append(&mut self, other: &Mesh) {
        let (np, nf, nc) = (
            self.positions.len(),
            self.faces_len(),
            self.corner_verts.len(),
        );
        let off = np as u32;
        join_attributes(
            &mut self.point_attributes,
            np,
            &other.point_attributes,
            other.positions.len(),
        );
        join_attributes(
            &mut self.face_attributes,
            nf,
            &other.face_attributes,
            other.faces_len(),
        );
        join_attributes(
            &mut self.corner_attributes,
            nc,
            &other.corner_attributes,
            other.corner_verts.len(),
        );
        self.positions.extend_from_slice(&other.positions);
        let base = self.corner_verts.len() as u32;
        self.corner_verts
            .extend(other.corner_verts.iter().map(|v| v + off));
        if self.face_offsets.is_empty() {
            self.face_offsets.push(0);
        }
        self.face_offsets
            .extend(other.face_offsets.iter().skip(1).map(|o| o + base));
        self.loose_edges
            .extend(other.loose_edges.iter().map(|e| [e[0] + off, e[1] + off]));
    }

    /// Only the points `keep[p]` and the faces all of whose points are kept
    /// (and the loose edges whose ends are).
    pub fn keep_points(&self, keep: &[bool]) -> Mesh {
        let mut remap = vec![u32::MAX; self.positions.len()];
        let mut kept = Vec::new();
        for (i, &k) in keep.iter().enumerate() {
            if k {
                remap[i] = kept.len() as u32;
                kept.push(i);
            }
        }
        let faces: Vec<usize> = (0..self.faces_len())
            .filter(|&f| self.face(f).iter().all(|&v| keep[v as usize]))
            .collect();
        self.subset(&kept, &remap, &faces)
    }

    /// Only the faces `keep[f]`, and the points they use.
    pub fn keep_faces(&self, keep: &[bool]) -> Mesh {
        let faces: Vec<usize> = (0..self.faces_len()).filter(|&f| keep[f]).collect();
        let mut used = vec![false; self.positions.len()];
        for &f in &faces {
            for &v in self.face(f) {
                used[v as usize] = true;
            }
        }
        let mut remap = vec![u32::MAX; self.positions.len()];
        let mut kept = Vec::new();
        for (i, &u) in used.iter().enumerate() {
            if u {
                remap[i] = kept.len() as u32;
                kept.push(i);
            }
        }
        let mut m = self.subset(&kept, &remap, &faces);
        m.loose_edges.clear();
        m
    }

    fn subset(&self, kept: &[usize], remap: &[u32], faces: &[usize]) -> Mesh {
        let mut out = Mesh {
            positions: kept.iter().map(|&i| self.positions[i]).collect(),
            ..Default::default()
        };
        out.point_attributes = self
            .point_attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(kept)))
            .collect();
        out.face_attributes = self
            .face_attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(faces)))
            .collect();
        let corners: Vec<usize> = faces.iter().flat_map(|&f| self.corner_range(f)).collect();
        out.corner_attributes = self
            .corner_attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&corners)))
            .collect();
        out.face_offsets.push(0);
        for &f in faces {
            out.corner_verts
                .extend(self.face(f).iter().map(|&v| remap[v as usize]));
            out.face_offsets.push(out.corner_verts.len() as u32);
        }
        out.loose_edges = self
            .loose_edges
            .iter()
            .filter(|e| remap[e[0] as usize] != u32::MAX && remap[e[1] as usize] != u32::MAX)
            .map(|e| [remap[e[0] as usize], remap[e[1] as usize]])
            .collect();
        out
    }

    /// A renderable geometry: faces fanned into triangles, each corner its
    /// own vertex so face-domain and corner-domain attributes keep their
    /// edges. Smooth faces (`shade_smooth` on the face, the default) take
    /// point normals, flat ones their face's. Attributes named `uv` (vector,
    /// its xy) and `color` become the `uv` and `color` attributes; every
    /// other float or vector attribute goes along under its own name. With
    /// a `material_index` face attribute, triangles are ordered by it and
    /// each index becomes a render group, for `Mesh::with_materials`.
    pub fn to_buffer_geometry(&self) -> BufferGeometry {
        let face_n = self.face_normals();
        let smooth = self.face_attributes.get("shade_smooth");
        let is_smooth = |f: usize| smooth.map(|s| s.get(f).as_bool()).unwrap_or(true);
        // A smooth corner's normal is the area-weighted mean over the smooth
        // faces at its point only, as Blender's is: an edge between a smooth
        // face and a flat one stays sharp, so a cone's flat cap does not
        // tip its smooth sides' normals over.
        let areas = self.face_areas();
        let mut smooth_n = vec![Vector3::ZERO; self.positions.len()];
        for f in 0..self.faces_len() {
            if is_smooth(f) {
                for &v in self.face(f) {
                    smooth_n[v as usize] = smooth_n[v as usize] + face_n[f] * areas[f].max(1e-12);
                }
            }
        }
        let point_n: Vec<Vector3> = smooth_n
            .iter()
            .map(|n| {
                if n.length() > 0.0 {
                    n.normalize()
                } else {
                    Vector3::UP
                }
            })
            .collect();
        let mut tris = self.triangle_corners();
        let corner_face: Vec<usize> = (0..self.faces_len())
            .flat_map(|f| self.corner_range(f).map(move |_| f))
            .collect();
        let material: Option<Vec<u32>> = self.face_attributes.get("material_index").map(|c| {
            c.values()
                .iter()
                .map(|v| v.as_int().max(0) as u32)
                .collect()
        });
        if let Some(mat) = &material {
            tris.sort_by_key(|t| mat[corner_face[t[0]]]);
        }
        let mut pos = Vec::with_capacity(tris.len() * 9);
        let mut nor = Vec::with_capacity(tris.len() * 9);
        for t in &tris {
            for &c in t {
                let v = self.corner_verts[c] as usize;
                let p = self.positions[v];
                pos.extend_from_slice(&[p.x, p.y, p.z]);
                let f = corner_face[c];
                let n = if is_smooth(f) { point_n[v] } else { face_n[f] };
                nor.extend_from_slice(&[n.x, n.y, n.z]);
            }
        }
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(pos, 3));
        g.set_attribute("normal", BufferAttribute::new(nor, 3));
        if let Some(mat) = &material {
            let mut start = 0usize;
            while start < tris.len() {
                let m = mat[corner_face[tris[start][0]]];
                let end = start
                    + tris[start..]
                        .iter()
                        .take_while(|t| mat[corner_face[t[0]]] == m)
                        .count();
                g.add_group(start as u32 * 3, (end - start) as u32 * 3, m);
                start = end;
            }
        }
        // Every attribute as a corner column, then laid out per triangle
        // corner.
        let mut extra: Vec<(String, Column)> = Vec::new();
        for (name, col) in &self.point_attributes {
            extra.push((name.clone(), self.adapt(col, Domain::Point, Domain::Corner)));
        }
        for (name, col) in &self.face_attributes {
            if name != "shade_smooth" && name != "material_index" {
                extra.push((name.clone(), self.adapt(col, Domain::Face, Domain::Corner)));
            }
        }
        for (name, col) in &self.corner_attributes {
            extra.push((name.clone(), col.clone()));
        }
        for (name, col) in extra {
            // The buffers computed above are the geometry's own: an
            // attribute that happens to share their name (an instance's
            // `normal`, carried onto realised points) must not replace them.
            if name == "position" || name == "normal" {
                continue;
            }
            let (data, size) = match (&*name, &col) {
                ("uv", Column::Vector(v)) => (
                    tris.iter()
                        .flatten()
                        .flat_map(|&c| [v[c].x, v[c].y])
                        .collect(),
                    2,
                ),
                ("color", Column::Color(v)) => (
                    tris.iter()
                        .flatten()
                        .flat_map(|&c| [v[c][0], v[c][1], v[c][2]])
                        .collect(),
                    3,
                ),
                ("color", Column::Vector(v)) => (
                    tris.iter()
                        .flatten()
                        .flat_map(|&c| [v[c].x, v[c].y, v[c].z])
                        .collect(),
                    3,
                ),
                (_, Column::Float(v)) => (tris.iter().flatten().map(|&c| v[c]).collect(), 1),
                (_, Column::Vector(v)) => (
                    tris.iter()
                        .flatten()
                        .flat_map(|&c| [v[c].x, v[c].y, v[c].z])
                        .collect(),
                    3,
                ),
                _ => continue,
            };
            g.set_attribute(&name, BufferAttribute::new(data, size));
        }
        g
    }
}

/// Points with no connectivity.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PointCloud {
    pub positions: Shared<Vector3>,
    /// Per point; `radius` is a point's size.
    pub attributes: Attributes,
}

/// Poly curves: each a run of points, open or closed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Curves {
    pub positions: Shared<Vector3>,
    /// Curve `c`'s points are `curve_offsets[c]..curve_offsets[c + 1]`.
    pub curve_offsets: Shared<u32>,
    pub cyclic: Shared<bool>,
    pub point_attributes: Attributes,
    pub curve_attributes: Attributes,
}

impl Curves {
    pub fn single(points: Vec<Vector3>, cyclic: bool) -> Self {
        let n = points.len() as u32;
        Self {
            positions: points.into(),
            curve_offsets: vec![0, n].into(),
            cyclic: vec![cyclic].into(),
            ..Default::default()
        }
    }

    pub fn curves_len(&self) -> usize {
        self.curve_offsets.len().saturating_sub(1)
    }

    pub fn points(&self, c: usize) -> std::ops::Range<usize> {
        self.curve_offsets[c] as usize..self.curve_offsets[c + 1] as usize
    }

    pub fn append(&mut self, other: &Curves) {
        let (np, nc) = (self.positions.len(), self.curves_len());
        join_attributes(
            &mut self.point_attributes,
            np,
            &other.point_attributes,
            other.positions.len(),
        );
        join_attributes(
            &mut self.curve_attributes,
            nc,
            &other.curve_attributes,
            other.curves_len(),
        );
        if self.curve_offsets.is_empty() {
            self.curve_offsets.push(0);
        }
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(&other.positions);
        self.curve_offsets
            .extend(other.curve_offsets.iter().skip(1).map(|o| o + base));
        self.cyclic.extend_from_slice(&other.cyclic);
    }

    /// Unit tangents along each curve, from neighbouring points.
    pub fn tangents(&self) -> Vec<Vector3> {
        let mut out = vec![Vector3::FORWARD; self.positions.len()];
        for c in 0..self.curves_len() {
            let r = self.points(c);
            let n = r.len();
            for (k, i) in r.clone().enumerate() {
                let prev = if k > 0 {
                    i - 1
                } else if self.cyclic[c] {
                    r.end - 1
                } else {
                    i
                };
                let next = if k + 1 < n {
                    i + 1
                } else if self.cyclic[c] {
                    r.start
                } else {
                    i
                };
                let d = self.positions[next] - self.positions[prev];
                if d.length() > 0.0 {
                    out[i] = d.normalize();
                }
            }
        }
        out
    }
}

/// Copies of other geometry, each placed by a transform.
#[derive(Debug, Clone, Default)]
pub struct Instances {
    pub references: Vec<Arc<Geometry>>,
    /// Which reference each instance shows.
    pub reference_index: Shared<u32>,
    pub transforms: Shared<Matrix4>,
    pub attributes: Attributes,
}

impl PartialEq for Instances {
    fn eq(&self, other: &Self) -> bool {
        self.reference_index == other.reference_index
            && self.transforms == other.transforms
            && self.attributes == other.attributes
            && self.references.len() == other.references.len()
            && self
                .references
                .iter()
                .zip(&other.references)
                .all(|(a, b)| a == b)
    }
}

impl Instances {
    pub fn len(&self) -> usize {
        self.transforms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.transforms.is_empty()
    }

    pub fn append(&mut self, other: &Instances) {
        let (n, m) = (self.len(), other.len());
        join_attributes(&mut self.attributes, n, &other.attributes, m);
        let base = self.references.len() as u32;
        self.references.extend(other.references.iter().cloned());
        self.reference_index
            .extend(other.reference_index.iter().map(|r| r + base));
        self.transforms.extend_from_slice(&other.transforms);
    }
}

/// Blender's geometry set: whichever of a mesh, a point cloud, curves and
/// instances a node produced. Nodes act on the parts they understand and
/// pass the rest through.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Geometry {
    pub mesh: Option<Mesh>,
    pub points: Option<PointCloud>,
    pub curves: Option<Curves>,
    pub instances: Option<Instances>,
    /// A density grid (Volume Cube, Points/Mesh to Volume); rendered by
    /// meshing it with Volume to Mesh.
    pub volume: Option<super::volume::Volume>,
    /// Attributes of the geometry as a whole — Houdini's detail attributes:
    /// each a column of one value. Wrangles read and write them (`detail`,
    /// `setdetailattrib`, `@name` in a Detail wrangle); a node that changes
    /// a geometry keeps them, and one that makes a new geometry starts
    /// without any.
    pub detail: Attributes,
}

impl Column {
    /// The identity of the array inside (see [`Shared::addr`]).
    fn addr(&self) -> usize {
        match self {
            Column::Float(v) => v.addr(),
            Column::Int(v) => v.addr(),
            Column::Bool(v) => v.addr(),
            Column::Vector(v) => v.addr(),
            Column::Color(v) => v.addr(),
            Column::Rotation(v) => v.addr(),
            Column::Data(_, v) => v.addr(),
        }
    }
}

fn hash_attributes(a: &Attributes, h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    for (name, c) in a {
        (name, c.addr(), c.len()).hash(h);
    }
}

impl Geometry {
    /// A hash of which arrays this geometry holds — not of their values:
    /// arrays are shared until written ([`Shared`]), so while the arrays
    /// live, the same fingerprint means the same geometry. `None` when it
    /// holds something without such an identity (a volume).
    pub fn fingerprint(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        if self.volume.is_some() {
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        if let Some(m) = &self.mesh {
            (
                1u8,
                m.positions.addr(),
                m.positions.len(),
                m.face_offsets.addr(),
                m.face_offsets.len(),
            )
                .hash(&mut h);
            (
                m.corner_verts.addr(),
                m.corner_verts.len(),
                m.loose_edges.addr(),
                m.loose_edges.len(),
            )
                .hash(&mut h);
            for a in [
                &m.point_attributes,
                &m.face_attributes,
                &m.corner_attributes,
            ] {
                hash_attributes(a, &mut h);
                0u8.hash(&mut h);
            }
        }
        if let Some(p) = &self.points {
            (2u8, p.positions.addr(), p.positions.len()).hash(&mut h);
            hash_attributes(&p.attributes, &mut h);
        }
        if let Some(c) = &self.curves {
            (
                3u8,
                c.positions.addr(),
                c.positions.len(),
                c.curve_offsets.addr(),
                c.curve_offsets.len(),
                c.cyclic.addr(),
            )
                .hash(&mut h);
            hash_attributes(&c.point_attributes, &mut h);
            hash_attributes(&c.curve_attributes, &mut h);
        }
        if let Some(i) = &self.instances {
            (
                4u8,
                i.reference_index.addr(),
                i.reference_index.len(),
                i.transforms.addr(),
                i.transforms.len(),
            )
                .hash(&mut h);
            for r in &i.references {
                // A reference is itself shared; its own arrays as well,
                // since a reference may be a volume.
                (Arc::as_ptr(r) as usize, r.fingerprint()?).hash(&mut h);
            }
            hash_attributes(&i.attributes, &mut h);
        }
        if !self.detail.is_empty() {
            5u8.hash(&mut h);
            hash_attributes(&self.detail, &mut h);
        }
        Some(h.finish())
    }

    pub fn from_mesh(mesh: Mesh) -> Self {
        Self {
            mesh: Some(mesh),
            ..Default::default()
        }
    }

    pub fn from_points(points: PointCloud) -> Self {
        Self {
            points: Some(points),
            ..Default::default()
        }
    }

    pub fn from_curves(curves: Curves) -> Self {
        Self {
            curves: Some(curves),
            ..Default::default()
        }
    }

    pub fn from_instances(instances: Instances) -> Self {
        Self {
            instances: Some(instances),
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.mesh.is_none()
            && self.points.is_none()
            && self.curves.is_none()
            && self.instances.is_none()
            && self.volume.is_none()
    }

    /// Everything placed in the world as one mesh: instances realised (each
    /// copy's mesh transformed and joined), points and curves left out.
    pub fn realized_mesh(&self) -> Option<Mesh> {
        // As Realize Instances realises it: instance attributes carried on.
        if self.instances.is_none() {
            return self.mesh.clone();
        }
        super::nodes::realize_instances(self).mesh
    }

    /// The mesh, instances realised, ready to render.
    pub fn to_buffer_geometry(&self) -> BufferGeometry {
        self.realized_mesh()
            .unwrap_or_default()
            .to_buffer_geometry()
    }

    /// The instances kept as instances, for an `InstancedMesh` each: every
    /// referenced geometry's mesh once, with the transforms of the copies
    /// that show it — one draw per reference however many copies there are.
    pub fn instanced_meshes(&self) -> Vec<(BufferGeometry, Vec<Matrix4>)> {
        let Some(inst) = &self.instances else {
            return Vec::new();
        };
        inst.references
            .iter()
            .enumerate()
            .filter_map(|(r, g)| {
                let mesh = g.realized_mesh()?;
                let transforms: Vec<Matrix4> = inst
                    .reference_index
                    .iter()
                    .zip(&inst.transforms)
                    .filter(|(i, _)| **i as usize == r)
                    .map(|(_, m)| *m)
                    .collect();
                (!transforms.is_empty()).then(|| (mesh.to_buffer_geometry(), transforms))
            })
            .collect()
    }
}
