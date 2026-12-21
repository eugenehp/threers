//! The arithmetic of dragging a transform gizmo: where a pointer ray meets an
//! axis, a plane or a ring, and what move, turn or stretch that makes.

use threers::math::Vector3;

/// A pointer ray: from `origin` along `direction` (unit length).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    /// Where it starts.
    pub origin: Vector3,
    /// Which way it goes, unit length.
    pub direction: Vector3,
}

impl Ray {
    /// A ray; `direction` is normalised.
    pub fn new(origin: Vector3, direction: Vector3) -> Self {
        Self {
            origin,
            direction: direction.normalize(),
        }
    }

    /// The point `t` along it.
    pub fn at(&self, t: f32) -> Vector3 {
        self.origin + self.direction * t
    }
}

/// One of the three axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Red.
    X,
    /// Green.
    Y,
    /// Blue.
    Z,
}

impl Axis {
    /// All three.
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    /// Its unit vector.
    pub fn vector(self) -> Vector3 {
        match self {
            Axis::X => Vector3::new(1.0, 0.0, 0.0),
            Axis::Y => Vector3::new(0.0, 1.0, 0.0),
            Axis::Z => Vector3::new(0.0, 0.0, 1.0),
        }
    }
}

/// How far along the line through `origin` in `axis` (unit) the point
/// nearest `ray` is. `None` when the ray runs along the axis, where any
/// point is as near as another.
pub fn along_axis(ray: &Ray, origin: Vector3, axis: Vector3) -> Option<f32> {
    let w = origin - ray.origin;
    let b = axis.dot(ray.direction);
    let denom = 1.0 - b * b;
    if denom < 1e-6 {
        return None;
    }
    let d = axis.dot(w);
    let e = ray.direction.dot(w);
    Some((b * e - d) / denom)
}

/// Where `ray` meets the plane through `origin` facing `normal`, in front
/// of the ray's start. `None` when it runs along the plane or away from it.
pub fn on_plane(ray: &Ray, origin: Vector3, normal: Vector3) -> Option<Vector3> {
    let facing = normal.dot(ray.direction);
    if facing.abs() < 1e-6 {
        return None;
    }
    let t = normal.dot(origin - ray.origin) / facing;
    (t >= 0.0).then(|| ray.at(t))
}

/// The move that dragging the arrow along `axis` from `from` to `to` makes.
pub fn translate_axis(from: &Ray, to: &Ray, origin: Vector3, axis: Vector3) -> Option<Vector3> {
    let a = along_axis(from, origin, axis)?;
    let b = along_axis(to, origin, axis)?;
    Some(axis * (b - a))
}

/// The move that dragging in the plane through `origin` facing `normal`
/// makes.
pub fn translate_plane(from: &Ray, to: &Ray, origin: Vector3, normal: Vector3) -> Option<Vector3> {
    Some(on_plane(to, origin, normal)? - on_plane(from, origin, normal)?)
}

/// The turn, in radians about `axis` (right-handed), that dragging round the
/// ring about `axis` from `from` to `to` makes.
pub fn rotate(from: &Ray, to: &Ray, origin: Vector3, axis: Vector3) -> Option<f32> {
    let a = on_plane(from, origin, axis)? - origin;
    let b = on_plane(to, origin, axis)? - origin;
    if a.length() < 1e-6 || b.length() < 1e-6 {
        return None;
    }
    Some(axis.dot(a.cross(b)).atan2(a.dot(b)))
}

/// The stretch along `axis` that dragging its handle from `from` to `to`
/// makes: how many times farther from `origin` the pointer now is. Never
/// below a hundredth, so a drag through the centre does not flip the object.
pub fn scale(from: &Ray, to: &Ray, origin: Vector3, axis: Vector3) -> Option<f32> {
    let a = along_axis(from, origin, axis)?;
    let b = along_axis(to, origin, axis)?;
    if a.abs() < 1e-6 {
        return None;
    }
    Some((b / a).max(0.01))
}

/// `value` to the nearest multiple of `step`; `value` itself when `step`
/// is not positive.
pub fn snap(value: f32, step: f32) -> f32 {
    if step > 0.0 {
        (value / step).round() * step
    } else {
        value
    }
}

/// [`snap`] for each part.
pub fn snap3(v: Vector3, step: f32) -> Vector3 {
    Vector3::new(snap(v.x, step), snap(v.y, step), snap(v.z, step))
}

/// The arrow `ray` passes nearest, if within `reach` of it: arrows run from
/// `origin` for `length` along each axis.
pub fn pick_arrow(ray: &Ray, origin: Vector3, length: f32, reach: f32) -> Option<Axis> {
    Axis::ALL
        .into_iter()
        .filter_map(|axis| {
            let t = along_axis(ray, origin, axis.vector())?.clamp(0.0, length);
            let point = origin + axis.vector() * t;
            let s = (point - ray.origin).dot(ray.direction).max(0.0);
            let d = (ray.at(s) - point).length();
            (d <= reach).then_some((axis, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(axis, _)| axis)
}

/// The ring `ray` passes nearest, if within `reach` of it: rings of
/// `radius` about each axis, centred on `origin`.
pub fn pick_ring(ray: &Ray, origin: Vector3, radius: f32, reach: f32) -> Option<Axis> {
    Axis::ALL
        .into_iter()
        .filter_map(|axis| {
            let p = on_plane(ray, origin, axis.vector())?;
            let d = ((p - origin).length() - radius).abs();
            (d <= reach).then_some((axis, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(axis, _)| axis)
}
