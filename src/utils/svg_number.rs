/// Format a coordinate for an SVG attribute: fixed-point, trailing zeros
/// trimmed.
///
/// `1.50` and `3.00` become `1.5` and `3`, which over the few hundred thousand
/// coordinates a vector render emits is a real fraction of the file. Negative
/// zero comes back as `0`, and a non-finite value as `0` rather than the
/// `NaN` that would make the document unparseable.
pub fn format_svg_number(v: f32, precision: usize) -> String {
    let mut out = String::new();
    push_svg_number(&mut out, v, precision);
    out
}

/// [`format_svg_number`] appended to `out`.
///
/// A coordinate is mostly written in integer arithmetic: an `f32` times
/// `10^precision` is exact in `f64` up to 12 places (24 bits of mantissa and
/// at most 28 of `5^12`), so rounding that product to an integer is rounding
/// the number itself. Only exact ties, where rounding conventions could
/// differ, and numbers past 10^15 go through `format!`, which this matches
/// digit for digit (the tests compare them), and that was most of a vector
/// render's time.
pub fn push_svg_number(out: &mut String, v: f32, precision: usize) {
    if !v.is_finite() {
        out.push('0');
        return;
    }
    if precision <= 12 {
        let scale = 10f64.powi(precision as i32);
        let x = (v as f64).abs() * scale;
        let r = x.round();
        if x < 1e15 && (x - x.trunc()) != 0.5 {
            let n = r as u64;
            if n == 0 {
                out.push('0');
                return;
            }
            if v < 0.0 {
                out.push('-');
            }
            let scale = scale as u64;
            let (int, mut frac) = (n / scale, n % scale);
            push_u64(out, int);
            if frac != 0 {
                let mut digits = precision;
                while frac % 10 == 0 {
                    frac /= 10;
                    digits -= 1;
                }
                out.push('.');
                let mut buf = [b'0'; 12];
                for d in buf[..digits].iter_mut().rev() {
                    *d = b'0' + (frac % 10) as u8;
                    frac /= 10;
                }
                // Digits only.
                out.push_str(std::str::from_utf8(&buf[..digits]).unwrap_or_default());
            }
            return;
        }
    }
    let s = format!("{:.*}", precision, v);
    if !s.contains('.') {
        out.push_str(if s == "-0" { "0" } else { &s });
        return;
    }
    let t = s.trim_end_matches('0').trim_end_matches('.');
    out.push_str(match t {
        "" | "-" | "-0" => "0",
        _ => t,
    });
}

fn push_u64(out: &mut String, mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.push_str(std::str::from_utf8(&buf[i..]).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_and_guards() {
        assert_eq!(format_svg_number(1.5, 2), "1.5");
        assert_eq!(format_svg_number(3.0, 2), "3");
        assert_eq!(format_svg_number(-0.001, 2), "0");
        assert_eq!(format_svg_number(f32::NAN, 2), "0");
        assert_eq!(format_svg_number(f32::INFINITY, 2), "0");
        assert_eq!(format_svg_number(12.3456, 2), "12.35");
        assert_eq!(format_svg_number(-12.3456, 3), "-12.346");
        assert_eq!(format_svg_number(0.0, 4), "0");
    }

    /// What the integer path writes is what `format!` and trimming wrote.
    #[test]
    fn matches_format_digit_for_digit() {
        fn reference(v: f32, precision: usize) -> String {
            if !v.is_finite() {
                return "0".into();
            }
            let s = format!("{:.*}", precision, v);
            if !s.contains('.') {
                return if s == "-0" { "0".into() } else { s };
            }
            let t = s.trim_end_matches('0').trim_end_matches('.');
            match t {
                "" | "-" | "-0" => "0".into(),
                _ => t.into(),
            }
        }
        let mut seed = 0x9e37_79b9_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut values = vec![
            0.0,
            -0.0,
            0.5,
            -0.5,
            1.5,
            2.5,
            0.125,
            0.005,
            0.015,
            0.045,
            999.995,
            1e15,
            1e16,
            -1e20,
            3.4e38,
            1e-30,
            123456.789,
            0.3,
            0.7,
            1.0 / 3.0,
        ];
        for _ in 0..200_000 {
            let r = next();
            // Every exponent, and coordinate-sized values in plenty.
            values.push(f32::from_bits(r));
            values.push((r as f32 / u32::MAX as f32 - 0.5) * 4000.0);
            values.push((r % 200_001) as f32 / 1000.0 - 100.0);
        }
        for &v in &values {
            for p in 0..=8 {
                assert_eq!(format_svg_number(v, p), reference(v, p), "{v:e} at {p}");
            }
        }
    }
}
