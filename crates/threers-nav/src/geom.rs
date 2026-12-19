//! Plane geometry on the ground: everything here ignores y, which is how a
//! navigation mesh is laid out, and carries y along by interpolation.

use threers_math::Vector3;

/// Twice the signed area of a, b, c seen on the (x, z) plane: positive when
/// `c` is to the left of the direction a to b, with x drawn to the right
/// and z up.
pub(crate) fn cross_xz(a: Vector3, b: Vector3, c: Vector3) -> f32 {
    (b.x - a.x) * (c.z - a.z) - (b.z - a.z) * (c.x - a.x)
}

pub(crate) fn dist_xz_sq(a: Vector3, b: Vector3) -> f32 {
    let (dx, dz) = (b.x - a.x, b.z - a.z);
    dx * dx + dz * dz
}

pub(crate) fn dist_xz(a: Vector3, b: Vector3) -> f32 {
    dist_xz_sq(a, b).sqrt()
}

/// How far along the segment a to b, 0 to 1, the point nearest to `p` on
/// the ground plane is.
pub(crate) fn segment_param_xz(p: Vector3, a: Vector3, b: Vector3) -> f32 {
    let len_sq = dist_xz_sq(a, b);
    if len_sq <= 0.0 {
        return 0.0;
    }
    (((p.x - a.x) * (b.x - a.x) + (p.z - a.z) * (b.z - a.z)) / len_sq).clamp(0.0, 1.0)
}

pub(crate) fn is_finite(p: Vector3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}
