//! Photographic exposure: the settings a shot is taken at — f-number,
//! shutter time, ISO — to the factor that scales scene luminance into the
//! image, as a physical camera's sensor would.
//!
//! The saturation-based convention (ISO 12232, as Lagarde and de Rousiers
//! use in "Moving Frostbite to Physically Based Rendering", 2014): EV100 is
//! log₂(N² / t · 100 / S), and the luminance that just saturates the sensor
//! is 1.2 · 2^EV100 cd/m² — so a scene in cd/m², times
//! [`exposure`], is 1 where it clips.

/// The exposure value at ISO 100 of `f_number`, `shutter` seconds and `iso`.
pub fn ev100(f_number: f32, shutter: f32, iso: f32) -> f32 {
    let n = f_number.max(1e-3);
    let t = shutter.max(1e-9);
    let s = iso.max(1e-3);
    (n * n / t * 100.0 / s).log2()
}

/// The factor from scene luminance (cd/m²) to the image's linear value: 1
/// at the luminance that saturates the sensor.
pub fn exposure(f_number: f32, shutter: f32, iso: f32) -> f32 {
    1.0 / (1.2 * 2f32.powf(ev100(f_number, shutter, iso)))
}

/// The EV100 that puts a scene of average luminance `luminance` (cd/m²) at
/// middle grey — the reflected-light meter's equation, calibration K = 12.5.
pub fn ev100_for_luminance(luminance: f32) -> f32 {
    (luminance.max(1e-9) * 100.0 / 12.5).log2()
}

/// The aperture's radius for a lens of `focal_length` at `f_number`, in the
/// focal length's units: f / 2N.
pub fn aperture_radius(focal_length: f32, f_number: f32) -> f32 {
    focal_length / (2.0 * f_number.max(1e-3))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sunny 16: f/16 at 1/100 s and ISO 100 is EV 15; each stop opened,
    /// each doubling of the shutter time or the ISO, is one less EV and
    /// twice the exposure.
    #[test]
    fn stops_are_powers_of_two() {
        assert!((ev100(16.0, 1.0 / 100.0, 100.0) - 14.64).abs() < 0.01);
        assert!((ev100(1.0, 1.0, 100.0)).abs() < 1e-6);
        let base = exposure(8.0, 1.0 / 60.0, 100.0);
        let opened = exposure(8.0 / 2f32.sqrt(), 1.0 / 60.0, 100.0);
        let longer = exposure(8.0, 2.0 / 60.0, 100.0);
        let faster = exposure(8.0, 1.0 / 60.0, 200.0);
        for e in [opened, longer, faster] {
            assert!((e / base - 2.0).abs() < 1e-3, "{e} vs {base}");
        }
        // Saturation: 1.2 · 2^EV100 cd/m² maps to 1.
        let ev = ev100(8.0, 1.0 / 60.0, 100.0);
        assert!((1.2 * 2f32.powf(ev) * base - 1.0).abs() < 1e-5);
    }

    /// The meter puts a scene's average at 18% of saturation-ish (12.5/
    /// (100 · 1.2) ≈ 0.104 of the saturating luminance), and a 50 mm f/2
    /// lens is 12.5 mm across in radius.
    #[test]
    fn meter_and_aperture() {
        let l = 1000.0;
        let ev = ev100_for_luminance(l);
        let e = 1.0 / (1.2 * 2f32.powf(ev));
        assert!((l * e - 12.5 / 120.0).abs() < 1e-4, "{}", l * e);
        assert!((aperture_radius(50.0, 2.0) - 12.5).abs() < 1e-6);
    }
}
