//! Three-vectors in `f64`, as plain arrays.
//!
//! The build works in double precision throughout — quadrics square
//! distances and then subtract them, and a sphere that must provably contain
//! another cannot afford to lose its last bit — and only rounds to `f32` at
//! the point where a number is written into the output.

pub(crate) type P3 = [f64; 3];

#[inline]
pub(crate) fn from_f32(p: [f32; 3]) -> P3 {
    [p[0] as f64, p[1] as f64, p[2] as f64]
}

#[inline]
pub(crate) fn to_f32(p: P3) -> [f32; 3] {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

#[inline]
pub(crate) fn add(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub(crate) fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub(crate) fn scale(a: P3, s: f64) -> P3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
pub(crate) fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub(crate) fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub(crate) fn len_sq(a: P3) -> f64 {
    dot(a, a)
}

#[inline]
pub(crate) fn len(a: P3) -> f64 {
    len_sq(a).sqrt()
}

#[inline]
pub(crate) fn dist(a: P3, b: P3) -> f64 {
    len(sub(a, b))
}

/// The unit vector along `a`, or zero when `a` has no direction to speak of.
#[inline]
pub(crate) fn normalize(a: P3) -> P3 {
    let l = len(a);
    if l > 1e-300 {
        scale(a, 1.0 / l)
    } else {
        [0.0; 3]
    }
}

/// The smallest `f32` that is not below `x`. Radii and errors are rounded
/// this way so that a bound stays a bound after it is stored.
#[inline]
pub(crate) fn round_up(x: f64) -> f32 {
    let r = x as f32;
    if (r as f64) < x {
        r.next_up()
    } else {
        r
    }
}
