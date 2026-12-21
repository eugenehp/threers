//! Bindings for `crate::three_shim::math`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.
//!
//! Slots are doubles from the start of the scratch buffer. Unless a binding
//! says otherwise, the receiver sits at slot 0, its operand right after it
//! (a VectorN's at N, a Matrix3's at 9, a Matrix4's at 16), and the result
//! replaces the receiver at slot 0. Each returns its scalar result, or 0 when
//! the result went to the scratch buffer.
#![allow(non_snake_case)]

use super::shim_abi::{scratch, SCRATCH_LEN};
use crate::three_shim::math::*;
use wasm_bindgen::prelude::*;

// `rd` and `out` run in every binding, and the wasm build is size-tuned: left
// to itself it called them out of line, through a zero-filled stack copy, and
// even `s[o..]` stays a call there. As plain reads and writes of `[f64; N]`,
// inlined, a binding is its loads, its arithmetic and its stores.
#[inline(always)]
fn rd<const N: usize>(o: usize) -> [f64; N] {
    assert!(o + N <= SCRATCH_LEN);
    let at = (scratch() as *mut [f64; SCRATCH_LEN])
        .cast::<f64>()
        .wrapping_add(o);
    // SAFETY: in the buffer by the assert (constant in every binding), and an
    // `[f64; N]` is aligned as an `f64`.
    unsafe { at.cast::<[f64; N]>().read() }
}

/// Writes `v` at slot 0.
#[inline(always)]
fn out<const N: usize>(v: [f64; N]) -> f64 {
    const { assert!(N <= SCRATCH_LEN) };
    // SAFETY: as in `rd`.
    unsafe {
        (scratch() as *mut [f64; SCRATCH_LEN])
            .cast::<[f64; N]>()
            .write(v)
    };
    0.0
}

fn order(i: u32) -> EulerOrder {
    EulerOrder::from_index(i).unwrap_or_default()
}

/// Vector2/3/4 bindings from one body; `N` is the dimension, `a` the receiver
/// at 0, `b` the operand at N and `c` a third vector at 2N.
macro_rules! each_n {
    ([$a:ident $b:ident $c:ident] $($v2:ident $v3:ident $v4:ident ($($p:ident),*) $body:expr;)*) => {$(
        #[wasm_bindgen] pub fn $v2($($p: f64),*) -> f64 { each_n!(@ 2, $a $b $c, $body) }
        #[wasm_bindgen] pub fn $v3($($p: f64),*) -> f64 { each_n!(@ 3, $a $b $c, $body) }
        #[wasm_bindgen] pub fn $v4($($p: f64),*) -> f64 { each_n!(@ 4, $a $b $c, $body) }
    )*};
    (@ $n:literal, $a:ident $b:ident $c:ident, $body:expr) => {{
        const N: usize = $n;
        #[allow(unused_variables)]
        let ($a, $b, $c) = (rd::<N>(0), rd::<N>(N), rd::<N>(2 * N));
        $body
    }};
}

each_n! {
    [a b c]
    v2Add v3Add v4Add () out(vec_add(a, b));
    v2AddScalar v3AddScalar v4AddScalar (s) out(vec_add_scalar(a, s));
    v2AddScaledVector v3AddScaledVector v4AddScaledVector (s) out(vec_add_scaled(a, b, s));
    v2Sub v3Sub v4Sub () out(vec_sub(a, b));
    v2SubScalar v3SubScalar v4SubScalar (s) out(vec_sub_scalar(a, s));
    v2Multiply v3Multiply v4Multiply () out(vec_mul(a, b));
    v2MultiplyScalar v3MultiplyScalar v4MultiplyScalar (s) out(vec_mul_scalar(a, s));
    v2Divide v3Divide v4Divide () out(vec_div(a, b));
    v2DivideScalar v3DivideScalar v4DivideScalar (s) out(vec_div_scalar(a, s));
    v2Min v3Min v4Min () out(vec_min(a, b));
    v2Max v3Max v4Max () out(vec_max(a, b));
    v2Clamp v3Clamp v4Clamp () out(vec_clamp(a, b, c));
    v2ClampScalar v3ClampScalar v4ClampScalar (lo, hi) out(vec_clamp_scalar(a, lo, hi));
    v2ClampLength v3ClampLength v4ClampLength (lo, hi) out(vec_clamp_length(a, lo, hi));
    v2Floor v3Floor v4Floor () out(vec_floor(a));
    v2Ceil v3Ceil v4Ceil () out(vec_ceil(a));
    v2Round v3Round v4Round () out(vec_round(a));
    v2RoundToZero v3RoundToZero v4RoundToZero () out(vec_round_to_zero(a));
    v2Negate v3Negate v4Negate () out(vec_negate(a));
    v2Dot v3Dot v4Dot () vec_dot(a, b);
    v2LengthSq v3LengthSq v4LengthSq () vec_length_sq(a);
    v2Length v3Length v4Length () vec_length(a);
    v2ManhattanLength v3ManhattanLength v4ManhattanLength () vec_manhattan_length(a);
    v2Normalize v3Normalize v4Normalize () out(vec_normalize(a));
    v2SetLength v3SetLength v4SetLength (l) out(vec_set_length(a, l));
    v2Lerp v3Lerp v4Lerp (t) out(vec_lerp(a, b, t));
    v2DistanceTo v3DistanceTo v4DistanceTo () vec_distance_to(a, b);
    v2DistanceToSquared v3DistanceToSquared v4DistanceToSquared () vec_distance_to_squared(a, b);
    v2ManhattanDistanceTo v3ManhattanDistanceTo v4ManhattanDistanceTo () vec_manhattan_distance_to(a, b);
    v2AngleTo v3AngleTo v4AngleTo () vec_angle_to(a, b);
}

// ---- Vector2: v at 0 ----
#[wasm_bindgen]
pub fn v2Cross() -> f64 {
    v2_cross(rd(0), rd(2))
}
#[wasm_bindgen]
pub fn v2Angle() -> f64 {
    v2_angle(rd(0))
}
/// Matrix3 at 2.
#[wasm_bindgen]
pub fn v2ApplyMatrix3() -> f64 {
    out(v2_apply_m3(rd(0), &rd(2)))
}
/// Center at 2.
#[wasm_bindgen]
pub fn v2RotateAround(angle: f64) -> f64 {
    out(v2_rotate_around(rd(0), rd(2), angle))
}

// ---- Vector3: v at 0, operand at 3 ----
#[wasm_bindgen]
pub fn v3ApplyMatrix3() -> f64 {
    out(v3_apply_m3(rd(0), &rd(3)))
}
#[wasm_bindgen]
pub fn v3ApplyNormalMatrix() -> f64 {
    out(v3_apply_normal_matrix(rd(0), &rd(3)))
}
#[wasm_bindgen]
pub fn v3ApplyMatrix4() -> f64 {
    out(v3_apply_m4(rd(0), &rd(3)))
}
#[wasm_bindgen]
pub fn v3ApplyQuaternion() -> f64 {
    out(v3_apply_quat(rd(0), rd(3)))
}
/// Euler angles at 3.
#[wasm_bindgen]
pub fn v3ApplyEuler(o: u32) -> f64 {
    out(v3_apply_euler(rd(0), rd(3), order(o)))
}
/// Axis at 3.
#[wasm_bindgen]
pub fn v3ApplyAxisAngle(angle: f64) -> f64 {
    out(v3_apply_axis_angle(rd(0), rd(3), angle))
}
#[wasm_bindgen]
pub fn v3TransformDirection() -> f64 {
    out(v3_transform_direction(rd(0), &rd(3)))
}
/// `crossVectors(a@0, b@3)`.
#[wasm_bindgen]
pub fn v3Cross() -> f64 {
    out(v3_cross(rd(0), rd(3)))
}
#[wasm_bindgen]
pub fn v3ProjectOnVector() -> f64 {
    out(v3_project_on_vector(rd(0), rd(3)))
}
#[wasm_bindgen]
pub fn v3ProjectOnPlane() -> f64 {
    out(v3_project_on_plane(rd(0), rd(3)))
}
#[wasm_bindgen]
pub fn v3Reflect() -> f64 {
    out(v3_reflect(rd(0), rd(3)))
}
#[wasm_bindgen]
pub fn v3SetFromSphericalCoords(r: f64, phi: f64, theta: f64) -> f64 {
    out(v3_from_spherical_coords(r, phi, theta))
}
#[wasm_bindgen]
pub fn v3SetFromCylindricalCoords(r: f64, theta: f64, y: f64) -> f64 {
    out(v3_from_cylindrical_coords(r, theta, y))
}
/// Matrix4 at 0 in, vector at 0 out.
#[wasm_bindgen]
pub fn v3SetFromMatrixScale() -> f64 {
    out(v3_from_matrix_scale(&rd(0)))
}
#[wasm_bindgen]
pub fn v3RandomDirection(u1: f64, u2: f64) -> f64 {
    out(v3_random_direction(u1, u2))
}

// ---- Vector4 ----
/// Matrix4 at 4.
#[wasm_bindgen]
pub fn v4ApplyMatrix4() -> f64 {
    out(v4_apply_m4(rd(0), &rd(4)))
}
/// Quaternion at 0 in.
#[wasm_bindgen]
pub fn v4SetAxisAngleFromQuaternion() -> f64 {
    out(v4_axis_angle_from_quat(rd(0)))
}
/// Matrix4 at 0 in.
#[wasm_bindgen]
pub fn v4SetAxisAngleFromRotationMatrix() -> f64 {
    out(v4_axis_angle_from_m4(&rd(0)))
}

// ---- Quaternion: q at 0, a second quaternion at 4 ----
/// Euler angles at 0 in.
#[wasm_bindgen]
pub fn quatSetFromEuler(o: u32) -> f64 {
    out(quat_from_euler(rd(0), order(o)))
}
/// Axis at 0 in.
#[wasm_bindgen]
pub fn quatSetFromAxisAngle(angle: f64) -> f64 {
    out(quat_from_axis_angle(rd(0), angle))
}
/// Matrix4 at 0 in.
#[wasm_bindgen]
pub fn quatSetFromRotationMatrix() -> f64 {
    out(quat_from_m4(&rd(0)))
}
/// From at 0, to at 3.
#[wasm_bindgen]
pub fn quatSetFromUnitVectors() -> f64 {
    out(quat_from_unit_vectors(rd(0), rd(3)))
}
#[wasm_bindgen]
pub fn quatAngleTo() -> f64 {
    quat_angle_to(rd(0), rd(4))
}
#[wasm_bindgen]
pub fn quatRotateTowards(step: f64) -> f64 {
    out(quat_rotate_towards(rd(0), rd(4), step))
}
#[wasm_bindgen]
pub fn quatConjugate() -> f64 {
    out(quat_conjugate(rd(0)))
}
#[wasm_bindgen]
pub fn quatNormalize() -> f64 {
    out(quat_normalize(rd(0)))
}
/// `multiplyQuaternions(a@0, b@4)`.
#[wasm_bindgen]
pub fn quatMultiply() -> f64 {
    out(quat_multiply(rd(0), rd(4)))
}
#[wasm_bindgen]
pub fn quatSlerp(t: f64) -> f64 {
    out(quat_slerp(rd(0), rd(4), t))
}
#[wasm_bindgen]
pub fn quatSlerpFlat(t: f64) -> f64 {
    out(quat_slerp_flat(rd(0), rd(4), t))
}
#[wasm_bindgen]
pub fn quatRandom(u1: f64, u2: f64, u3: f64) -> f64 {
    out(quat_random(u1, u2, u3))
}

// ---- Euler: angles at 0 out ----
/// Matrix4 at 0 in.
#[wasm_bindgen]
pub fn eulerSetFromRotationMatrix(o: u32) -> f64 {
    out(euler_from_m4(&rd(0), order(o)))
}
/// Quaternion at 0 in.
#[wasm_bindgen]
pub fn eulerSetFromQuaternion(o: u32) -> f64 {
    out(euler_from_quat(rd(0), order(o)))
}
/// Angles at 0 in, in order `from`.
#[wasm_bindgen]
pub fn eulerReorder(from: u32, to: u32) -> f64 {
    out(euler_reorder(rd(0), order(from), order(to)))
}

// ---- Matrix3: m at 0, a second Matrix3 at 9 ----
/// `multiplyMatrices(a@0, b@9)`.
#[wasm_bindgen]
pub fn m3Multiply() -> f64 {
    out(m3_multiply(&rd(0), &rd(9)))
}
#[wasm_bindgen]
pub fn m3MultiplyScalar(s: f64) -> f64 {
    out(m3_multiply_scalar(&rd(0), s))
}
#[wasm_bindgen]
pub fn m3Determinant() -> f64 {
    m3_determinant(&rd(0))
}

#[wasm_bindgen]
pub fn m3Equals() -> bool {
    elements_equal::<9>(&rd(0), &rd(9))
}

#[wasm_bindgen]
pub fn m4Equals() -> bool {
    elements_equal::<16>(&rd(0), &rd(16))
}
#[wasm_bindgen]
pub fn m3Invert() -> f64 {
    out(m3_invert(&rd(0)))
}
/// Matrix4 at 0 in.
#[wasm_bindgen]
pub fn m3GetNormalMatrix() -> f64 {
    out(m3_normal_matrix(&rd(0)))
}
#[wasm_bindgen]
pub fn m3SetUvTransform(
    tx: f64,
    ty: f64,
    sx: f64,
    sy: f64,
    rotation: f64,
    cx: f64,
    cy: f64,
) -> f64 {
    out(m3_uv_transform(tx, ty, sx, sy, rotation, cx, cy))
}
#[wasm_bindgen]
pub fn m3MakeRotation(theta: f64) -> f64 {
    out(m3_make_rotation(theta))
}
#[wasm_bindgen]
pub fn m3Scale(sx: f64, sy: f64) -> f64 {
    out(m3_scale(&rd(0), sx, sy))
}
#[wasm_bindgen]
pub fn m3Rotate(theta: f64) -> f64 {
    out(m3_rotate(&rd(0), theta))
}
#[wasm_bindgen]
pub fn m3Translate(tx: f64, ty: f64) -> f64 {
    out(m3_translate(&rd(0), tx, ty))
}

// ---- Matrix4: m at 0, a second Matrix4 at 16 ----
/// `multiplyMatrices(a@0, b@16)`.
#[wasm_bindgen]
pub fn m4Multiply() -> f64 {
    out(m4_multiply(&rd(0), &rd(16)))
}
#[wasm_bindgen]
pub fn m4MultiplyScalar(s: f64) -> f64 {
    out(m4_multiply_scalar(&rd(0), s))
}
#[wasm_bindgen]
pub fn m4Determinant() -> f64 {
    m4_determinant(&rd(0))
}
#[wasm_bindgen]
pub fn m4Invert() -> f64 {
    out(m4_invert(&rd(0)))
}
/// Position at 0, quaternion at 3, scale at 7 in; matrix at 0 out.
#[wasm_bindgen]
pub fn m4Compose() -> f64 {
    out(m4_compose(rd(0), rd(3), rd(7)))
}
/// Matrix at 0 in; position at 0, quaternion at 3, scale at 7 out.
#[wasm_bindgen]
pub fn m4Decompose() -> f64 {
    let ([px, py, pz], [qx, qy, qz, qw], [sx, sy, sz]) = m4_decompose(&rd(0));
    out([px, py, pz, qx, qy, qz, qw, sx, sy, sz])
}
/// Quaternion at 0 in.
#[wasm_bindgen]
pub fn m4MakeRotationFromQuaternion() -> f64 {
    out(m4_from_quat(rd(0)))
}
/// Euler angles at 0 in.
#[wasm_bindgen]
pub fn m4MakeRotationFromEuler(o: u32) -> f64 {
    out(m4_from_euler(rd(0), order(o)))
}
/// Eye at 0, target at 3, up at 6 in; a matrix whose upper 3×3 is the result.
#[wasm_bindgen]
pub fn m4LookAt() -> f64 {
    out(m4_look_at(rd(0), rd(3), rd(6)))
}
#[wasm_bindgen]
pub fn m4ExtractRotation() -> f64 {
    out(m4_extract_rotation(&rd(0)))
}
/// Scale vector at 16.
#[wasm_bindgen]
pub fn m4Scale() -> f64 {
    out(m4_scale(&rd(0), rd(16)))
}
#[wasm_bindgen]
pub fn m4GetMaxScaleOnAxis() -> f64 {
    m4_max_scale_on_axis(&rd(0))
}
#[wasm_bindgen]
pub fn m4MakeRotationX(t: f64) -> f64 {
    out(m4_make_rotation_x(t))
}
#[wasm_bindgen]
pub fn m4MakeRotationY(t: f64) -> f64 {
    out(m4_make_rotation_y(t))
}
#[wasm_bindgen]
pub fn m4MakeRotationZ(t: f64) -> f64 {
    out(m4_make_rotation_z(t))
}
/// Axis at 0 in.
#[wasm_bindgen]
pub fn m4MakeRotationAxis(angle: f64) -> f64 {
    out(m4_make_rotation_axis(rd(0), angle))
}
#[wasm_bindgen]
pub fn m4MakePerspective(l: f64, r: f64, t: f64, b: f64, n: f64, f: f64) -> f64 {
    out(m4_make_perspective(l, r, t, b, n, f))
}
#[wasm_bindgen]
pub fn m4MakePerspectiveFov(fov: f64, aspect: f64, n: f64, f: f64) -> f64 {
    out(m4_make_perspective_fov(fov, aspect, n, f))
}
#[wasm_bindgen]
pub fn m4MakeOrthographic(l: f64, r: f64, t: f64, b: f64, n: f64, f: f64) -> f64 {
    out(m4_make_orthographic(l, r, t, b, n, f))
}

// ---- MathUtils: scalars ----
#[wasm_bindgen]
pub fn mathUtilsClamp(v: f64, lo: f64, hi: f64) -> f64 {
    mathutils_clamp(v, lo, hi)
}
#[wasm_bindgen]
pub fn mathUtilsEuclideanModulo(n: f64, m: f64) -> f64 {
    mathutils_euclidean_modulo(n, m)
}
#[wasm_bindgen]
pub fn mathUtilsMapLinear(x: f64, a1: f64, a2: f64, b1: f64, b2: f64) -> f64 {
    mathutils_map_linear(x, a1, a2, b1, b2)
}
#[wasm_bindgen]
pub fn mathUtilsInverseLerp(x: f64, y: f64, v: f64) -> f64 {
    mathutils_inverse_lerp(x, y, v)
}
#[wasm_bindgen]
pub fn mathUtilsLerp(x: f64, y: f64, t: f64) -> f64 {
    mathutils_lerp(x, y, t)
}
#[wasm_bindgen]
pub fn mathUtilsDamp(x: f64, y: f64, lambda: f64, dt: f64) -> f64 {
    mathutils_damp(x, y, lambda, dt)
}
#[wasm_bindgen]
pub fn mathUtilsPingpong(x: f64, length: f64) -> f64 {
    mathutils_pingpong(x, length)
}
#[wasm_bindgen]
pub fn mathUtilsSmoothstep(x: f64, lo: f64, hi: f64) -> f64 {
    mathutils_smoothstep(x, lo, hi)
}
#[wasm_bindgen]
pub fn mathUtilsSmootherstep(x: f64, lo: f64, hi: f64) -> f64 {
    mathutils_smootherstep(x, lo, hi)
}
#[wasm_bindgen]
pub fn mathUtilsRandInt(low: f64, high: f64, u: f64) -> f64 {
    mathutils_rand_int(low, high, u)
}
#[wasm_bindgen]
pub fn mathUtilsRandFloat(low: f64, high: f64, u: f64) -> f64 {
    mathutils_rand_float(low, high, u)
}
#[wasm_bindgen]
pub fn mathUtilsRandFloatSpread(range: f64, u: f64) -> f64 {
    mathutils_rand_float_spread(range, u)
}
#[wasm_bindgen]
pub fn mathUtilsDegToRad(d: f64) -> f64 {
    mathutils_deg_to_rad(d)
}
#[wasm_bindgen]
pub fn mathUtilsRadToDeg(r: f64) -> f64 {
    mathutils_rad_to_deg(r)
}
#[wasm_bindgen]
pub fn mathUtilsIsPowerOfTwo(v: f64) -> bool {
    mathutils_is_power_of_two(v)
}
#[wasm_bindgen]
pub fn mathUtilsCeilPowerOfTwo(v: f64) -> f64 {
    mathutils_ceil_power_of_two(v)
}
#[wasm_bindgen]
pub fn mathUtilsFloorPowerOfTwo(v: f64) -> f64 {
    mathutils_floor_power_of_two(v)
}
#[wasm_bindgen]
pub fn mathUtilsSeededRandom(s: Option<f64>) -> f64 {
    mathutils_seeded_random(s)
}
#[wasm_bindgen]
pub fn mathUtilsSeedUuid(seed: f64) {
    mathutils_seed_uuid(seed)
}
#[wasm_bindgen]
pub fn mathUtilsGenerateUuid() -> String {
    mathutils_generate_uuid()
}
/// Quaternion at 0 out; false (scratch untouched) for an unknown order.
#[wasm_bindgen]
pub fn mathUtilsSetQuaternionFromProperEuler(a: f64, b: f64, c: f64, o: u32) -> bool {
    mathutils_quat_from_proper_euler(a, b, c, o)
        .map(out)
        .is_some()
}
#[wasm_bindgen]
pub fn mathUtilsNormalize(v: f64, kind: u32) -> f64 {
    mathutils_normalize(v, kind)
}
#[wasm_bindgen]
pub fn mathUtilsDenormalize(v: f64, kind: u32) -> f64 {
    mathutils_denormalize(v, kind)
}
