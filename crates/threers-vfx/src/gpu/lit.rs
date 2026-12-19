//! Writing numbers into WGSL so that they read back as the same bits.

use threers_math::Vector3;

/// An `f32` literal. Rust's shortest round-trip form with an `f` suffix, so
/// the shader compiler parses it straight to the `f32` it came from rather
/// than through a double. WGSL cannot spell infinity or NaN; an effect that
/// validates has none in its fields, but a constant derived from extreme ones
/// can overflow, and is then written as the largest finite value (or zero
/// for NaN) so the shader still compiles.
pub(crate) fn f(x: f32) -> String {
    let x = if x.is_nan() {
        0.0
    } else {
        x.clamp(f32::MIN, f32::MAX)
    };
    format!("{x:?}f")
}

pub(crate) fn v3(v: Vector3) -> String {
    format!("vec3<f32>({}, {}, {})", f(v.x), f(v.y), f(v.z))
}

pub(crate) fn v4(v: [f32; 4]) -> String {
    format!(
        "vec4<f32>({}, {}, {}, {})",
        f(v[0]),
        f(v[1]),
        f(v[2]),
        f(v[3])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_round_trip() {
        for x in [
            0.0f32,
            -0.0,
            1.0,
            -1.5,
            1e-7,
            3.0e-39,
            f32::MAX,
            f32::MIN_POSITIVE,
            16_777_216.0,
            0.1,
            1.0 / 3.0,
        ] {
            let text = f(x);
            let back: f32 = text.strip_suffix('f').unwrap().parse().unwrap();
            assert_eq!(back.to_bits(), x.to_bits(), "{text}");
            // A WGSL float literal needs a point or an exponent before its suffix.
            assert!(text.contains('.') || text.contains('e'), "{text}");
        }
    }

    #[test]
    fn what_wgsl_cannot_spell_is_clamped() {
        assert_eq!(f(f32::INFINITY), f(f32::MAX));
        assert_eq!(f(f32::NEG_INFINITY), f(f32::MIN));
        assert_eq!(f(f32::NAN), "0.0f");
    }
}
