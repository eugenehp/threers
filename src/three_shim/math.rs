//! three.js r165 math in `f64`: Vector2/3/4, Euler, Quaternion, Matrix3/4,
//! Box2/3, Sphere, Ray, Plane, Triangle, Frustum, Spherical, Cylindrical,
//! Line3, MathUtils, OBB and Capsule.
//!
//! Values are plain arrays so the bindings can move them through the shared
//! scratch buffer (`src/wasm/shim_abi.rs`) without allocating. Matrices are
//! column-major, as three.js's `elements`.

pub type Vec2 = [f64; 2];
pub type Vec3 = [f64; 3];
pub type Vec4 = [f64; 4];
/// `[x, y, z, w]`.
pub type Quat = [f64; 4];
pub type Mat3 = [f64; 9];
pub type Mat4 = [f64; 16];

/// three.js's Euler orders, numbered as the shim passes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EulerOrder {
    #[default]
    Xyz = 0,
    Yxz = 1,
    Zxy = 2,
    Zyx = 3,
    Yzx = 4,
    Xzy = 5,
}

const EULER_ORDERS: [(EulerOrder, &str); 6] = [
    (EulerOrder::Xyz, "XYZ"),
    (EulerOrder::Yxz, "YXZ"),
    (EulerOrder::Zxy, "ZXY"),
    (EulerOrder::Zyx, "ZYX"),
    (EulerOrder::Yzx, "YZX"),
    (EulerOrder::Xzy, "XZY"),
];

impl EulerOrder {
    /// From three.js's order string (`"XYZ"` …); `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        EULER_ORDERS.iter().find(|(_, n)| *n == s).map(|(o, _)| *o)
    }
    /// From its number; out-of-range numbers are `None`.
    pub fn from_index(i: u32) -> Option<Self> {
        EULER_ORDERS.get(i as usize).map(|(o, _)| *o)
    }
    pub fn as_str(self) -> &'static str {
        EULER_ORDERS[self as usize].1
    }
}

mod ops;
pub use ops::*;

/// `Matrix4.compose(position, quaternion, scale)`.
#[inline(always)]
pub fn m4_compose(p: Vec3, q: Quat, s: Vec3) -> Mat4 {
    ops::m4_compose_impl(p, q, s)
}

/// `Matrix4.decompose`: `(position, quaternion, scale)`.
#[inline(always)]
pub fn m4_decompose(m: &Mat4) -> (Vec3, Quat, Vec3) {
    ops::m4_decompose_impl(m)
}

/// `Matrix4.multiplyMatrices(a, b)`: `a × b`.
#[inline(always)]
pub fn m4_multiply(a: &Mat4, b: &Mat4) -> Mat4 {
    ops::m4_multiply_impl(a, b)
}

/// `Matrix4.invert`: the zero matrix when singular, as three.js.
#[inline(always)]
pub fn m4_invert(m: &Mat4) -> Mat4 {
    ops::m4_invert_impl(m)
}

/// `Quaternion.setFromEuler`.
#[inline(always)]
pub fn quat_from_euler(e: Vec3, order: EulerOrder) -> Quat {
    ops::quat_from_euler_impl(e, order)
}

/// `Euler.setFromRotationMatrix` (upper 3×3 of `m`, assumed unscaled).
#[inline(always)]
pub fn euler_from_m4(m: &Mat4, order: EulerOrder) -> Vec3 {
    ops::euler_from_m4_impl(m, order)
}

/// `Euler.setFromQuaternion`.
#[inline(always)]
pub fn euler_from_quat(q: Quat, order: EulerOrder) -> Vec3 {
    euler_from_m4(&m4_from_quat(q), order)
}

/// `Matrix4.lookAt(eye, target, up)`: the rotation part only, as three.js
/// (the rest is the identity's; the glue copies just the nine).
#[inline(always)]
pub fn m4_look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
    ops::m4_look_at_impl(eye, target, up)
}

/// `Matrix3.getNormalMatrix(m)`.
#[inline(always)]
pub fn m3_normal_matrix(m: &Mat4) -> Mat3 {
    m3_transpose(&m3_invert(&m3_from_m4(m)))
}

#[cfg(test)]
// three.js's own outputs, to the digit: some land on π and 1/√2.
#[allow(clippy::approx_constant, clippy::excessive_precision)]
mod fixtures;
#[cfg(test)]
mod tests;
