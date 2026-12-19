//! Lossy number encodings: floats on a fixed grid, and unit quaternions as
//! their three smallest components.
//!
//! These are the pure functions; [`BitWriter`](crate::BitWriter) and
//! [`BitReader`](crate::BitReader) wrap them.

use threers_math::Quaternion;

/// The largest code a `bits`-wide field holds. `bits` over 32 counts as 32.
pub fn max_code(bits: u32) -> u32 {
    match bits.min(32) {
        0 => 0,
        32 => u32::MAX,
        b => (1u32 << b) - 1,
    }
}

/// `value` as one of `2^bits` evenly spaced codes across `[min, max]`,
/// both ends included, so `min` and `max` themselves survive exactly.
///
/// Values outside the range are clamped to it and a NaN becomes `min`. The
/// worst error for a value inside the range is half a step, a step being
/// `(max - min) / (2^bits - 1)`: 16 bits over a kilometre is 7.6 mm.
/// An empty range, or zero bits, has the single code 0.
pub fn quantize(value: f32, min: f32, max: f32, bits: u32) -> u32 {
    let top = max_code(bits);
    let span = max as f64 - min as f64;
    // The comparison is written to be false for a NaN bound too.
    if top == 0 || span.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return 0;
    }
    let t = (value as f64 - min as f64) / span;
    if t.is_nan() {
        return 0;
    }
    // In f64 so that a 32-bit code is still exact; the cast saturates.
    (t.clamp(0.0, 1.0) * top as f64).round() as u32
}

/// The value a code stands for. Codes over the field's largest are clamped.
pub fn dequantize(code: u32, min: f32, max: f32, bits: u32) -> f32 {
    let top = max_code(bits);
    let span = max as f64 - min as f64;
    if top == 0 || span.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return min;
    }
    let t = code.min(top) as f64 / top as f64;
    (min as f64 + t * span) as f32
}

/// The largest magnitude a component other than the largest can have in a
/// unit quaternion: with two components equal and the rest zero, 1/sqrt(2).
const SMALL_LIMIT: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Half the codes a component uses: the code that stands for zero. A field
/// of `bits` bits has an even number of codes, so a grid with zero exactly
/// in the middle leaves the top one unused. That is the price of the
/// identity, and every rotation about a single axis, having components that
/// are exactly zero and stay exactly zero.
fn zero_code(bits: u32) -> u32 {
    max_code(bits) / 2
}

fn pack_component(value: f32, bits: u32) -> u32 {
    let zero = zero_code(bits) as f64;
    let t = (value as f64 / SMALL_LIMIT as f64).clamp(-1.0, 1.0);
    (zero + (t * zero).round()) as u32
}

fn unpack_component(code: u32, bits: u32) -> f32 {
    let zero = zero_code(bits);
    if zero == 0 {
        return 0.0;
    }
    let offset = code.min(2 * zero) as f64 - zero as f64;
    (offset / zero as f64 * SMALL_LIMIT as f64) as f32
}

/// A rotation as the index of its largest component and the other three,
/// quantised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmallestThree {
    /// Which of x, y, z, w (0 to 3) was dropped.
    pub largest: u8,
    /// The remaining components in x, y, z, w order, each a code on a grid
    /// across `[-1/sqrt(2), 1/sqrt(2)]` that has zero on it.
    pub codes: [u32; 3],
}

/// Packs a rotation into its three smallest components.
///
/// A unit quaternion has one degree of freedom fewer than its four numbers:
/// any one component is the square root of what the others leave. Dropping
/// the *largest* keeps that square root well conditioned, and since `q` and
/// `-q` are the same rotation the dropped one can always be made positive,
/// so its sign costs nothing. What is left lies in `[-1/sqrt(2), 1/sqrt(2)]`,
/// a range 30% narrower than `[-1, 1]`.
///
/// Each kept component is off by at most half a step, a step being
/// `sqrt(2) / (2^bits - 2)`, and the rotation as a whole by at most
/// `2 sqrt(3)` steps of angle: 0.27 degrees at 10 bits, 0.0043 at 16.
///
/// The input is normalised first; a zero or non-finite quaternion is sent as
/// the identity.
pub fn pack_quaternion(q: Quaternion, bits: u32) -> SmallestThree {
    let raw = [q.x, q.y, q.z, q.w];
    let len_sq: f32 = raw.iter().map(|v| v * v).sum();
    let c = if len_sq.is_finite() && len_sq > 0.0 {
        let inv = 1.0 / len_sq.sqrt();
        raw.map(|v| v * inv)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    };
    let mut largest = 0;
    for i in 1..4 {
        if c[i].abs() > c[largest].abs() {
            largest = i;
        }
    }
    let sign = if c[largest] < 0.0 { -1.0 } else { 1.0 };
    let mut codes = [0u32; 3];
    let mut k = 0;
    for (i, v) in c.iter().enumerate() {
        if i != largest {
            codes[k] = pack_component(v * sign, bits);
            k += 1;
        }
    }
    SmallestThree {
        largest: largest as u8,
        codes,
    }
}

/// The rotation a [`SmallestThree`] stands for, as a unit quaternion whose
/// dropped component is positive. An index over 3 is read as 3.
pub fn unpack_quaternion(packed: SmallestThree, bits: u32) -> Quaternion {
    let largest = packed.largest.min(3) as usize;
    let mut c = [0.0f32; 4];
    let mut sum = 0.0f32;
    let mut k = 0;
    for (i, slot) in c.iter_mut().enumerate() {
        if i != largest {
            let v = unpack_component(packed.codes[k], bits);
            *slot = v;
            sum += v * v;
            k += 1;
        }
    }
    // Three codes at the limit sum to 1.5; a real quaternion never gets there
    // but a hostile one can, and the square root must not see a negative.
    c[largest] = (1.0 - sum).max(0.0).sqrt();
    Quaternion::new(c[0], c[1], c[2], c[3]).normalize()
}
