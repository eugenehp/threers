//! Everything else the shim computes: Layers, Clock, Raycaster setup, Stats,
//! LOD level choice, Sky/Water/Reflector parameters, captions and QuadView
//! layout, TimeSmear, ImprovedNoise/SimplexNoise, SVG/CSS2D/CSS3D projection,
//! Fog, SphericalHarmonics3, Cache and UUIDs; and the rules of the video
//! capture's options (`captureSceneFrames`, `exportSceneVideo`).

// ---- ImprovedNoise ----

/// Ken Perlin's reference permutation, as three.js's `ImprovedNoise` keeps it.
const PERLIN: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69,
    142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148, 247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219,
    203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230,
    220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54, 65, 25, 63, 161, 1, 216, 80, 73, 209, 76,
    132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173,
    186, 3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206,
    59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213, 119, 248, 152, 2, 44, 154, 163,
    70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232,
    178, 185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162,
    241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157, 184, 84, 204,
    176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141,
    128, 195, 78, 66, 215, 61, 156, 180,
];

/// `p[i]` of three.js's doubled table (`p[i] = p[i + 256]`).
fn perm(i: usize) -> usize {
    PERLIN[i & 255] as usize
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

fn grad(h: usize, x: f64, y: f64, z: f64) -> f64 {
    let h = h & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

/// three.js r165 `ImprovedNoise.noise(x, y, z)`: Perlin's improved noise,
/// in the same operation order.
pub fn improved_noise(x: f64, y: f64, z: f64) -> f64 {
    let (fx, fy, fz) = (x.floor(), y.floor(), z.floor());
    let xi = (fx as i64 & 255) as usize;
    let yi = (fy as i64 & 255) as usize;
    let zi = (fz as i64 & 255) as usize;
    let (x, y, z) = (x - fx, y - fy, z - fz);
    let (u, v, w) = (fade(x), fade(y), fade(z));
    let a = perm(xi) + yi;
    let aa = perm(a) + zi;
    let ab = perm(a + 1) + zi;
    let b = perm(xi + 1) + yi;
    let ba = perm(b) + zi;
    let bb = perm(b + 1) + zi;
    lerp(
        w,
        lerp(
            v,
            lerp(u, grad(perm(aa), x, y, z), grad(perm(ba), x - 1.0, y, z)),
            lerp(
                u,
                grad(perm(ab), x, y - 1.0, z),
                grad(perm(bb), x - 1.0, y - 1.0, z),
            ),
        ),
        lerp(
            v,
            lerp(
                u,
                grad(perm(aa + 1), x, y, z - 1.0),
                grad(perm(ba + 1), x - 1.0, y, z - 1.0),
            ),
            lerp(
                u,
                grad(perm(ab + 1), x, y - 1.0, z - 1.0),
                grad(perm(bb + 1), x - 1.0, y - 1.0, z - 1.0),
            ),
        ),
    )
}

/// three.js r165 `SimplexNoise(r)`: the permutation drawn from `r.random()`,
/// one number in [0, 1) per entry, as `Math.floor(r.random() * 256)`.
pub fn simplex_permutation(randoms: &[f64]) -> Vec<u8> {
    randoms
        .iter()
        .map(|r| (r * 256.0).floor().clamp(0.0, 255.0) as u8)
        .collect()
}

// ---- video capture options ----

/// JavaScript's `x | 0`.
fn js_int(x: f64) -> i64 {
    if x.is_finite() {
        x.trunc() as i64 as i32 as i64
    } else {
        0
    }
}

/// `captureSceneFrames`' frame rate and frame count: `fps` (0 for unset:
/// 30, at least 1), then `frameCount`, else `frames`, else `duration`
/// seconds at that rate (at least one frame).
pub fn capture_frames(fps: f64, frame_count: f64, frames: f64, duration: f64) -> (f64, f64) {
    let fps = match js_int(fps) {
        0 => 30,
        n => n.max(1),
    };
    let mut n = js_int(frame_count);
    if n == 0 {
        n = js_int(frames);
    }
    if n == 0 && duration != 0.0 && duration.is_finite() {
        // Math.round
        n = ((duration * fps as f64 + 0.5).floor() as i64).max(1);
    }
    (fps as f64, n as f64)
}

/// How many frames are in flight at once: `concurrency` when given (NaN or
/// 0 count as 1), else `parallel` when it is a number, else 2 when
/// `parallel` is set at all, else 1; truncated, clamped to 1–8, and no more
/// than the frames.
pub fn capture_concurrency(
    concurrency: Option<f64>,
    parallel_number: Option<f64>,
    parallel: bool,
    frame_count: f64,
) -> f64 {
    let n = match (concurrency, parallel_number) {
        (Some(c), _) if c.is_finite() && c != 0.0 => c,
        (Some(_), _) => 1.0,
        (None, Some(p)) => p,
        (None, None) if parallel => 2.0,
        _ => 1.0,
    };
    let n = js_int(n).clamp(1, 8);
    n.min(js_int(frame_count).max(1)) as f64
}

/// `transparentCornerPunch`: the corner square's side — 40 pixels for
/// `true`, else the number given (at least 1) — no larger than the frame.
pub fn corner_punch_size(punch_true: bool, punch: f64, width: f64, height: f64) -> f64 {
    let side = if punch_true {
        40.0
    } else {
        js_int(punch).max(1) as f64
    };
    side.min(width).min(height)
}

/// A copy of an RGBA8 frame `width` pixels wide with the top-left `size` ×
/// `size` square made transparent.
pub fn punch_corner(rgba: &[u8], width: usize, size: usize) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for y in 0..size {
        for x in 0..size {
            if let Some(a) = out.get_mut((y * width + x) * 4 + 3) {
                *a = 0;
            }
        }
    }
    out
}

// ---- audio, candles, SVG ----

/// three.js `AudioAnalyser.getAverageFrequency`: the mean of the bins.
pub fn average(data: &[u8]) -> f64 {
    let sum: f64 = data.iter().map(|&v| v as f64).sum();
    sum / data.len() as f64
}

/// `Candle`'s default flicker seed from one draw of `Math.random()`.
pub fn candle_seed(random: f64) -> f64 {
    random * 100.0
}

/// `SVGRenderer.info.render`: the faces drawn (its `<path` elements) and
/// three vertices each.
pub fn svg_render_info(markup: &str) -> [u32; 2] {
    let faces = markup.matches("<path").count() as u32;
    [faces, faces * 3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn improved_noise_matches_three() {
        // three.js r165 ImprovedNoise, evaluated in node.
        assert_eq!(improved_noise(0.0, 0.0, 0.0), 0.0);
        let cases = [
            ((0.5, 0.5, 0.5), -0.25),
            ((1.3, 2.7, -0.4), -0.11022378246927372),
            ((10.25, -3.5, 7.75), 0.3424239158630371),
            ((-7.1, 300.6, 0.01), -0.3073763901146193),
        ];
        for ((x, y, z), want) in cases {
            let got = improved_noise(x, y, z);
            assert!((got - want).abs() < 1e-15, "{x},{y},{z}: {got} vs {want}");
        }
    }

    #[test]
    fn simplex_permutation_floors_each_draw() {
        assert_eq!(
            simplex_permutation(&[0.0, 0.5, 0.999_999]),
            vec![0, 128, 255]
        );
    }

    #[test]
    fn capture_frames_follow_the_options() {
        assert_eq!(capture_frames(0.0, 0.0, 0.0, 2.0), (30.0, 60.0));
        assert_eq!(capture_frames(24.0, 10.0, 99.0, 5.0), (24.0, 10.0));
        assert_eq!(capture_frames(-5.0, 0.0, 7.0, 0.0), (1.0, 7.0));
        assert_eq!(capture_frames(30.0, 0.0, 0.0, 0.001), (30.0, 1.0));
        assert_eq!(capture_frames(30.0, 0.0, 0.0, 0.0), (30.0, 0.0));
    }

    #[test]
    fn capture_concurrency_follows_the_options() {
        assert_eq!(capture_concurrency(None, None, false, 10.0), 1.0);
        assert_eq!(capture_concurrency(None, None, true, 10.0), 2.0);
        assert_eq!(capture_concurrency(None, Some(5.0), true, 10.0), 5.0);
        assert_eq!(capture_concurrency(None, Some(0.0), true, 10.0), 1.0);
        assert_eq!(capture_concurrency(Some(f64::NAN), None, true, 10.0), 1.0);
        assert_eq!(capture_concurrency(Some(20.0), None, false, 10.0), 8.0);
        assert_eq!(capture_concurrency(Some(6.0), None, false, 3.0), 3.0);
    }

    #[test]
    fn corner_punch_clears_alpha_in_the_square_only() {
        assert_eq!(corner_punch_size(true, 0.0, 30.0, 100.0), 30.0);
        assert_eq!(corner_punch_size(false, 0.0, 30.0, 100.0), 1.0);
        let out = punch_corner(&[255; 3 * 2 * 4], 3, 2);
        let alpha: Vec<u8> = out.chunks(4).map(|p| p[3]).collect();
        assert_eq!(alpha, vec![0, 0, 255, 0, 0, 255]);
    }

    #[test]
    fn small_rules() {
        assert_eq!(average(&[0, 10, 20]), 10.0);
        assert!(average(&[]).is_nan());
        assert_eq!(candle_seed(0.5), 50.0);
        assert_eq!(
            svg_render_info("<svg><path d=''/><g><path/></g></svg>"),
            [2, 6]
        );
    }
}
