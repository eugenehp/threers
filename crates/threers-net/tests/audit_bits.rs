//! The serializer against references the test builds for itself: a stream
//! kept as a vector of booleans, closed forms for sizes and error bounds.

use threers_math::{Quaternion, Rng};
use threers_net::{quant, BitError, BitReader, BitWriter};

/// One thing written to a stream, with the value to expect back.
#[derive(Debug, Clone)]
enum Op {
    Bits(u64, u32),
    Bool(bool),
    Varint(u64),
    Signed(i64),
    Ranged(i64, i64, i64),
    Bytes(Vec<u8>),
    Align,
    Float(f32),
}

fn push(model: &mut Vec<bool>, value: u64, bits: u32) {
    for i in 0..bits {
        model.push((value >> i) & 1 == 1);
    }
}

/// LEB128 written out by the test: seven bits a group, low groups first.
fn push_varint(model: &mut Vec<bool>, mut value: u64) {
    loop {
        let group = value & 0x7F;
        value >>= 7;
        push(model, group | if value != 0 { 0x80 } else { 0 }, 8);
        if value == 0 {
            return;
        }
    }
}

fn pack(model: &[bool]) -> Vec<u8> {
    let mut bytes = vec![0u8; model.len().div_ceil(8)];
    for (i, bit) in model.iter().enumerate() {
        if *bit {
            bytes[i / 8] |= 1 << (i % 8);
        }
    }
    bytes
}

fn random_u64(rng: &mut Rng) -> u64 {
    // Every magnitude, not just large ones.
    rng.next_u64() >> rng.below(64)
}

fn random_op(rng: &mut Rng) -> Op {
    match rng.below(8) {
        0 => {
            let bits = rng.below(65) as u32;
            let value = if bits == 64 {
                rng.next_u64()
            } else {
                rng.next_u64() & ((1u64 << bits) - 1)
            };
            Op::Bits(value, bits)
        }
        1 => Op::Bool(rng.chance(0.5)),
        2 => Op::Varint(random_u64(rng)),
        3 => Op::Signed(random_u64(rng) as i64 * if rng.chance(0.5) { -1 } else { 1 }),
        4 => {
            let (a, b) = match rng.below(4) {
                0 => (i64::MIN, i64::MAX),
                1 => (-(rng.below(1000) as i64), rng.below(1000) as i64),
                2 => {
                    let a = rng.next_u64() as i64;
                    (a, a)
                }
                _ => (rng.next_u64() as i64, rng.next_u64() as i64),
            };
            let (min, max) = (a.min(b), a.max(b));
            let span = (max as i128 - min as i128) as u128;
            let offset = if span == 0 {
                0
            } else {
                (rng.next_u64() as u128) % (span + 1)
            };
            Op::Ranged((min as i128 + offset as i128) as i64, min, max)
        }
        5 => {
            let len = rng.below(6);
            Op::Bytes((0..len).map(|_| rng.next_u32() as u8).collect())
        }
        6 => Op::Align,
        _ => Op::Float(f32::from_bits(rng.next_u32())),
    }
}

fn write(op: &Op, w: &mut BitWriter, model: &mut Vec<bool>) {
    match op {
        Op::Bits(v, n) => {
            w.write_bits(*v, *n);
            push(model, *v, *n);
        }
        Op::Bool(b) => {
            w.write_bool(*b);
            model.push(*b);
        }
        Op::Varint(v) => {
            w.write_varint(*v);
            push_varint(model, *v);
        }
        Op::Signed(v) => {
            w.write_signed_varint(*v);
            // Zigzag by its definition: non-negative n to 2n, negative n
            // to -2n - 1.
            let zigzag = if *v >= 0 {
                (*v as u128) * 2
            } else {
                (-(*v as i128)) as u128 * 2 - 1
            };
            push_varint(model, zigzag as u64);
        }
        Op::Ranged(v, min, max) => {
            w.write_ranged(*v, *min, *max);
            let span = (*max as i128 - *min as i128) as u128;
            let width = 128 - span.leading_zeros();
            push(model, (*v as i128 - *min as i128) as u64, width);
        }
        Op::Bytes(bytes) => {
            w.write_bytes(bytes);
            for b in bytes {
                push(model, *b as u64, 8);
            }
        }
        Op::Align => {
            w.align();
            while !model.len().is_multiple_of(8) {
                model.push(false);
            }
        }
        Op::Float(f) => {
            w.write_f32(*f);
            push(model, f.to_bits() as u64, 32);
        }
    }
}

/// Reads one op back and says whether it was the value written.
fn read(op: &Op, r: &mut BitReader<'_>) -> Result<bool, BitError> {
    Ok(match op {
        Op::Bits(v, n) => r.read_bits(*n)? == *v,
        Op::Bool(b) => r.read_bool()? == *b,
        Op::Varint(v) => r.read_varint()? == *v,
        Op::Signed(v) => r.read_signed_varint()? == *v,
        Op::Ranged(v, min, max) => r.read_ranged(*min, *max)? == *v,
        Op::Bytes(bytes) => r.read_bytes(bytes.len())? == *bytes,
        Op::Align => {
            r.align()?;
            true
        }
        Op::Float(f) => r.read_f32()?.to_bits() == f.to_bits(),
    })
}

#[test]
fn streams_match_a_bit_vector_model_and_every_truncation_is_an_error() {
    let mut rng = Rng::new(0xB175);
    for round in 0..3000 {
        let ops: Vec<Op> = (0..1 + rng.below(24))
            .map(|_| random_op(&mut rng))
            .collect();
        let mut w = BitWriter::new();
        let mut model = Vec::new();
        // Where each op ends, in bits.
        let mut ends = Vec::new();
        for op in &ops {
            write(op, &mut w, &mut model);
            assert_eq!(w.bit_len(), model.len(), "round {round} after {op:?}");
            ends.push(model.len());
        }
        assert_eq!(w.byte_len(), model.len().div_ceil(8));
        let bytes = w.finish();
        assert_eq!(bytes, pack(&model), "round {round}: {ops:?}");

        let mut r = BitReader::new(&bytes);
        for (op, end) in ops.iter().zip(&ends) {
            assert_eq!(read(op, &mut r), Ok(true), "round {round}: {op:?}");
            assert_eq!(r.bit_pos(), *end);
        }

        // Cut anywhere, to the bit: every op that ends inside the cut
        // reads back right, and the first that does not is an error.
        for _ in 0..8 {
            let cut = rng.below(model.len() + 1);
            let mut r = BitReader::with_bit_len(&bytes, cut);
            for (op, end) in ops.iter().zip(&ends) {
                if *end <= cut {
                    assert_eq!(read(op, &mut r), Ok(true));
                } else {
                    assert_eq!(
                        read(op, &mut r),
                        Err(BitError::UnexpectedEnd),
                        "{op:?} cut at {cut}"
                    );
                    break;
                }
            }
        }
    }
}

#[test]
fn varints_take_the_bytes_their_magnitude_needs_and_overlong_ones_are_refused() {
    let mut rng = Rng::new(7);
    for _ in 0..20_000 {
        let value = random_u64(&mut rng);
        let mut w = BitWriter::new();
        w.write_varint(value);
        let significant = 64 - value.leading_zeros() as usize;
        assert_eq!(w.byte_len(), significant.div_ceil(7).max(1), "{value}");
    }
    // Ten groups of all ones claim 70 bits.
    assert_eq!(
        BitReader::new(&[0xFF; 10]).read_varint(),
        Err(BitError::VarintOverflow)
    );
    // An eleventh group.
    let mut eleven = vec![0x80u8; 10];
    eleven.push(0);
    assert_eq!(
        BitReader::new(&eleven).read_varint(),
        Err(BitError::VarintOverflow)
    );
    // The largest value there is, in exactly ten.
    let mut max = vec![0xFFu8; 9];
    max.push(1);
    assert_eq!(BitReader::new(&max).read_varint(), Ok(u64::MAX));
    // Narrowing is checked, not truncated.
    let mut w = BitWriter::new();
    w.write_varint(1 << 32);
    assert_eq!(
        BitReader::new(&w.finish()).read_varint_u32(),
        Err(BitError::VarintOverflow)
    );
    // A length is refused before it is believed, and the bytes it promised
    // are not allocated for.
    let mut w = BitWriter::new();
    w.write_varint(u64::MAX);
    let bytes = w.finish();
    assert_eq!(
        BitReader::new(&bytes).read_len(1 << 20),
        Err(BitError::LengthLimit {
            len: u64::MAX,
            max: 1 << 20
        })
    );
    assert_eq!(
        BitReader::new(&[1, 2, 3]).read_bytes(usize::MAX),
        Err(BitError::UnexpectedEnd)
    );
    assert_eq!(
        BitReader::new(&[1, 2, 3]).read_bytes(1 << 40),
        Err(BitError::UnexpectedEnd)
    );
    assert_eq!(
        BitReader::new(&[1, 2, 3]).read_bits(65),
        Err(BitError::WidthTooLarge)
    );
}

#[test]
fn quantised_floats_are_within_half_a_step_and_keep_their_order() {
    let mut rng = Rng::new(8);
    for _ in 0..40_000 {
        let bits = 1 + rng.below(20) as u32;
        let min = rng.range(-1000.0, 1000.0);
        let max = min + rng.range(0.5, 1000.0);
        let step = (max as f64 - min as f64) / ((1u64 << bits) - 1) as f64;
        let a = rng.range(min, max).clamp(min, max);
        let b = rng.range(min, max).clamp(min, max);
        let (ca, cb) = (
            quant::quantize(a, min, max, bits),
            quant::quantize(b, min, max, bits),
        );
        assert!(ca <= quant::max_code(bits));
        // Order is kept.
        if a < b {
            assert!(ca <= cb, "{a} {b} {ca} {cb}");
        } else {
            assert!(cb <= ca, "{a} {b} {ca} {cb}");
        }
        // Half a step, plus the rounding of the f32 that carries the result
        // (half an ulp at magnitudes up to 2000 is 6.1e-5).
        let back = quant::dequantize(ca, min, max, bits);
        let error = (back as f64 - a as f64).abs();
        assert!(
            error <= step / 2.0 + 6.2e-5,
            "{a} in [{min}, {max}] at {bits} bits: off by {error}"
        );
        // The ends are on the grid.
        assert_eq!(quant::quantize(min, min, max, bits), 0);
        assert_eq!(quant::quantize(max, min, max, bits), quant::max_code(bits));
        assert_eq!(quant::dequantize(0, min, max, bits), min);
        assert_eq!(
            quant::dequantize(quant::max_code(bits), min, max, bits),
            max
        );
        // Outside is clamped; nonsense is a code like any other.
        assert_eq!(
            quant::quantize(max + 5.0, min, max, bits),
            quant::max_code(bits)
        );
        assert_eq!(quant::quantize(min - 5.0, min, max, bits), 0);
        assert_eq!(quant::quantize(f32::NAN, min, max, bits), 0);
        assert_eq!(
            quant::quantize(f32::INFINITY, min, max, bits),
            quant::max_code(bits)
        );
    }
    // Degenerate ranges and widths do not divide by zero.
    for (min, max, bits) in [
        (1.0, 1.0, 8),
        (2.0, 1.0, 8),
        (0.0, 1.0, 0),
        (f32::NAN, 1.0, 8),
        (0.0, f32::NAN, 8),
    ] {
        assert_eq!(quant::quantize(0.5, min, max, bits), 0);
        let back = quant::dequantize(123, min, max, bits);
        assert!(back == min || (back.is_nan() && min.is_nan()));
    }
}

/// The angle between two rotations, from the chord between the quaternions
/// (after putting them in the same hemisphere): well conditioned at small
/// angles, where the arc cosine of the dot product is not.
fn angle_between(a: Quaternion, b: Quaternion) -> f64 {
    let a = [a.x as f64, a.y as f64, a.z as f64, a.w as f64];
    let mut b = [b.x as f64, b.y as f64, b.z as f64, b.w as f64];
    let dot: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    if dot < 0.0 {
        b = b.map(|v| -v);
    }
    let chord: f64 = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f64>()
        .sqrt();
    4.0 * (chord / 2.0).min(1.0).asin()
}

fn round_trip(q: Quaternion, bits: u32) -> Quaternion {
    let mut w = BitWriter::new();
    w.write_quaternion(q, bits);
    assert_eq!(w.bit_len(), 2 + 3 * bits as usize);
    let bytes = w.finish();
    BitReader::new(&bytes).read_quaternion(bits).unwrap()
}

#[test]
fn smallest_three_quaternions_are_within_the_documented_angle() {
    let mut rng = Rng::new(9);
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let mut worst = [0.0f64; 4];
    for (slot, bits) in [6u32, 10, 16, 20].into_iter().enumerate() {
        let step = std::f64::consts::SQRT_2 / ((1u64 << bits) - 2) as f64;
        // What the documentation promises, and the f32 the result is in.
        let bound = 2.0 * 3f64.sqrt() * step + 2e-6;
        let mut cases = vec![
            Quaternion::new(0.5, 0.5, 0.5, 0.5),
            Quaternion::new(-0.5, 0.5, -0.5, 0.5),
            Quaternion::new(h, h, 0.0, 0.0),
            Quaternion::new(0.0, -h, 0.0, h),
            Quaternion::new(h, 0.0, 0.0, -h),
            Quaternion::new(0.0, 0.0, -1.0, 0.0),
            Quaternion::new(-1.0, 0.0, 0.0, 0.0),
            // Not unit length: it is normalised on the way in.
            Quaternion::new(3.0, -4.0, 12.0, 84.0),
        ];
        for _ in 0..20_000 {
            // Uniform over rotations: four Gaussians, normalised.
            let g = [
                rng.gaussian(),
                rng.gaussian(),
                rng.gaussian(),
                rng.gaussian(),
            ];
            cases.push(Quaternion::new(g[0], g[1], g[2], g[3]));
        }
        for q in cases {
            let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
            if len < 1e-3 {
                continue;
            }
            let unit = Quaternion::new(q.x / len, q.y / len, q.z / len, q.w / len);
            let back = round_trip(q, bits);
            let back_len =
                (back.x * back.x + back.y * back.y + back.z * back.z + back.w * back.w).sqrt();
            assert!((back_len - 1.0).abs() < 1e-5);
            let angle = angle_between(unit, back);
            assert!(
                angle <= bound,
                "{q:?} at {bits} bits came back {angle} rad away, bound {bound}"
            );
            worst[slot] = worst[slot].max(angle);
        }
        // The bound is not slack by orders of magnitude: the worst case
        // seen is at least a sixth of it.
        assert!(
            worst[slot] > bound / 6.0,
            "{bits} bits: worst {} of {bound}",
            worst[slot]
        );
    }
    // More bits, less error.
    assert!(worst[0] > worst[1] && worst[1] > worst[2] && worst[2] > worst[3]);

    // The identity and rotations about one axis keep their exact zeros.
    for bits in [2u32, 3, 9, 10, 11, 16, 32] {
        let id = round_trip(Quaternion::IDENTITY, bits);
        assert_eq!(
            [id.x, id.y, id.z, id.w],
            [0.0, 0.0, 0.0, 1.0],
            "{bits} bits"
        );
    }
    let about_y = round_trip(Quaternion::new(0.0, 0.6, 0.0, 0.8), 12);
    assert_eq!((about_y.x, about_y.z), (0.0, 0.0));
    // Junk in is the identity out, not a NaN.
    for junk in [
        Quaternion::new(0.0, 0.0, 0.0, 0.0),
        Quaternion::new(f32::NAN, 0.0, 0.0, 1.0),
        Quaternion::new(f32::INFINITY, 0.0, 0.0, 1.0),
    ] {
        let q = round_trip(junk, 10);
        assert_eq!([q.x, q.y, q.z, q.w], [0.0, 0.0, 0.0, 1.0]);
    }
}

#[test]
fn every_possible_packed_quaternion_decodes_to_a_unit_one() {
    // All codes at small widths, including the ones no encoder produces.
    for bits in [0u32, 1, 2, 3, 4] {
        let top = quant::max_code(bits);
        for largest in [0u8, 1, 2, 3, 4, 200, 255] {
            for a in 0..=top {
                for b in 0..=top {
                    for c in 0..=top {
                        let q = quant::unpack_quaternion(
                            quant::SmallestThree {
                                largest,
                                codes: [a, b, c],
                            },
                            bits,
                        );
                        let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
                        assert!(
                            (len - 1.0).abs() < 1e-5,
                            "{bits} bits {largest} [{a} {b} {c}]: {q:?}"
                        );
                    }
                }
            }
        }
    }
    // And codes far over the field at a real width.
    let q = quant::unpack_quaternion(
        quant::SmallestThree {
            largest: 9,
            codes: [u32::MAX; 3],
        },
        10,
    );
    let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    assert!((len - 1.0).abs() < 1e-5);
}
