//! The bit stream against a bit-at-a-time reference, and the lossy encodings
//! against their closed-form error bounds.

use threers_math::{Quaternion, Rng};
use threers_net::quant::{dequantize, max_code, pack_quaternion, quantize, unpack_quaternion};
use threers_net::{BitError, BitReader, BitWriter};

/// The layout the module documents, built the slow obvious way: bit `i` of
/// the stream is bit `i % 8` of byte `i / 8`, values low bit first.
fn reference_pack(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(value, width) in fields {
        for i in 0..width {
            bits.push((value >> i) & 1 == 1);
        }
    }
    let mut bytes = vec![0u8; bits.len().div_ceil(8)];
    for (i, bit) in bits.iter().enumerate() {
        if *bit {
            bytes[i / 8] |= 1 << (i % 8);
        }
    }
    bytes
}

#[test]
fn fields_match_the_reference_layout_and_read_back() {
    let mut rng = Rng::new(1);
    for _ in 0..500 {
        let fields: Vec<(u64, u32)> = (0..rng.below(40) + 1)
            .map(|_| {
                let width = rng.below(65) as u32;
                let value = rng.next_u64();
                let masked = if width == 64 {
                    value
                } else {
                    value & ((1u64 << width) - 1)
                };
                (masked, width)
            })
            .collect();
        let mut w = BitWriter::new();
        let mut total = 0usize;
        for &(value, width) in &fields {
            // Garbage above the width must not leak into the stream.
            w.write_bits(
                value | if width < 64 { u64::MAX << width } else { 0 },
                width,
            );
            total += width as usize;
            assert_eq!(w.bit_len(), total);
        }
        let bytes = w.finish();
        assert_eq!(bytes, reference_pack(&fields));
        let mut r = BitReader::new(&bytes);
        for &(value, width) in &fields {
            assert_eq!(r.read_bits(width), Ok(value));
        }
        assert!(r.remaining_bits() < 8);
    }
}

#[test]
fn varints_take_one_byte_per_seven_bits() {
    let mut values = vec![0u64, 1, 127, 128, 16_383, 16_384, u32::MAX as u64, u64::MAX];
    for shift in 0..64 {
        values.push(1u64 << shift);
        values.push((1u64 << shift) - 1);
    }
    for value in values {
        let mut w = BitWriter::new();
        w.write_varint(value);
        let bytes = w.finish();
        let significant = (64 - value.leading_zeros()).max(1);
        assert_eq!(
            bytes.len() as u32,
            significant.div_ceil(7),
            "length of {value}"
        );
        assert_eq!(BitReader::new(&bytes).read_varint(), Ok(value));
    }
}

#[test]
fn signed_varints_round_trip_and_keep_small_magnitudes_short() {
    for value in [
        0i64,
        -1,
        1,
        -64,
        63,
        64,
        -65,
        i64::MAX,
        i64::MIN,
        -123_456_789,
    ] {
        let mut w = BitWriter::new();
        w.write_signed_varint(value);
        let bytes = w.finish();
        assert_eq!(BitReader::new(&bytes).read_signed_varint(), Ok(value));
        if (-64..=63).contains(&value) {
            assert_eq!(bytes.len(), 1);
        }
    }
}

#[test]
fn overlong_varints_are_errors_not_truncations() {
    // Eleven groups.
    assert_eq!(
        BitReader::new(&[0xFF; 11]).read_varint(),
        Err(BitError::VarintOverflow)
    );
    // Ten groups whose last carries bits beyond the 64th.
    let mut bytes = [0x80u8; 10];
    bytes[9] = 0x02;
    assert_eq!(
        BitReader::new(&bytes).read_varint(),
        Err(BitError::VarintOverflow)
    );
    bytes[9] = 0x01;
    assert_eq!(BitReader::new(&bytes).read_varint(), Ok(1u64 << 63));
    // A value that is a fine u64 and not a u32.
    let mut w = BitWriter::new();
    w.write_varint(u32::MAX as u64 + 1);
    assert_eq!(
        BitReader::new(&w.finish()).read_varint_u32(),
        Err(BitError::VarintOverflow)
    );
    // A continuation bit with nothing after it.
    assert_eq!(
        BitReader::new(&[0x80]).read_varint(),
        Err(BitError::UnexpectedEnd)
    );
}

#[test]
fn ranged_integers_use_exactly_the_bits_the_range_needs() {
    let mut rng = Rng::new(2);
    for _ in 0..2000 {
        let a = rng.next_u64() as i64 >> rng.below(64);
        let b = rng.next_u64() as i64 >> rng.below(64);
        let (min, max) = (a.min(b), a.max(b));
        let span = max.wrapping_sub(min) as u64;
        let value = min
            .wrapping_add((rng.next_u64() % span.max(1)) as i64)
            .clamp(min, max);
        let mut w = BitWriter::new();
        w.write_ranged(value, min, max);
        // Bits needed to tell span + 1 values apart: the position of the
        // span's highest set bit.
        let needed = (0..=64).find(|&b| b == 64 || span >> b == 0).unwrap();
        assert_eq!(w.bit_len(), needed);
        let bytes = w.finish();
        assert_eq!(BitReader::new(&bytes).read_ranged(min, max), Ok(value));
    }
    // Out-of-range values are clamped on the way in...
    let mut w = BitWriter::new();
    w.write_ranged(500, 0, 100);
    assert_eq!(BitReader::new(&w.finish()).read_ranged(0, 100), Ok(100));
    // ...and a code the range has no value for is refused on the way out.
    assert_eq!(
        BitReader::new(&[127]).read_ranged(0, 100),
        Err(BitError::InvalidValue("integer outside its range"))
    );
}

#[test]
fn quantised_floats_err_by_at_most_half_a_step() {
    let mut rng = Rng::new(3);
    for bits in [1u32, 2, 7, 8, 10, 16, 20, 24] {
        for _ in 0..2000 {
            let min = rng.range(-1000.0, 1000.0);
            let max = min + rng.range(0.001, 2000.0);
            let value = rng.range(min, max);
            let mut w = BitWriter::new();
            w.write_quantized(value, min, max, bits);
            assert_eq!(w.bit_len(), bits as usize);
            let back = BitReader::new(&w.finish())
                .read_quantized(min, max, bits)
                .unwrap();
            let step = (max as f64 - min as f64) / max_code(bits) as f64;
            // Half a step, plus the rounding of the result to an f32.
            let slack = (max.abs().max(min.abs()) * f32::EPSILON) as f64;
            let error = (back as f64 - value as f64).abs();
            assert!(
                error <= step / 2.0 + slack,
                "{bits} bits: {error} > {}",
                step / 2.0
            );
            assert!((min..=max).contains(&back));
        }
    }
}

#[test]
fn quantisation_keeps_the_ends_and_clamps_what_is_outside() {
    for bits in [1u32, 8, 16, 32] {
        assert_eq!(quantize(-3.0, -3.0, 5.0, bits), 0);
        assert_eq!(quantize(5.0, -3.0, 5.0, bits), max_code(bits));
        assert_eq!(dequantize(0, -3.0, 5.0, bits), -3.0);
        assert_eq!(dequantize(max_code(bits), -3.0, 5.0, bits), 5.0);
        assert_eq!(quantize(99.0, -3.0, 5.0, bits), max_code(bits));
        assert_eq!(quantize(-99.0, -3.0, 5.0, bits), 0);
        assert_eq!(quantize(f32::NAN, -3.0, 5.0, bits), 0);
        assert_eq!(quantize(f32::INFINITY, -3.0, 5.0, bits), max_code(bits));
    }
    // Degenerate ranges have one value.
    assert_eq!(quantize(1.0, 2.0, 2.0, 8), 0);
    assert_eq!(dequantize(200, 2.0, 2.0, 8), 2.0);
    assert_eq!(quantize(1.0, 0.0, f32::NAN, 8), 0);
    assert_eq!(quantize(1.0, 0.0, 4.0, 0), 0);
    // Codes are monotonic in the value.
    let mut last = 0;
    for i in 0..=1000 {
        let code = quantize(i as f32 / 1000.0, 0.0, 1.0, 6);
        assert!(code >= last);
        last = code;
    }
    assert_eq!(last, 63);
}

/// The angle of the rotation taking `a` to `b`, treating q and -q as one.
fn angle_between(a: Quaternion, b: Quaternion) -> f64 {
    let a = [a.x as f64, a.y as f64, a.z as f64, a.w as f64];
    let b = [b.x as f64, b.y as f64, b.z as f64, b.w as f64];
    let dot: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    // From the chord between them, not the arc cosine of their dot product:
    // near zero the latter turns a rounding error of 1e-7 into 1e-3.
    let chord: f64 = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (x - sign * y).powi(2))
        .sum::<f64>()
        .sqrt();
    4.0 * (chord / 2.0).min(1.0).asin()
}

fn random_rotation(rng: &mut Rng) -> Quaternion {
    loop {
        let q = Quaternion::new(
            rng.gaussian(),
            rng.gaussian(),
            rng.gaussian(),
            rng.gaussian(),
        );
        if q.dot(q) > 1e-3 {
            return q.normalize();
        }
    }
}

#[test]
fn smallest_three_quaternions_stay_within_the_bound() {
    let mut rng = Rng::new(4);
    for bits in [8u32, 10, 12, 16] {
        // Each kept component is off by at most half a step. The dropped
        // one is rebuilt from them; it is at least 1/2, the others together
        // at most sqrt(3)/2, so its error is at most sqrt(3) times theirs
        // and the whole quaternion moves by at most sqrt(3) steps. The
        // rotation angle is twice the angle between quaternions.
        let step = std::f64::consts::SQRT_2 / (max_code(bits) - 1) as f64;
        let bound = 2.0 * 3f64.sqrt() * step;
        let mut worst = 0.0f64;
        for _ in 0..5000 {
            let q = random_rotation(&mut rng);
            let mut w = BitWriter::new();
            w.write_quaternion(q, bits);
            assert_eq!(w.bit_len(), 2 + 3 * bits as usize);
            let back = BitReader::new(&w.finish()).read_quaternion(bits).unwrap();
            assert!((back.dot(back) - 1.0).abs() < 1e-5);
            worst = worst.max(angle_between(q, back));
        }
        // f32 arithmetic adds a few units in the seventh place.
        assert!(worst <= bound + 4e-6, "{bits} bits: {worst} > {bound}");
        // And the bound is not vacuous: the error is of the order of a step.
        assert!(worst > step / 8.0);
    }
}

#[test]
fn smallest_three_drops_the_largest_and_ignores_overall_sign() {
    let mut rng = Rng::new(5);
    for _ in 0..2000 {
        let q = random_rotation(&mut rng);
        let packed = pack_quaternion(q, 12);
        let c = [q.x, q.y, q.z, q.w];
        let largest = (0..4).fold(
            0,
            |best, i| if c[i].abs() > c[best].abs() { i } else { best },
        );
        assert_eq!(packed.largest as usize, largest);
        let negated = Quaternion::new(-q.x, -q.y, -q.z, -q.w);
        assert_eq!(pack_quaternion(negated, 12), packed);
        // Scale does not matter either: the input is normalised.
        let scaled = Quaternion::new(q.x * 7.0, q.y * 7.0, q.z * 7.0, q.w * 7.0);
        let back = unpack_quaternion(pack_quaternion(scaled, 16), 16);
        assert!(angle_between(q, back) < 1e-4);
    }
    let identity = unpack_quaternion(pack_quaternion(Quaternion::new(0.0, 0.0, 0.0, 0.0), 10), 10);
    // Zero is on the grid, so the identity survives exactly.
    assert_eq!(identity, Quaternion::IDENTITY);
    let quarter_turn = Quaternion::new(
        0.0,
        std::f32::consts::FRAC_1_SQRT_2,
        0.0,
        std::f32::consts::FRAC_1_SQRT_2,
    );
    let back = unpack_quaternion(pack_quaternion(quarter_turn, 10), 10);
    assert_eq!((back.x, back.z), (0.0, 0.0));
    let nan = pack_quaternion(Quaternion::new(f32::NAN, 0.0, 0.0, 1.0), 10);
    assert_eq!(nan.largest, 3);
}

#[test]
fn any_bits_at_all_read_as_a_unit_quaternion() {
    let mut rng = Rng::new(6);
    for _ in 0..5000 {
        let bytes: Vec<u8> = (0..8).map(|_| rng.next_u32() as u8).collect();
        let q = BitReader::new(&bytes).read_quaternion(10).unwrap();
        let norm = q.dot(q);
        assert!(norm.is_finite() && (norm - 1.0).abs() < 1e-4, "norm {norm}");
    }
}

#[test]
fn reads_past_the_end_fail_and_allocate_nothing() {
    let bytes = [0xABu8, 0xCD, 0xEF];
    let mut r = BitReader::new(&bytes);
    assert_eq!(r.read_bits(65), Err(BitError::WidthTooLarge));
    assert_eq!(r.read_bits(25), Err(BitError::UnexpectedEnd));
    // A failed read consumes nothing.
    assert_eq!(r.read_bits(24), Ok(0xEFCDAB));
    assert_eq!(r.read_bool(), Err(BitError::UnexpectedEnd));
    assert_eq!(r.read_bits(0), Ok(0));

    // Lengths that would be absurd to allocate are refused first.
    let mut r = BitReader::new(&bytes);
    assert_eq!(r.read_bytes(usize::MAX), Err(BitError::UnexpectedEnd));
    assert_eq!(r.read_bytes(usize::MAX / 8), Err(BitError::UnexpectedEnd));
    assert_eq!(r.read_bytes(4), Err(BitError::UnexpectedEnd));
    assert_eq!(r.read_bytes(3), Ok(bytes.to_vec()));

    let mut w = BitWriter::new();
    w.write_varint(1 << 40);
    let huge = w.finish();
    assert_eq!(
        BitReader::new(&huge).read_len(1000),
        Err(BitError::LengthLimit {
            len: 1 << 40,
            max: 1000
        })
    );
    assert_eq!(BitReader::new(&huge).read_len(usize::MAX), Ok(1 << 40));

    let mut limited = BitReader::with_bit_len(&bytes, 5);
    assert_eq!(limited.read_bits(6), Err(BitError::UnexpectedEnd));
    assert_eq!(limited.read_bits(5), Ok(0x0B));
    assert_eq!(limited.align(), Err(BitError::UnexpectedEnd));
}

#[test]
fn bytes_and_bit_slices_round_trip_at_any_alignment() {
    let mut rng = Rng::new(7);
    for _ in 0..500 {
        let lead = rng.below(17) as u32;
        let data: Vec<u8> = (0..rng.below(40)).map(|_| rng.next_u32() as u8).collect();
        let slice_bits = if data.is_empty() {
            0
        } else {
            rng.below(data.len() * 8 + 1)
        };
        let mut w = BitWriter::new();
        w.write_bits(0x1FFFF, lead);
        w.write_bytes(&data);
        w.write_bit_slice(&data, slice_bits);
        w.align();
        w.write_bytes(&data);
        let bytes = w.finish();

        let mut r = BitReader::new(&bytes);
        assert_eq!(r.read_bits(lead), Ok(0x1FFFF & ((1u64 << lead) - 1)));
        assert_eq!(r.read_bytes(data.len()).unwrap(), data);
        let start = r.bit_pos();
        for i in 0..slice_bits {
            let expected = (data[i / 8] >> (i % 8)) & 1 == 1;
            assert_eq!(r.read_bool(), Ok(expected));
        }
        // The copy holds the same bits, zero-padded.
        let copy = r.copy_bits(start, r.bit_pos()).unwrap();
        assert_eq!(copy.len(), slice_bits.div_ceil(8));
        for i in 0..copy.len() * 8 {
            let expected = i < slice_bits && (data[i / 8] >> (i % 8)) & 1 == 1;
            assert_eq!((copy[i / 8] >> (i % 8)) & 1 == 1, expected);
        }
        assert!(r.copy_bits(start, r.bit_pos() + 1).is_err());
        r.align().unwrap();
        assert_eq!(r.read_bytes(data.len()).unwrap(), data);
        assert_eq!(r.remaining_bits(), 0);
    }
}

#[test]
fn floats_and_vectors_round_trip_exactly() {
    let mut w = BitWriter::new();
    w.write_bool(true);
    for v in [
        0.0f32,
        -0.0,
        1.5,
        f32::MAX,
        f32::MIN_POSITIVE,
        f32::INFINITY,
    ] {
        w.write_f32(v);
    }
    w.write_f32(f32::NAN);
    w.write_vector3(threers_math::Vector3::new(1.25, -2.5, 1e-20));
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes);
    assert_eq!(r.read_bool(), Ok(true));
    for v in [
        0.0f32,
        -0.0,
        1.5,
        f32::MAX,
        f32::MIN_POSITIVE,
        f32::INFINITY,
    ] {
        assert_eq!(r.read_f32().unwrap().to_bits(), v.to_bits());
    }
    assert!(r.read_f32().unwrap().is_nan());
    assert_eq!(
        r.read_vector3(),
        Ok(threers_math::Vector3::new(1.25, -2.5, 1e-20))
    );
}
