//! The kernels behind the shim's Vector2/3/4, Quaternion, Euler, Matrix3,
//! Matrix4 and MathUtils, re-exported from `three_shim::math`.
//!
//! Every expression keeps three.js r165's operation order (left-to-right sums,
//! the same temporaries), so results agree with three.js to the last bit
//! wherever no transcendental function is involved. Rust never contracts
//! `a * b + c` into an FMA on its own.

use super::{EulerOrder, Mat3, Mat4, Quat, Vec2, Vec3, Vec4};
use std::cell::Cell;
use std::f64::consts::PI;

// ---- JS semantics ----

/// `Math.min(a, b)`: NaN wins, and -0 is below +0.
#[inline(always)]
pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || (a == b && a.is_sign_negative()) {
        a
    } else {
        b
    }
}

/// `Math.max(a, b)`: NaN wins, and +0 is above -0.
#[inline(always)]
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b || (a == b && b.is_sign_negative()) {
        a
    } else {
        b
    }
}

/// `Math.round`: halves go up, and [-0.5, -0] rounds to -0.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 && x < 0.0 {
        -0.0
    } else {
        r
    }
}

/// ECMAScript ToInt32.
fn to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    x.trunc().rem_euclid(4294967296.0) as u64 as u32 as i32
}

/// `value || 1` for a number.
#[inline(always)]
fn or_one(x: f64) -> f64 {
    if x == 0.0 || x.is_nan() {
        1.0
    } else {
        x
    }
}

// The Vector kernels are each a few flops, called once per shim call through
// `src/wasm/shim_math.rs`, and the wasm build is size-tuned (`opt-level = "z"`).
// There LLVM neither inlines `array::from_fn` / `array::map` nor unrolls a loop
// over the lanes, so each vector stayed in a stack frame and `Vector3.add` was
// a frame, two zero-fill loops and five calls. `lanes!` writes lanes 0–3 out
// with constant indices, and the kernels are `#[inline(always)]`: a binding
// becomes its loads, its arithmetic and its stores.

/// `$body` for each lane `$i < $n`: lanes 0–3 written out, so no loop is left
/// for N ≤ 4 even where loops aren't unrolled, then a loop for the rest.
macro_rules! lanes {
    ($n:expr, $i:ident => $body:expr) => {{
        if 0 < $n {
            let $i = 0;
            $body;
        }
        if 1 < $n {
            let $i = 1;
            $body;
        }
        if 2 < $n {
            let $i = 2;
            $body;
        }
        if 3 < $n {
            let $i = 3;
            $body;
        }
        for $i in 4..$n {
            $body;
        }
    }};
}

/// `Math.sin` and the other transcendental functions three.js calls: on wasm
/// the engine's own, so a kernel agrees with three.js to the bit in the same
/// engine; std's elsewhere. Rust's libm (std's on wasm32, and the `libm`
/// crate) differs from Node 26's `Math.*` by an ulp on 0.1–5% of inputs for
/// every one of these, `exp(1)` included, so none can move to Rust.
/// web/build.sh binds the imports to `Math.*` itself rather than through
/// wasm-bindgen's wrapper, which halves their cost (~8 vs ~16 ns a call).
///
/// So native tests (`cargo test`) exercise std's `sin`/`cos`/…, while the wasm
/// build calls the engine's `Math.*`; a native test can't catch an ulp-level
/// disagreement with three.js, the `threers-js` node tests can.
trait JsMath {
    fn js_sin(self) -> f64;
    fn js_cos(self) -> f64;
    fn js_tan(self) -> f64;
    fn js_asin(self) -> f64;
    fn js_acos(self) -> f64;
    /// `Math.atan2(self, x)`.
    fn js_atan2(self, x: f64) -> f64;
    fn js_exp(self) -> f64;
    /// `Math.log`.
    fn js_ln(self) -> f64;
    /// `Math.pow(self, e)`.
    fn js_powf(self, e: f64) -> f64;
}

#[cfg(target_arch = "wasm32")]
impl JsMath for f64 {
    fn js_sin(self) -> f64 {
        js_sys::Math::sin(self)
    }
    fn js_cos(self) -> f64 {
        js_sys::Math::cos(self)
    }
    fn js_tan(self) -> f64 {
        js_sys::Math::tan(self)
    }
    fn js_asin(self) -> f64 {
        js_sys::Math::asin(self)
    }
    fn js_acos(self) -> f64 {
        js_sys::Math::acos(self)
    }
    fn js_atan2(self, x: f64) -> f64 {
        js_sys::Math::atan2(self, x)
    }
    fn js_exp(self) -> f64 {
        js_sys::Math::exp(self)
    }
    fn js_ln(self) -> f64 {
        js_sys::Math::log(self)
    }
    fn js_powf(self, e: f64) -> f64 {
        js_sys::Math::pow(self, e)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl JsMath for f64 {
    fn js_sin(self) -> f64 {
        self.sin()
    }
    fn js_cos(self) -> f64 {
        self.cos()
    }
    fn js_tan(self) -> f64 {
        self.tan()
    }
    fn js_asin(self) -> f64 {
        self.asin()
    }
    fn js_acos(self) -> f64 {
        self.acos()
    }
    fn js_atan2(self, x: f64) -> f64 {
        self.atan2(x)
    }
    fn js_exp(self) -> f64 {
        self.exp()
    }
    fn js_ln(self) -> f64 {
        self.ln()
    }
    fn js_powf(self, e: f64) -> f64 {
        self.powf(e)
    }
}

#[inline(always)]
fn zip<const N: usize>(a: [f64; N], b: [f64; N], f: impl Fn(f64, f64) -> f64) -> [f64; N] {
    let mut r = a;
    lanes!(N, i => r[i] = f(a[i], b[i]));
    r
}

/// `a.map(f)`, through `lanes!`.
#[inline(always)]
fn each<const N: usize>(a: [f64; N], f: impl Fn(f64) -> f64) -> [f64; N] {
    let mut r = a;
    lanes!(N, i => r[i] = f(a[i]));
    r
}

/// `add`, and `addVectors(a, b)`.
#[inline(always)]
pub fn vec_add<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    zip(a, b, |x, y| x + y)
}
#[inline(always)]
pub fn vec_add_scalar<const N: usize>(a: [f64; N], s: f64) -> [f64; N] {
    each(a, |x| x + s)
}
/// `addScaledVector(b, s)`.
#[inline(always)]
pub fn vec_add_scaled<const N: usize>(a: [f64; N], b: [f64; N], s: f64) -> [f64; N] {
    zip(a, b, |x, y| x + y * s)
}
/// `sub`, and `subVectors(a, b)`.
#[inline(always)]
pub fn vec_sub<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    zip(a, b, |x, y| x - y)
}
#[inline(always)]
pub fn vec_sub_scalar<const N: usize>(a: [f64; N], s: f64) -> [f64; N] {
    each(a, |x| x - s)
}
/// `multiply`, and Vector3's `multiplyVectors(a, b)`.
#[inline(always)]
pub fn vec_mul<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    zip(a, b, |x, y| x * y)
}
#[inline(always)]
pub fn vec_mul_scalar<const N: usize>(a: [f64; N], s: f64) -> [f64; N] {
    each(a, |x| x * s)
}
#[inline(always)]
pub fn vec_div<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    zip(a, b, |x, y| x / y)
}
/// `divideScalar`: a multiply by `1 / s`, as three.js.
#[inline(always)]
pub fn vec_div_scalar<const N: usize>(a: [f64; N], s: f64) -> [f64; N] {
    vec_mul_scalar(a, 1.0 / s)
}
#[inline(always)]
pub fn vec_min<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    zip(a, b, js_min)
}
#[inline(always)]
pub fn vec_max<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    zip(a, b, js_max)
}
#[inline(always)]
pub fn vec_clamp<const N: usize>(a: [f64; N], lo: [f64; N], hi: [f64; N]) -> [f64; N] {
    let mut r = a;
    lanes!(N, i => r[i] = js_max(lo[i], js_min(hi[i], a[i])));
    r
}
#[inline(always)]
pub fn vec_clamp_scalar<const N: usize>(a: [f64; N], lo: f64, hi: f64) -> [f64; N] {
    each(a, |x| js_max(lo, js_min(hi, x)))
}
#[inline(always)]
pub fn vec_clamp_length<const N: usize>(a: [f64; N], lo: f64, hi: f64) -> [f64; N] {
    let length = vec_length(a);
    vec_mul_scalar(
        vec_div_scalar(a, or_one(length)),
        js_max(lo, js_min(hi, length)),
    )
}
#[inline(always)]
pub fn vec_floor<const N: usize>(a: [f64; N]) -> [f64; N] {
    each(a, f64::floor)
}
#[inline(always)]
pub fn vec_ceil<const N: usize>(a: [f64; N]) -> [f64; N] {
    each(a, f64::ceil)
}
#[inline(always)]
pub fn vec_round<const N: usize>(a: [f64; N]) -> [f64; N] {
    each(a, js_round)
}
#[inline(always)]
pub fn vec_round_to_zero<const N: usize>(a: [f64; N]) -> [f64; N] {
    each(a, f64::trunc)
}
#[inline(always)]
pub fn vec_negate<const N: usize>(a: [f64; N]) -> [f64; N] {
    each(a, |x| -x)
}
#[inline(always)]
pub fn vec_dot<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    let mut s = a[0] * b[0];
    lanes!(N, i => if i > 0 {
        s += a[i] * b[i];
    });
    s
}
#[inline(always)]
pub fn vec_length_sq<const N: usize>(a: [f64; N]) -> f64 {
    vec_dot(a, a)
}
#[inline(always)]
pub fn vec_length<const N: usize>(a: [f64; N]) -> f64 {
    vec_length_sq(a).sqrt()
}
#[inline(always)]
pub fn vec_manhattan_length<const N: usize>(a: [f64; N]) -> f64 {
    let mut s = a[0].abs();
    lanes!(N, i => if i > 0 {
        s += a[i].abs();
    });
    s
}
#[inline(always)]
pub fn vec_normalize<const N: usize>(a: [f64; N]) -> [f64; N] {
    vec_div_scalar(a, or_one(vec_length(a)))
}
#[inline(always)]
pub fn vec_set_length<const N: usize>(a: [f64; N], length: f64) -> [f64; N] {
    vec_mul_scalar(vec_normalize(a), length)
}
/// `lerp(b, t)`, and `lerpVectors(a, b, t)`.
#[inline(always)]
pub fn vec_lerp<const N: usize>(a: [f64; N], b: [f64; N], t: f64) -> [f64; N] {
    zip(a, b, |x, y| x + (y - x) * t)
}
#[inline(always)]
pub fn vec_distance_to_squared<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    vec_length_sq(vec_sub(a, b))
}
#[inline(always)]
pub fn vec_distance_to<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    vec_distance_to_squared(a, b).sqrt()
}
#[inline(always)]
pub fn vec_manhattan_distance_to<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    vec_manhattan_length(vec_sub(a, b))
}
/// Vector2/3 `angleTo`.
pub fn vec_angle_to<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    let denominator = (vec_length_sq(a) * vec_length_sq(b)).sqrt();
    if denominator == 0.0 {
        return PI / 2.0;
    }
    let theta = vec_dot(a, b) / denominator;
    mathutils_clamp(theta, -1.0, 1.0).js_acos()
}

// ---- Vector2 ----

pub fn v2_cross(a: Vec2, b: Vec2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
pub fn v2_angle(a: Vec2) -> f64 {
    (-a[1]).js_atan2(-a[0]) + PI
}
#[inline(always)]
pub fn v2_apply_m3(v: Vec2, e: &Mat3) -> Vec2 {
    let [x, y] = v;
    [e[0] * x + e[3] * y + e[6], e[1] * x + e[4] * y + e[7]]
}
pub fn v2_rotate_around(v: Vec2, center: Vec2, angle: f64) -> Vec2 {
    let (c, s) = (angle.js_cos(), angle.js_sin());
    let x = v[0] - center[0];
    let y = v[1] - center[1];
    [x * c - y * s + center[0], x * s + y * c + center[1]]
}

// ---- Vector3 ----

#[inline(always)]
pub fn v3_apply_m3(v: Vec3, e: &Mat3) -> Vec3 {
    let [x, y, z] = v;
    [
        e[0] * x + e[3] * y + e[6] * z,
        e[1] * x + e[4] * y + e[7] * z,
        e[2] * x + e[5] * y + e[8] * z,
    ]
}
pub fn v3_apply_normal_matrix(v: Vec3, m: &Mat3) -> Vec3 {
    vec_normalize(v3_apply_m3(v, m))
}
/// `applyMatrix4`, with the perspective divide.
#[inline(always)]
pub fn v3_apply_m4(v: Vec3, e: &Mat4) -> Vec3 {
    let [x, y, z] = v;
    let w = 1.0 / (e[3] * x + e[7] * y + e[11] * z + e[15]);
    [
        (e[0] * x + e[4] * y + e[8] * z + e[12]) * w,
        (e[1] * x + e[5] * y + e[9] * z + e[13]) * w,
        (e[2] * x + e[6] * y + e[10] * z + e[14]) * w,
    ]
}
#[inline(always)]
pub fn v3_apply_quat(v: Vec3, q: Quat) -> Vec3 {
    let [vx, vy, vz] = v;
    let [qx, qy, qz, qw] = q;
    let tx = 2.0 * (qy * vz - qz * vy);
    let ty = 2.0 * (qz * vx - qx * vz);
    let tz = 2.0 * (qx * vy - qy * vx);
    [
        vx + qw * tx + qy * tz - qz * ty,
        vy + qw * ty + qz * tx - qx * tz,
        vz + qw * tz + qx * ty - qy * tx,
    ]
}
pub fn v3_apply_euler(v: Vec3, e: Vec3, order: EulerOrder) -> Vec3 {
    v3_apply_quat(v, super::quat_from_euler(e, order))
}
pub fn v3_apply_axis_angle(v: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    v3_apply_quat(v, quat_from_axis_angle(axis, angle))
}
pub fn v3_transform_direction(v: Vec3, e: &Mat4) -> Vec3 {
    let [x, y, z] = v;
    vec_normalize([
        e[0] * x + e[4] * y + e[8] * z,
        e[1] * x + e[5] * y + e[9] * z,
        e[2] * x + e[6] * y + e[10] * z,
    ])
}
/// `crossVectors(a, b)`.
#[inline(always)]
pub fn v3_cross(a: Vec3, b: Vec3) -> Vec3 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}
pub fn v3_project_on_vector(a: Vec3, v: Vec3) -> Vec3 {
    let denominator = vec_length_sq(v);
    if denominator == 0.0 {
        return [0.0; 3];
    }
    vec_mul_scalar(v, vec_dot(v, a) / denominator)
}
pub fn v3_project_on_plane(a: Vec3, normal: Vec3) -> Vec3 {
    vec_sub(a, v3_project_on_vector(a, normal))
}
pub fn v3_reflect(a: Vec3, normal: Vec3) -> Vec3 {
    vec_sub(a, vec_mul_scalar(normal, 2.0 * vec_dot(a, normal)))
}
pub fn v3_from_spherical_coords(radius: f64, phi: f64, theta: f64) -> Vec3 {
    let sin_phi_radius = phi.js_sin() * radius;
    [
        sin_phi_radius * theta.js_sin(),
        phi.js_cos() * radius,
        sin_phi_radius * theta.js_cos(),
    ]
}
pub fn v3_from_cylindrical_coords(radius: f64, theta: f64, y: f64) -> Vec3 {
    [radius * theta.js_sin(), y, radius * theta.js_cos()]
}
#[inline(always)]
pub fn v3_from_matrix_scale(e: &Mat4) -> Vec3 {
    [
        vec_length([e[0], e[1], e[2]]),
        vec_length([e[4], e[5], e[6]]),
        vec_length([e[8], e[9], e[10]]),
    ]
}
/// `randomDirection`, given its two `Math.random()` draws.
pub fn v3_random_direction(u1: f64, u2: f64) -> Vec3 {
    let theta = u1 * PI * 2.0;
    let u = u2 * 2.0 - 1.0;
    let c = (1.0 - u * u).sqrt();
    [c * theta.js_cos(), u, c * theta.js_sin()]
}

// ---- Vector4 ----

#[inline(always)]
pub fn v4_apply_m4(v: Vec4, e: &Mat4) -> Vec4 {
    let [x, y, z, w] = v;
    [
        e[0] * x + e[4] * y + e[8] * z + e[12] * w,
        e[1] * x + e[5] * y + e[9] * z + e[13] * w,
        e[2] * x + e[6] * y + e[10] * z + e[14] * w,
        e[3] * x + e[7] * y + e[11] * z + e[15] * w,
    ]
}
/// `setAxisAngleFromQuaternion`: `[axis.x, axis.y, axis.z, angle]`.
pub fn v4_axis_angle_from_quat(q: Quat) -> Vec4 {
    let w = 2.0 * q[3].js_acos();
    let s = (1.0 - q[3] * q[3]).sqrt();
    if s < 0.0001 {
        [1.0, 0.0, 0.0, w]
    } else {
        [q[0] / s, q[1] / s, q[2] / s, w]
    }
}
/// `setAxisAngleFromRotationMatrix` (upper 3×3, unscaled).
// 0.707106781 is three.js's literal, not 1/√2 to full precision: the results
// have to match its bit for bit.
#[allow(clippy::approx_constant)]
pub fn v4_axis_angle_from_m4(te: &Mat4) -> Vec4 {
    let (epsilon, epsilon2) = (0.01, 0.1);
    let (m11, m12, m13) = (te[0], te[4], te[8]);
    let (m21, m22, m23) = (te[1], te[5], te[9]);
    let (m31, m32, m33) = (te[2], te[6], te[10]);
    if (m12 - m21).abs() < epsilon && (m13 - m31).abs() < epsilon && (m23 - m32).abs() < epsilon {
        if (m12 + m21).abs() < epsilon2
            && (m13 + m31).abs() < epsilon2
            && (m23 + m32).abs() < epsilon2
            && (m11 + m22 + m33 - 3.0).abs() < epsilon2
        {
            return [1.0, 0.0, 0.0, 0.0];
        }
        let xx = (m11 + 1.0) / 2.0;
        let yy = (m22 + 1.0) / 2.0;
        let zz = (m33 + 1.0) / 2.0;
        let xy = (m12 + m21) / 4.0;
        let xz = (m13 + m31) / 4.0;
        let yz = (m23 + m32) / 4.0;
        let (x, y, z);
        if xx > yy && xx > zz {
            if xx < epsilon {
                (x, y, z) = (0.0, 0.707106781, 0.707106781);
            } else {
                x = xx.sqrt();
                (y, z) = (xy / x, xz / x);
            }
        } else if yy > zz {
            if yy < epsilon {
                (x, y, z) = (0.707106781, 0.0, 0.707106781);
            } else {
                y = yy.sqrt();
                (x, z) = (xy / y, yz / y);
            }
        } else if zz < epsilon {
            (x, y, z) = (0.707106781, 0.707106781, 0.0);
        } else {
            z = zz.sqrt();
            (x, y) = (xz / z, yz / z);
        }
        return [x, y, z, PI];
    }
    let mut s =
        ((m32 - m23) * (m32 - m23) + (m13 - m31) * (m13 - m31) + (m21 - m12) * (m21 - m12)).sqrt();
    if s.abs() < 0.001 {
        s = 1.0;
    }
    [
        (m32 - m23) / s,
        (m13 - m31) / s,
        (m21 - m12) / s,
        ((m11 + m22 + m33 - 1.0) / 2.0).js_acos(),
    ]
}

// ---- Quaternion ----

#[inline(always)]
pub(super) fn quat_from_euler_impl(e: Vec3, order: EulerOrder) -> Quat {
    let (c1, c2, c3) = (
        (e[0] / 2.0).js_cos(),
        (e[1] / 2.0).js_cos(),
        (e[2] / 2.0).js_cos(),
    );
    let (s1, s2, s3) = (
        (e[0] / 2.0).js_sin(),
        (e[1] / 2.0).js_sin(),
        (e[2] / 2.0).js_sin(),
    );
    let (a, b, c, d) = (s1 * c2 * c3, c1 * s2 * s3, c1 * s2 * c3, s1 * c2 * s3);
    let (f, g, h, k) = (c1 * c2 * s3, s1 * s2 * c3, c1 * c2 * c3, s1 * s2 * s3);
    match order {
        EulerOrder::Xyz => [a + b, c - d, f + g, h - k],
        EulerOrder::Yxz => [a + b, c - d, f - g, h + k],
        EulerOrder::Zxy => [a - b, c + d, f + g, h - k],
        EulerOrder::Zyx => [a - b, c + d, f - g, h + k],
        EulerOrder::Yzx => [a + b, c + d, f - g, h - k],
        EulerOrder::Xzy => [a - b, c - d, f + g, h + k],
    }
}
#[inline(always)]
pub fn quat_from_axis_angle(axis: Vec3, angle: f64) -> Quat {
    let half_angle = angle / 2.0;
    let s = half_angle.js_sin();
    [axis[0] * s, axis[1] * s, axis[2] * s, half_angle.js_cos()]
}
/// `setFromRotationMatrix` (upper 3×3, unscaled).
#[inline(always)]
pub fn quat_from_m4(te: &Mat4) -> Quat {
    let (m11, m12, m13) = (te[0], te[4], te[8]);
    let (m21, m22, m23) = (te[1], te[5], te[9]);
    let (m31, m32, m33) = (te[2], te[6], te[10]);
    let trace = m11 + m22 + m33;
    if trace > 0.0 {
        let s = 0.5 / (trace + 1.0).sqrt();
        [(m32 - m23) * s, (m13 - m31) * s, (m21 - m12) * s, 0.25 / s]
    } else if m11 > m22 && m11 > m33 {
        let s = 2.0 * (1.0 + m11 - m22 - m33).sqrt();
        [0.25 * s, (m12 + m21) / s, (m13 + m31) / s, (m32 - m23) / s]
    } else if m22 > m33 {
        let s = 2.0 * (1.0 + m22 - m11 - m33).sqrt();
        [(m12 + m21) / s, 0.25 * s, (m23 + m32) / s, (m13 - m31) / s]
    } else {
        let s = 2.0 * (1.0 + m33 - m11 - m22).sqrt();
        [(m13 + m31) / s, (m23 + m32) / s, 0.25 * s, (m21 - m12) / s]
    }
}
pub fn quat_from_unit_vectors(from: Vec3, to: Vec3) -> Quat {
    let r = vec_dot(from, to) + 1.0;
    let q = if r < f64::EPSILON {
        if from[0].abs() > from[2].abs() {
            [-from[1], from[0], 0.0, 0.0]
        } else {
            [0.0, -from[2], from[1], 0.0]
        }
    } else {
        let [x, y, z] = v3_cross(from, to);
        [x, y, z, r]
    };
    quat_normalize(q)
}
#[inline(always)]
pub fn quat_angle_to(a: Quat, b: Quat) -> f64 {
    2.0 * mathutils_clamp(vec_dot(a, b), -1.0, 1.0).abs().js_acos()
}
pub fn quat_rotate_towards(a: Quat, b: Quat, step: f64) -> Quat {
    let angle = quat_angle_to(a, b);
    if angle == 0.0 {
        return a;
    }
    quat_slerp(a, b, js_min(1.0, step / angle))
}
/// `conjugate` / `invert`.
#[inline(always)]
pub fn quat_conjugate(q: Quat) -> Quat {
    [q[0] * -1.0, q[1] * -1.0, q[2] * -1.0, q[3]]
}
#[inline(always)]
pub fn quat_normalize(q: Quat) -> Quat {
    let l = vec_length(q);
    if l == 0.0 {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        vec_mul_scalar(q, 1.0 / l)
    }
}
/// `multiplyQuaternions(a, b)`, and `multiplyQuaternionsFlat`.
#[inline(always)]
pub fn quat_multiply(a: Quat, b: Quat) -> Quat {
    let [qax, qay, qaz, qaw] = a;
    let [qbx, qby, qbz, qbw] = b;
    [
        qax * qbw + qaw * qbx + qay * qbz - qaz * qby,
        qay * qbw + qaw * qby + qaz * qbx - qax * qbz,
        qaz * qbw + qaw * qbz + qax * qby - qay * qbx,
        qaw * qbw - qax * qbx - qay * qby - qaz * qbz,
    ]
}
/// `slerp(b, t)` on `a`, and `slerpQuaternions(a, b, t)`.
#[inline(always)]
pub fn quat_slerp(a: Quat, b: Quat, t: f64) -> Quat {
    if t == 0.0 {
        return a;
    }
    if t == 1.0 {
        return b;
    }
    let [x, y, z, w] = a;
    let mut cos_half_theta = w * b[3] + x * b[0] + y * b[1] + z * b[2];
    let q = if cos_half_theta < 0.0 {
        cos_half_theta = -cos_half_theta;
        [-b[0], -b[1], -b[2], -b[3]]
    } else {
        b
    };
    if cos_half_theta >= 1.0 {
        return a;
    }
    let sqr_sin_half_theta = 1.0 - cos_half_theta * cos_half_theta;
    if sqr_sin_half_theta <= f64::EPSILON {
        let s = 1.0 - t;
        return quat_normalize([
            s * x + t * q[0],
            s * y + t * q[1],
            s * z + t * q[2],
            s * w + t * q[3],
        ]);
    }
    let sin_half_theta = sqr_sin_half_theta.sqrt();
    let half_theta = sin_half_theta.js_atan2(cos_half_theta);
    let ratio_a = ((1.0 - t) * half_theta).js_sin() / sin_half_theta;
    let ratio_b = (t * half_theta).js_sin() / sin_half_theta;
    [
        x * ratio_a + q[0] * ratio_b,
        y * ratio_a + q[1] * ratio_b,
        z * ratio_a + q[2] * ratio_b,
        w * ratio_a + q[3] * ratio_b,
    ]
}
/// `Quaternion.slerpFlat`.
#[inline(always)]
pub fn quat_slerp_flat(a: Quat, b: Quat, mut t: f64) -> Quat {
    let [mut x0, mut y0, mut z0, mut w0] = a;
    let [x1, y1, z1, w1] = b;
    if t == 0.0 {
        return a;
    }
    if t == 1.0 {
        return b;
    }
    if w0 != w1 || x0 != x1 || y0 != y1 || z0 != z1 {
        let mut s = 1.0 - t;
        let cos = x0 * x1 + y0 * y1 + z0 * z1 + w0 * w1;
        let dir = if cos >= 0.0 { 1.0 } else { -1.0 };
        let sqr_sin = 1.0 - cos * cos;
        if sqr_sin > f64::EPSILON {
            let sin = sqr_sin.sqrt();
            let len = sin.js_atan2(cos * dir);
            s = (s * len).js_sin() / sin;
            t = (t * len).js_sin() / sin;
        }
        let t_dir = t * dir;
        x0 = x0 * s + x1 * t_dir;
        y0 = y0 * s + y1 * t_dir;
        z0 = z0 * s + z1 * t_dir;
        w0 = w0 * s + w1 * t_dir;
        if s == 1.0 - t {
            let f = 1.0 / (x0 * x0 + y0 * y0 + z0 * z0 + w0 * w0).sqrt();
            x0 *= f;
            y0 *= f;
            z0 *= f;
            w0 *= f;
        }
    }
    [x0, y0, z0, w0]
}
/// `Quaternion.random`, given its three `Math.random()` draws.
pub fn quat_random(u1: f64, u2: f64, u3: f64) -> Quat {
    let theta1 = 2.0 * PI * u1;
    let theta2 = 2.0 * PI * u2;
    let r1 = (1.0 - u3).sqrt();
    let r2 = u3.sqrt();
    [
        r1 * theta1.js_sin(),
        r1 * theta1.js_cos(),
        r2 * theta2.js_sin(),
        r2 * theta2.js_cos(),
    ]
}

// ---- Euler ----

#[inline(always)]
pub(super) fn euler_from_m4_impl(m: &Mat4, order: EulerOrder) -> Vec3 {
    let (m11, m12, m13) = (m[0], m[4], m[8]);
    let (m21, m22, m23) = (m[1], m[5], m[9]);
    let (m31, m32, m33) = (m[2], m[6], m[10]);
    let cl = |v: f64| mathutils_clamp(v, -1.0, 1.0);
    const LIMIT: f64 = 0.9999999;
    match order {
        EulerOrder::Xyz => {
            let y = cl(m13).js_asin();
            if m13.abs() < LIMIT {
                [(-m23).js_atan2(m33), y, (-m12).js_atan2(m11)]
            } else {
                [m32.js_atan2(m22), y, 0.0]
            }
        }
        EulerOrder::Yxz => {
            let x = (-cl(m23)).js_asin();
            if m23.abs() < LIMIT {
                [x, m13.js_atan2(m33), m21.js_atan2(m22)]
            } else {
                [x, (-m31).js_atan2(m11), 0.0]
            }
        }
        EulerOrder::Zxy => {
            let x = cl(m32).js_asin();
            if m32.abs() < LIMIT {
                [x, (-m31).js_atan2(m33), (-m12).js_atan2(m22)]
            } else {
                [x, 0.0, m21.js_atan2(m11)]
            }
        }
        EulerOrder::Zyx => {
            let y = (-cl(m31)).js_asin();
            if m31.abs() < LIMIT {
                [m32.js_atan2(m33), y, m21.js_atan2(m11)]
            } else {
                [0.0, y, (-m12).js_atan2(m22)]
            }
        }
        EulerOrder::Yzx => {
            let z = cl(m21).js_asin();
            if m21.abs() < LIMIT {
                [(-m23).js_atan2(m22), (-m31).js_atan2(m11), z]
            } else {
                [0.0, m13.js_atan2(m33), z]
            }
        }
        EulerOrder::Xzy => {
            let z = (-cl(m12)).js_asin();
            if m12.abs() < LIMIT {
                [m32.js_atan2(m22), m13.js_atan2(m11), z]
            } else {
                [(-m23).js_atan2(m33), 0.0, z]
            }
        }
    }
}

/// `Euler.reorder(to)` on angles in order `from`.
pub fn euler_reorder(e: Vec3, from: EulerOrder, to: EulerOrder) -> Vec3 {
    super::euler_from_quat(super::quat_from_euler(e, from), to)
}

// ---- Matrix3 ----

/// Cell `i` (column-major) of `a × b` for N×N matrices: three.js's sum,
/// `a[row] * b[col * N]` first, then left to right. With `i` a constant, as
/// in `m3_multiply` / `m4_multiply_impl`, it inlines to N products and adds;
/// the `array::from_fn` and `k` loop this replaced stayed a call and a loop
/// in the size-tuned wasm build.
#[inline(always)]
fn mat_cell<const N: usize, const NN: usize>(a: &[f64; NN], b: &[f64; NN], i: usize) -> f64 {
    let (c, r) = (i / N * N, i % N);
    let mut s = a[r] * b[c];
    lanes!(N - 1, k => s += a[(k + 1) * N + r] * b[c + k + 1]);
    s
}

/// `multiplyMatrices(a, b)`: `a × b`.
#[inline(always)]
pub fn m3_multiply(a: &Mat3, b: &Mat3) -> Mat3 {
    // No closure here: at opt-level "z" one stays out of line, a call per cell.
    #[rustfmt::skip]
    let m = [
        mat_cell::<3, 9>(a, b, 0), mat_cell::<3, 9>(a, b, 1), mat_cell::<3, 9>(a, b, 2),
        mat_cell::<3, 9>(a, b, 3), mat_cell::<3, 9>(a, b, 4), mat_cell::<3, 9>(a, b, 5),
        mat_cell::<3, 9>(a, b, 6), mat_cell::<3, 9>(a, b, 7), mat_cell::<3, 9>(a, b, 8),
    ];
    m
}
#[inline(always)]
pub fn m3_multiply_scalar(m: &Mat3, s: f64) -> Mat3 {
    let [a, b, c, d, e, f, g, h, i] = *m;
    [
        a * s,
        b * s,
        c * s,
        d * s,
        e * s,
        f * s,
        g * s,
        h * s,
        i * s,
    ]
}
#[inline(always)]
pub fn m3_determinant(te: &Mat3) -> f64 {
    let [a, b, c, d, e, f, g, h, i] = *te;
    a * e * i - a * f * h - b * d * i + b * f * g + c * d * h - c * e * g
}

/// `Matrix3.equals` / `Matrix4.equals`: element by element as `===` compares
/// them (`NaN` equals nothing, `-0` equals `0`).
pub fn elements_equal<const N: usize>(a: &[f64; N], b: &[f64; N]) -> bool {
    a.iter().zip(b).all(|(x, y)| x == y)
}
/// `invert`: the zero matrix when singular, as three.js.
#[inline(always)]
pub fn m3_invert(te: &Mat3) -> Mat3 {
    let [n11, n21, n31, n12, n22, n32, n13, n23, n33] = *te;
    let t11 = n33 * n22 - n32 * n23;
    let t12 = n32 * n13 - n33 * n12;
    let t13 = n23 * n12 - n22 * n13;
    let det = n11 * t11 + n21 * t12 + n31 * t13;
    if det == 0.0 {
        return [0.0; 9];
    }
    let d = 1.0 / det;
    [
        t11 * d,
        (n31 * n23 - n33 * n21) * d,
        (n32 * n21 - n31 * n22) * d,
        t12 * d,
        (n33 * n11 - n31 * n13) * d,
        (n31 * n12 - n32 * n11) * d,
        t13 * d,
        (n21 * n13 - n23 * n11) * d,
        (n22 * n11 - n21 * n12) * d,
    ]
}
#[inline(always)]
pub fn m3_transpose(m: &Mat3) -> Mat3 {
    [m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]]
}
/// `setFromMatrix4`: the upper 3×3.
#[inline(always)]
pub fn m3_from_m4(m: &Mat4) -> Mat3 {
    [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]]
}
pub fn m3_uv_transform(
    tx: f64,
    ty: f64,
    sx: f64,
    sy: f64,
    rotation: f64,
    cx: f64,
    cy: f64,
) -> Mat3 {
    let c = rotation.js_cos();
    let s = rotation.js_sin();
    [
        sx * c,
        -sy * s,
        0.0,
        sx * s,
        sy * c,
        0.0,
        -sx * (c * cx + s * cy) + cx + tx,
        -sy * (-s * cx + c * cy) + cy + ty,
        1.0,
    ]
}
#[inline(always)]
pub fn m3_make_rotation(theta: f64) -> Mat3 {
    let c = theta.js_cos();
    let s = theta.js_sin();
    [c, s, 0.0, -s, c, 0.0, 0.0, 0.0, 1.0]
}
/// `scale(sx, sy)`: premultiplied by a scale matrix.
#[inline(always)]
pub fn m3_scale(m: &Mat3, sx: f64, sy: f64) -> Mat3 {
    m3_multiply(&[sx, 0.0, 0.0, 0.0, sy, 0.0, 0.0, 0.0, 1.0], m)
}
/// `rotate(theta)`: premultiplied by a rotation of `-theta`.
#[inline(always)]
pub fn m3_rotate(m: &Mat3, theta: f64) -> Mat3 {
    m3_multiply(&m3_make_rotation(-theta), m)
}
/// `translate(tx, ty)`: premultiplied by a translation.
#[inline(always)]
pub fn m3_translate(m: &Mat3, tx: f64, ty: f64) -> Mat3 {
    m3_multiply(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx, ty, 1.0], m)
}

// ---- Matrix4 ----

/// Row-major rows, as `Matrix4.set`.
#[inline(always)]
fn m4_rows(r: [[f64; 4]; 4]) -> Mat4 {
    let [[a0, a1, a2, a3], [b0, b1, b2, b3], [c0, c1, c2, c3], [d0, d1, d2, d3]] = r;
    [
        a0, b0, c0, d0, a1, b1, c1, d1, a2, b2, c2, d2, a3, b3, c3, d3,
    ]
}

#[inline(always)]
pub(super) fn m4_compose_impl(p: Vec3, q: Quat, s: Vec3) -> Mat4 {
    let [x, y, z, w] = q;
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let (xx, xy, xz) = (x * x2, x * y2, x * z2);
    let (yy, yz, zz) = (y * y2, y * z2, z * z2);
    let (wx, wy, wz) = (w * x2, w * y2, w * z2);
    let [sx, sy, sz] = s;
    [
        (1.0 - (yy + zz)) * sx,
        (xy + wz) * sx,
        (xz - wy) * sx,
        0.0,
        (xy - wz) * sy,
        (1.0 - (xx + zz)) * sy,
        (yz + wx) * sy,
        0.0,
        (xz + wy) * sz,
        (yz - wx) * sz,
        (1.0 - (xx + yy)) * sz,
        0.0,
        p[0],
        p[1],
        p[2],
        1.0,
    ]
}

#[inline(always)]
pub(super) fn m4_decompose_impl(m: &Mat4) -> (Vec3, Quat, Vec3) {
    let [mut sx, sy, sz] = v3_from_matrix_scale(m);
    if m4_determinant(m) < 0.0 {
        sx = -sx;
    }
    let (inv_sx, inv_sy, inv_sz) = (1.0 / sx, 1.0 / sy, 1.0 / sz);
    // Only the upper 3×3 is read by `quat_from_m4`.
    #[rustfmt::skip]
    let r = [
        m[0] * inv_sx, m[1] * inv_sx, m[2] * inv_sx, 0.0,
        m[4] * inv_sy, m[5] * inv_sy, m[6] * inv_sy, 0.0,
        m[8] * inv_sz, m[9] * inv_sz, m[10] * inv_sz, 0.0,
        0.0, 0.0, 0.0, 0.0,
    ];
    ([m[12], m[13], m[14]], quat_from_m4(&r), [sx, sy, sz])
}

#[inline(always)]
pub(super) fn m4_multiply_impl(a: &Mat4, b: &Mat4) -> Mat4 {
    // As `m3_multiply`: the cells written out, no closure.
    #[rustfmt::skip]
    let m = [
        mat_cell::<4, 16>(a, b, 0), mat_cell::<4, 16>(a, b, 1), mat_cell::<4, 16>(a, b, 2), mat_cell::<4, 16>(a, b, 3),
        mat_cell::<4, 16>(a, b, 4), mat_cell::<4, 16>(a, b, 5), mat_cell::<4, 16>(a, b, 6), mat_cell::<4, 16>(a, b, 7),
        mat_cell::<4, 16>(a, b, 8), mat_cell::<4, 16>(a, b, 9), mat_cell::<4, 16>(a, b, 10), mat_cell::<4, 16>(a, b, 11),
        mat_cell::<4, 16>(a, b, 12), mat_cell::<4, 16>(a, b, 13), mat_cell::<4, 16>(a, b, 14), mat_cell::<4, 16>(a, b, 15),
    ];
    m
}

#[inline(always)]
pub fn m4_multiply_scalar(m: &Mat4, s: f64) -> Mat4 {
    let [a, b, c, d, e, f, g, h, i, j, k, l, n, o, p, q] = *m;
    [
        a * s,
        b * s,
        c * s,
        d * s,
        e * s,
        f * s,
        g * s,
        h * s,
        i * s,
        j * s,
        k * s,
        l * s,
        n * s,
        o * s,
        p * s,
        q * s,
    ]
}

#[inline(always)]
pub fn m4_determinant(e: &Mat4) -> f64 {
    let [n11, n21, n31, n41, n12, n22, n32, n42, n13, n23, n33, n43, n14, n24, n34, n44] = *e;
    n41 * (n14 * n23 * n32 - n13 * n24 * n32 - n14 * n22 * n33 + n12 * n24 * n33 + n13 * n22 * n34
        - n12 * n23 * n34)
        + n42
            * (n11 * n23 * n34 - n11 * n24 * n33 + n14 * n21 * n33 - n13 * n21 * n34
                + n13 * n24 * n31
                - n14 * n23 * n31)
        + n43
            * (n11 * n24 * n32 - n11 * n22 * n34 - n14 * n21 * n32
                + n12 * n21 * n34
                + n14 * n22 * n31
                - n12 * n24 * n31)
        + n44
            * (-n13 * n22 * n31 - n11 * n23 * n32 + n11 * n22 * n33 + n13 * n21 * n32
                - n12 * n21 * n33
                + n12 * n23 * n31)
}

#[inline(always)]
pub(super) fn m4_invert_impl(m: &Mat4) -> Mat4 {
    let [n11, n21, n31, n41, n12, n22, n32, n42, n13, n23, n33, n43, n14, n24, n34, n44] = *m;
    let t11 =
        n23 * n34 * n42 - n24 * n33 * n42 + n24 * n32 * n43 - n22 * n34 * n43 - n23 * n32 * n44
            + n22 * n33 * n44;
    let t12 =
        n14 * n33 * n42 - n13 * n34 * n42 - n14 * n32 * n43 + n12 * n34 * n43 + n13 * n32 * n44
            - n12 * n33 * n44;
    let t13 =
        n13 * n24 * n42 - n14 * n23 * n42 + n14 * n22 * n43 - n12 * n24 * n43 - n13 * n22 * n44
            + n12 * n23 * n44;
    let t14 =
        n14 * n23 * n32 - n13 * n24 * n32 - n14 * n22 * n33 + n12 * n24 * n33 + n13 * n22 * n34
            - n12 * n23 * n34;
    let det = n11 * t11 + n21 * t12 + n31 * t13 + n41 * t14;
    if det == 0.0 {
        return [0.0; 16];
    }
    let d = 1.0 / det;
    [
        t11 * d,
        (n24 * n33 * n41 - n23 * n34 * n41 - n24 * n31 * n43 + n21 * n34 * n43 + n23 * n31 * n44
            - n21 * n33 * n44)
            * d,
        (n22 * n34 * n41 - n24 * n32 * n41 + n24 * n31 * n42 - n21 * n34 * n42 - n22 * n31 * n44
            + n21 * n32 * n44)
            * d,
        (n23 * n32 * n41 - n22 * n33 * n41 - n23 * n31 * n42 + n21 * n33 * n42 + n22 * n31 * n43
            - n21 * n32 * n43)
            * d,
        t12 * d,
        (n13 * n34 * n41 - n14 * n33 * n41 + n14 * n31 * n43 - n11 * n34 * n43 - n13 * n31 * n44
            + n11 * n33 * n44)
            * d,
        (n14 * n32 * n41 - n12 * n34 * n41 - n14 * n31 * n42 + n11 * n34 * n42 + n12 * n31 * n44
            - n11 * n32 * n44)
            * d,
        (n12 * n33 * n41 - n13 * n32 * n41 + n13 * n31 * n42 - n11 * n33 * n42 - n12 * n31 * n43
            + n11 * n32 * n43)
            * d,
        t13 * d,
        (n14 * n23 * n41 - n13 * n24 * n41 - n14 * n21 * n43 + n11 * n24 * n43 + n13 * n21 * n44
            - n11 * n23 * n44)
            * d,
        (n12 * n24 * n41 - n14 * n22 * n41 + n14 * n21 * n42 - n11 * n24 * n42 - n12 * n21 * n44
            + n11 * n22 * n44)
            * d,
        (n13 * n22 * n41 - n12 * n23 * n41 - n13 * n21 * n42 + n11 * n23 * n42 + n12 * n21 * n43
            - n11 * n22 * n43)
            * d,
        t14 * d,
        (n13 * n24 * n31 - n14 * n23 * n31 + n14 * n21 * n33 - n11 * n24 * n33 - n13 * n21 * n34
            + n11 * n23 * n34)
            * d,
        (n14 * n22 * n31 - n12 * n24 * n31 - n14 * n21 * n32 + n11 * n24 * n32 + n12 * n21 * n34
            - n11 * n22 * n34)
            * d,
        (n12 * n23 * n31 - n13 * n22 * n31 + n13 * n21 * n32 - n11 * n23 * n32 - n12 * n21 * n33
            + n11 * n22 * n33)
            * d,
    ]
}

/// `makeRotationFromQuaternion`: `compose(0, q, 1)`.
#[inline(always)]
pub fn m4_from_quat(q: Quat) -> Mat4 {
    m4_compose_impl([0.0; 3], q, [1.0; 3])
}

/// `makeRotationFromEuler`.
#[inline(always)]
pub fn m4_from_euler(r: Vec3, order: EulerOrder) -> Mat4 {
    let (a, b) = (r[0].js_cos(), r[0].js_sin());
    let (c, d) = (r[1].js_cos(), r[1].js_sin());
    let (e, f) = (r[2].js_cos(), r[2].js_sin());
    let mut te = [0.0; 16];
    match order {
        EulerOrder::Xyz => {
            let (ae, af, be, bf) = (a * e, a * f, b * e, b * f);
            [te[0], te[4], te[8]] = [c * e, -c * f, d];
            [te[1], te[5], te[9]] = [af + be * d, ae - bf * d, -b * c];
            [te[2], te[6], te[10]] = [bf - ae * d, be + af * d, a * c];
        }
        EulerOrder::Yxz => {
            let (ce, cf, de, df) = (c * e, c * f, d * e, d * f);
            [te[0], te[4], te[8]] = [ce + df * b, de * b - cf, a * d];
            [te[1], te[5], te[9]] = [a * f, a * e, -b];
            [te[2], te[6], te[10]] = [cf * b - de, df + ce * b, a * c];
        }
        EulerOrder::Zxy => {
            let (ce, cf, de, df) = (c * e, c * f, d * e, d * f);
            [te[0], te[4], te[8]] = [ce - df * b, -a * f, de + cf * b];
            [te[1], te[5], te[9]] = [cf + de * b, a * e, df - ce * b];
            [te[2], te[6], te[10]] = [-a * d, b, a * c];
        }
        EulerOrder::Zyx => {
            let (ae, af, be, bf) = (a * e, a * f, b * e, b * f);
            [te[0], te[4], te[8]] = [c * e, be * d - af, ae * d + bf];
            [te[1], te[5], te[9]] = [c * f, bf * d + ae, af * d - be];
            [te[2], te[6], te[10]] = [-d, b * c, a * c];
        }
        EulerOrder::Yzx => {
            let (ac, ad, bc, bd) = (a * c, a * d, b * c, b * d);
            [te[0], te[4], te[8]] = [c * e, bd - ac * f, bc * f + ad];
            [te[1], te[5], te[9]] = [f, a * e, -b * e];
            [te[2], te[6], te[10]] = [-d * e, ad * f + bc, ac - bd * f];
        }
        EulerOrder::Xzy => {
            let (ac, ad, bc, bd) = (a * c, a * d, b * c, b * d);
            [te[0], te[4], te[8]] = [c * e, -f, d * e];
            [te[1], te[5], te[9]] = [ac * f + bd, a * e, ad * f - bc];
            [te[2], te[6], te[10]] = [bc * f - ad, b * e, bd * f + ac];
        }
    }
    te[15] = 1.0;
    te
}

#[inline(always)]
pub(super) fn m4_look_at_impl(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
    let mut z = vec_sub(eye, target);
    if vec_length_sq(z) == 0.0 {
        z[2] = 1.0;
    }
    z = vec_normalize(z);
    let mut x = v3_cross(up, z);
    if vec_length_sq(x) == 0.0 {
        if up[2].abs() == 1.0 {
            z[0] += 0.0001;
        } else {
            z[2] += 0.0001;
        }
        z = vec_normalize(z);
        x = v3_cross(up, z);
    }
    x = vec_normalize(x);
    let y = v3_cross(z, x);
    [
        x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

#[inline(always)]
pub fn m4_extract_rotation(me: &Mat4) -> Mat4 {
    let [lx, ly, lz] = v3_from_matrix_scale(me);
    let (sx, sy, sz) = (1.0 / lx, 1.0 / ly, 1.0 / lz);
    #[rustfmt::skip]
    let te = [
        me[0] * sx, me[1] * sx, me[2] * sx, 0.0,
        me[4] * sy, me[5] * sy, me[6] * sy, 0.0,
        me[8] * sz, me[9] * sz, me[10] * sz, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    te
}

/// `scale(v)`: columns 0–2 times `v`'s components.
#[inline(always)]
pub fn m4_scale(m: &Mat4, v: Vec3) -> Mat4 {
    let [x, y, z] = v;
    #[rustfmt::skip]
    let te = [
        m[0] * x, m[1] * x, m[2] * x, m[3] * x,
        m[4] * y, m[5] * y, m[6] * y, m[7] * y,
        m[8] * z, m[9] * z, m[10] * z, m[11] * z,
        m[12], m[13], m[14], m[15],
    ];
    te
}

#[inline(always)]
pub fn m4_max_scale_on_axis(te: &Mat4) -> f64 {
    let x = te[0] * te[0] + te[1] * te[1] + te[2] * te[2];
    let y = te[4] * te[4] + te[5] * te[5] + te[6] * te[6];
    let z = te[8] * te[8] + te[9] * te[9] + te[10] * te[10];
    js_max(js_max(x, y), z).sqrt()
}

pub fn m4_make_rotation_x(theta: f64) -> Mat4 {
    let (c, s) = (theta.js_cos(), theta.js_sin());
    m4_rows([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, -s, 0.0],
        [0.0, s, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}
pub fn m4_make_rotation_y(theta: f64) -> Mat4 {
    let (c, s) = (theta.js_cos(), theta.js_sin());
    m4_rows([
        [c, 0.0, s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}
pub fn m4_make_rotation_z(theta: f64) -> Mat4 {
    let (c, s) = (theta.js_cos(), theta.js_sin());
    m4_rows([
        [c, -s, 0.0, 0.0],
        [s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}
pub fn m4_make_rotation_axis(axis: Vec3, angle: f64) -> Mat4 {
    let c = angle.js_cos();
    let s = angle.js_sin();
    let t = 1.0 - c;
    let [x, y, z] = axis;
    let (tx, ty) = (t * x, t * y);
    m4_rows([
        [tx * x + c, tx * y - s * z, tx * z + s * y, 0.0],
        [tx * y + s * z, ty * y + c, ty * z - s * x, 0.0],
        [tx * z - s * y, ty * z + s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}
/// `makePerspective(left, right, top, bottom, near, far)`, WebGL clip space.
pub fn m4_make_perspective(
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    near: f64,
    far: f64,
) -> Mat4 {
    let x = 2.0 * near / (right - left);
    let y = 2.0 * near / (top - bottom);
    let a = (right + left) / (right - left);
    let b = (top + bottom) / (top - bottom);
    let c = -(far + near) / (far - near);
    let d = (-2.0 * far * near) / (far - near);
    m4_rows([
        [x, 0.0, a, 0.0],
        [0.0, y, b, 0.0],
        [0.0, 0.0, c, d],
        [0.0, 0.0, -1.0, 0.0],
    ])
}
/// The shim's own `makePerspective(fovDegrees, aspect, near, far)` form.
pub fn m4_make_perspective_fov(fov: f64, aspect: f64, near: f64, far: f64) -> Mat4 {
    let f = 1.0 / (fov * 0.5 * PI / 180.0).js_tan();
    m4_rows([
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [
            0.0,
            0.0,
            (far + near) / (near - far),
            (2.0 * far * near) / (near - far),
        ],
        [0.0, 0.0, -1.0, 0.0],
    ])
}
/// `makeOrthographic`, WebGL clip space.
pub fn m4_make_orthographic(
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    near: f64,
    far: f64,
) -> Mat4 {
    let w = 1.0 / (right - left);
    let h = 1.0 / (top - bottom);
    let p = 1.0 / (far - near);
    let x = (right + left) * w;
    let y = (top + bottom) * h;
    let z = (far + near) * p;
    m4_rows([
        [2.0 * w, 0.0, 0.0, -x],
        [0.0, 2.0 * h, 0.0, -y],
        [0.0, 0.0, -2.0 * p, -z],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

// ---- MathUtils ----

#[inline(always)]
pub fn mathutils_clamp(value: f64, min: f64, max: f64) -> f64 {
    js_max(min, js_min(max, value))
}
pub fn mathutils_euclidean_modulo(n: f64, m: f64) -> f64 {
    ((n % m) + m) % m
}
pub fn mathutils_map_linear(x: f64, a1: f64, a2: f64, b1: f64, b2: f64) -> f64 {
    b1 + (x - a1) * (b2 - b1) / (a2 - a1)
}
pub fn mathutils_inverse_lerp(x: f64, y: f64, value: f64) -> f64 {
    if x != y {
        (value - x) / (y - x)
    } else {
        0.0
    }
}
pub fn mathutils_lerp(x: f64, y: f64, t: f64) -> f64 {
    (1.0 - t) * x + t * y
}
pub fn mathutils_damp(x: f64, y: f64, lambda: f64, dt: f64) -> f64 {
    mathutils_lerp(x, y, 1.0 - (-lambda * dt).js_exp())
}
pub fn mathutils_pingpong(x: f64, length: f64) -> f64 {
    length - (mathutils_euclidean_modulo(x, length * 2.0) - length).abs()
}
pub fn mathutils_smoothstep(x: f64, min: f64, max: f64) -> f64 {
    if x <= min {
        return 0.0;
    }
    if x >= max {
        return 1.0;
    }
    let x = (x - min) / (max - min);
    x * x * (3.0 - 2.0 * x)
}
pub fn mathutils_smootherstep(x: f64, min: f64, max: f64) -> f64 {
    if x <= min {
        return 0.0;
    }
    if x >= max {
        return 1.0;
    }
    let x = (x - min) / (max - min);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}
/// `randInt(low, high)`, given its `Math.random()` draw.
pub fn mathutils_rand_int(low: f64, high: f64, u: f64) -> f64 {
    low + (u * (high - low + 1.0)).floor()
}
pub fn mathutils_rand_float(low: f64, high: f64, u: f64) -> f64 {
    low + u * (high - low)
}
pub fn mathutils_rand_float_spread(range: f64, u: f64) -> f64 {
    range * (0.5 - u)
}
pub fn mathutils_deg_to_rad(degrees: f64) -> f64 {
    degrees * (PI / 180.0)
}
pub fn mathutils_rad_to_deg(radians: f64) -> f64 {
    radians * (180.0 / PI)
}
pub fn mathutils_is_power_of_two(value: f64) -> bool {
    (to_int32(value) & to_int32(value - 1.0)) == 0 && value != 0.0
}
pub fn mathutils_ceil_power_of_two(value: f64) -> f64 {
    2f64.js_powf((value.js_ln() / std::f64::consts::LN_2).ceil())
}
pub fn mathutils_floor_power_of_two(value: f64) -> f64 {
    2f64.js_powf((value.js_ln() / std::f64::consts::LN_2).floor())
}

/// The orders `setQuaternionFromProperEuler` takes, numbered as the shim passes them.
pub const PROPER_EULER_ORDERS: [&str; 6] = ["XYX", "YZY", "ZXZ", "XZX", "YXY", "ZYZ"];

/// `setQuaternionFromProperEuler(q, a, b, c, PROPER_EULER_ORDERS[order])`;
/// `None` for an unknown order (three.js warns and leaves `q`).
pub fn mathutils_quat_from_proper_euler(a: f64, b: f64, c: f64, order: u32) -> Option<Quat> {
    let (c2, s2) = ((b / 2.0).js_cos(), (b / 2.0).js_sin());
    let (c13, s13) = (((a + c) / 2.0).js_cos(), ((a + c) / 2.0).js_sin());
    let (c1_3, s1_3) = (((a - c) / 2.0).js_cos(), ((a - c) / 2.0).js_sin());
    let (c3_1, s3_1) = (((c - a) / 2.0).js_cos(), ((c - a) / 2.0).js_sin());
    Some(match order {
        0 => [c2 * s13, s2 * c1_3, s2 * s1_3, c2 * c13],
        1 => [s2 * s1_3, c2 * s13, s2 * c1_3, c2 * c13],
        2 => [s2 * c1_3, s2 * s1_3, c2 * s13, c2 * c13],
        3 => [c2 * s13, s2 * s3_1, s2 * c3_1, c2 * c13],
        4 => [s2 * c3_1, c2 * s13, s2 * s3_1, c2 * c13],
        5 => [s2 * s3_1, s2 * c3_1, c2 * s13, c2 * c13],
        _ => return None,
    })
}

/// Full-scale values of `MathUtils.normalize` / `denormalize`'s array types,
/// numbered as the shim passes them: Float32, Uint32, Uint16, Uint8, Int32,
/// Int16, Int8.
const ARRAY_MAX: [f64; 7] = [
    1.0,
    4294967295.0,
    65535.0,
    255.0,
    2147483647.0,
    32767.0,
    127.0,
];

/// `normalize(value, array)` for array kind `kind`; NaN for an unknown kind.
pub fn mathutils_normalize(value: f64, kind: u32) -> f64 {
    match kind {
        0 => value,
        1..=6 => js_round(value * ARRAY_MAX[kind as usize]),
        _ => f64::NAN,
    }
}
/// `denormalize(value, array)` for array kind `kind`; NaN for an unknown kind.
pub fn mathutils_denormalize(value: f64, kind: u32) -> f64 {
    match kind {
        0 => value,
        1..=3 => value / ARRAY_MAX[kind as usize],
        4..=6 => js_max(value / ARRAY_MAX[kind as usize], -1.0),
        _ => f64::NAN,
    }
}

thread_local! {
    /// three.js's module-level `_seed` for `seededRandom`.
    static SEED: Cell<f64> = const { Cell::new(1234567.0) };
    /// SplitMix64 state for `generateUUID`, seeded once from `Math.random()`.
    static UUID_STATE: Cell<u64> = const { Cell::new(0) };
}

/// `seededRandom(s)`: three.js's mulberry32 with its running `_seed`.
pub fn mathutils_seeded_random(s: Option<f64>) -> f64 {
    SEED.with(|seed| {
        if let Some(s) = s {
            seed.set(s);
        }
        let t = seed.get() + 1831565813.0; // 0x6D2B79F5
        seed.set(t);
        let t = to_int32(t);
        let t = (t ^ ((t as u32) >> 15) as i32).wrapping_mul(t | 1);
        let m = (t ^ ((t as u32) >> 7) as i32).wrapping_mul(t | 61);
        let t = t ^ to_int32(t as f64 + m as f64);
        (t ^ ((t as u32) >> 14) as i32) as u32 as f64 / 4294967296.0
    })
}

/// Seeds `generateUUID`'s generator (the glue passes one `Math.random()`).
pub fn mathutils_seed_uuid(seed: f64) {
    UUID_STATE.with(|s| s.set(seed.to_bits()));
}

fn splitmix64() -> u64 {
    UUID_STATE.with(|s| {
        let x = s.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
        s.set(x);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    })
}

/// `generateUUID`: three.js's layout (version 4, variant 10), lower case.
pub fn mathutils_generate_uuid() -> String {
    let (a, b) = (splitmix64(), splitmix64());
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.to_le_bytes());
    bytes[8..].copy_from_slice(&b.to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut s = String::with_capacity(36);
    for (i, b) in bytes.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap());
        s.push(char::from_digit((b & 15) as u32, 16).unwrap());
    }
    s
}
