//! The ACES 1.0 output transform for SDR video: the Reference Rendering
//! Transform and the Rec. 709 100-nit, dim-surround Output Device Transform,
//! from the Academy's CTL — what OCIO calls `ACES-OUTPUT - ACES2065-1_to_
//! CIE-XYZ-D65 - SDR-VIDEO_1.0`, and what "ACES 1.x sRGB" views in grading
//! and lookdev tools show. The tests hold it to OpenColorIO's built-in
//! transform, run in Blender 5.1.

type M3 = [[f64; 3]; 3];

fn mul(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Linear Rec. 709 (D65) to ACES2065-1 (AP0, D60), Bradford-adapted.
const REC709_TO_AP0: M3 = [
    [0.439_701_169, 0.382_978_995, 0.177_335_164],
    [0.089_773_574, 0.813_421_29, 0.096_761_066],
    [0.017_543_924, 0.111_544_102, 0.870_704_225],
];
const AP0_TO_AP1: M3 = [
    [1.451_439_316_1, -0.236_510_746_9, -0.214_928_569_3],
    [-0.076_553_773_4, 1.176_229_699_8, -0.099_675_926_4],
    [0.008_316_148_4, -0.006_032_449_8, 0.997_716_301_4],
];
const AP1_TO_AP0: M3 = [
    [0.695_452_241_4, 0.140_678_696_5, 0.163_869_062_2],
    [0.044_794_563_4, 0.859_671_118_5, 0.095_534_318_2],
    [-0.005_525_882_6, 0.004_025_210_3, 1.001_500_672_3],
];
const AP1_TO_XYZ: M3 = [
    [0.662_454_181_1, 0.134_004_206_5, 0.156_187_687],
    [0.272_228_716_8, 0.674_081_765_8, 0.053_689_517_4],
    [-0.005_574_649_5, 0.004_060_733_5, 1.010_339_100_3],
];
const XYZ_TO_AP1: M3 = [
    [1.641_023_379_7, -0.324_803_294_2, -0.236_424_695_2],
    [-0.663_662_858_7, 1.615_331_591_7, 0.016_756_347_7],
    [0.011_721_894_3, -0.008_284_442, 0.988_394_858_5],
];
const D60_TO_D65: M3 = [
    [0.987_224, -0.006_113_27, 0.015_953_3],
    [-0.007_598_36, 1.001_86, 0.005_330_02],
    [0.003_072_57, -0.005_095_95, 1.081_68],
];
const XYZ_TO_REC709: M3 = [
    [3.240_969_942, -1.537_383_178, -0.498_610_76],
    [-0.969_243_636, 1.875_967_502, 0.041_555_057],
    [0.055_630_08, -0.203_976_959, 1.056_971_514],
];
const AP1_RGB2Y: [f64; 3] = [0.272_228_716_8, 0.674_081_765_8, 0.053_689_517_4];

/// The B-spline basis both tone scales evaluate.
const SPLINE: M3 = [[0.5, -1.0, 0.5], [-1.0, 1.0, 0.5], [0.5, 0.0, 0.0]];

fn spline(logx: f64, lo: f64, hi: f64, coefs: &[f64], knots: usize) -> f64 {
    let coord = (knots - 1) as f64 * (logx - lo) / (hi - lo);
    let j = (coord.floor() as usize).min(knots - 2);
    let t = coord - j as f64;
    let cf = [coefs[j], coefs[j + 1], coefs[j + 2]];
    let basis = [
        cf[0] * SPLINE[0][0] + cf[1] * SPLINE[1][0] + cf[2] * SPLINE[2][0],
        cf[0] * SPLINE[0][1] + cf[1] * SPLINE[1][1] + cf[2] * SPLINE[2][1],
        cf[0] * SPLINE[0][2] + cf[1] * SPLINE[1][2] + cf[2] * SPLINE[2][2],
    ];
    t * t * basis[0] + t * basis[1] + basis[2]
}

const HALF_MIN: f64 = 5.960_464_477_539_063e-8;

/// The RRT's tone scale, `segmented_spline_c5_fwd`.
fn c5(x: f64) -> f64 {
    const LOW: [f64; 6] = [
        -4.0,
        -4.0,
        -3.157_376_577_3,
        -0.485_249_995_8,
        1.847_732_470_6,
        1.847_732_470_6,
    ];
    const HIGH: [f64; 6] = [
        -0.718_548_242_5,
        2.081_030_717_2,
        3.668_124_123_7,
        4.0,
        4.0,
        4.0,
    ];
    let (min_x, min_y): (f64, f64) = (0.18 * 2f64.powi(-15), 0.0001);
    let mid_x: f64 = 0.18;
    let (max_x, max_y): (f64, f64) = (0.18 * 2f64.powi(18), 10000.0);
    let logx = x.max(HALF_MIN).log10();
    let logy = if logx <= min_x.log10() {
        min_y.log10()
    } else if logx < mid_x.log10() {
        spline(logx, min_x.log10(), mid_x.log10(), &LOW, 4)
    } else if logx < max_x.log10() {
        spline(logx, mid_x.log10(), max_x.log10(), &HIGH, 4)
    } else {
        max_y.log10()
    };
    10f64.powf(logy)
}

/// The 48-nit ODT tone scale, `segmented_spline_c9_fwd`.
fn c9(x: f64) -> f64 {
    const LOW: [f64; 10] = [
        -1.698_970_004_3,
        -1.698_970_004_3,
        -1.4779,
        -1.2291,
        -0.8648,
        -0.448,
        0.00518,
        0.451_108_033_4,
        0.911_374_441_4,
        0.911_374_441_4,
    ];
    const HIGH: [f64; 10] = [
        0.515_438_696_5,
        0.847_043_778_3,
        1.1358,
        1.3802,
        1.5197,
        1.5985,
        1.6467,
        1.674_609_135_7,
        1.687_873_339,
        1.687_873_339,
    ];
    let min_x = c5(0.18 * 2f64.powf(-6.5));
    let mid_x = c5(0.18);
    let max_x = c5(0.18 * 2f64.powf(6.5));
    let (min_y, max_y, slope_high) = (0.02f64, 48.0f64, 0.04);
    let logx = x.max(HALF_MIN).log10();
    let logy = if logx <= min_x.log10() {
        min_y.log10()
    } else if logx < mid_x.log10() {
        spline(logx, min_x.log10(), mid_x.log10(), &LOW, 8)
    } else if logx < max_x.log10() {
        spline(logx, mid_x.log10(), max_x.log10(), &HIGH, 8)
    } else {
        logx * slope_high + (max_y.log10() - slope_high * max_x.log10())
    };
    10f64.powf(logy)
}

fn desaturate(v: [f64; 3], sat: f64) -> [f64; 3] {
    let y = AP1_RGB2Y[0] * v[0] + AP1_RGB2Y[1] * v[1] + AP1_RGB2Y[2] * v[2];
    v.map(|c| (1.0 - sat) * y + sat * c)
}

/// The Reference Rendering Transform: ACES2065-1 in, OCES out.
fn rrt(mut aces: [f64; 3]) -> [f64; 3] {
    const TINY: f64 = 1e-10;
    let max = aces[0].max(aces[1]).max(aces[2]);
    let min = aces[0].min(aces[1]).min(aces[2]);
    let saturation = (max.max(TINY) - min.max(TINY)) / max.max(1e-2);
    // Glow: lift dark, saturated colours a touch.
    let (r, g, b) = (aces[0], aces[1], aces[2]);
    let chroma = (b * (b - g) + g * (g - r) + r * (r - b)).max(0.0).sqrt();
    let yc = (b + g + r + 1.75 * chroma) / 3.0;
    let x = (saturation - 0.4) / 0.2;
    let t = (1.0 - (x / 2.0).abs()).max(0.0);
    let s = (1.0 + x.signum() * (1.0 - t * t)) / 2.0;
    let gain = 0.05 * s;
    let mid = 0.08;
    let glow = if yc <= 2.0 / 3.0 * mid {
        gain
    } else if yc >= 2.0 * mid {
        0.0
    } else {
        gain * (mid / yc - 0.5)
    };
    aces = aces.map(|c| c * (1.0 + glow));
    // Red modifier: pull saturated reds' red down towards the pivot.
    let hue = if aces[0] == aces[1] && aces[1] == aces[2] {
        0.0
    } else {
        let h = (3f64.sqrt() * (aces[1] - aces[2]))
            .atan2(2.0 * aces[0] - aces[1] - aces[2])
            .to_degrees();
        if h < 0.0 {
            h + 360.0
        } else {
            h
        }
    };
    let centred = if hue > 180.0 {
        hue - 360.0
    } else if hue < -180.0 {
        hue + 360.0
    } else {
        hue
    };
    let weight = cubic_basis_shaper(centred, 135.0);
    aces[0] += weight * saturation * (0.03 - aces[0]) * (1.0 - 0.82);
    let aces = aces.map(|c| c.max(0.0));
    let pre = mul(&AP0_TO_AP1, aces).map(|c| c.max(0.0));
    let pre = desaturate(pre, 0.96);
    mul(&AP1_TO_AP0, pre.map(c5))
}

fn cubic_basis_shaper(x: f64, w: f64) -> f64 {
    const M: [[f64; 4]; 4] = [
        [-1.0 / 6.0, 3.0 / 6.0, -3.0 / 6.0, 1.0 / 6.0],
        [3.0 / 6.0, -6.0 / 6.0, 3.0 / 6.0, 0.0],
        [-3.0 / 6.0, 0.0, 3.0 / 6.0, 0.0],
        [1.0 / 6.0, 4.0 / 6.0, 1.0 / 6.0, 0.0],
    ];
    let knots = [-w / 2.0, -w / 4.0, 0.0, w / 4.0, w / 2.0];
    if !(x > knots[0] && x < knots[4]) {
        return 0.0;
    }
    let coord = (x - knots[0]) * 4.0 / w;
    let j = (coord.floor() as usize).min(3);
    let t = coord - j as f64;
    let m = [t * t * t, t * t, t, 1.0];
    let col = 3 - j;
    (m[0] * M[0][col] + m[1] * M[1][col] + m[2] * M[2][col] + m[3] * M[3][col]) * 1.5
}

/// The ODT, Rec. 709 at 100 nits in a dim surround, to display-referred
/// CIE XYZ (D65).
fn odt(oces: [f64; 3]) -> [f64; 3] {
    let pre = mul(&AP0_TO_AP1, oces);
    let post = pre.map(c9);
    let mut cv = post.map(|y| (y - 0.02) / (48.0 - 0.02));
    // Dim surround: a gamma of 0.9811 on luminance.
    let xyz = mul(&AP1_TO_XYZ, cv);
    let sum = xyz[0] + xyz[1] + xyz[2];
    if sum > 0.0 {
        let (x, y) = (xyz[0] / sum, xyz[1] / sum);
        let big_y = xyz[1].max(0.0).powf(0.9811);
        let xyz = [
            x * big_y / y.max(1e-10),
            big_y,
            (1.0 - x - y) * big_y / y.max(1e-10),
        ];
        cv = mul(&XYZ_TO_AP1, xyz);
    }
    let cv = desaturate(cv, 0.93);
    mul(&D60_TO_D65, mul(&AP1_TO_XYZ, cv))
}

/// ACES 1.0 SDR video from ACES2065-1 to display-referred CIE XYZ (D65):
/// the RRT and the Rec. 709 100-nit dim-surround ODT — OpenColorIO's
/// built-in `ACES-OUTPUT - ACES2065-1_to_CIE-XYZ-D65 - SDR-VIDEO_1.0`.
pub fn aces_1_sdr_video_xyz(aces: [f64; 3]) -> [f64; 3] {
    odt(rrt(aces))
}

/// ACES 1.0 SDR video on a linear Rec. 709 scene colour: the colour a
/// Rec. 709 display shows, as linear Rec. 709 — unclamped (white sits near
/// 1, very bright colours a little over), for the caller to clamp and encode.
pub fn aces_1_sdr_video(c: [f32; 3]) -> [f32; 3] {
    let aces = mul(&REC709_TO_AP0, c.map(|v| v as f64));
    let xyz = odt(rrt(aces));
    mul(&XYZ_TO_REC709, xyz).map(|v| v as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OpenColorIO 2.5's built-in `SDR-VIDEO_1.0`, in Blender 5.1: linear
    /// Rec. 709 → ACES2065-1 through Blender's config, the built-in transform
    /// to XYZ D65, then XYZ → linear Rec. 709.
    const OCIO: [([f32; 3], [f32; 3]); 20] = [
        ([0.0005; 3], [0.0; 3]),
        ([0.005; 3], [0.000_274_4; 3]),
        ([0.02; 3], [0.003_193_2; 3]),
        ([0.05; 3], [0.014_258_1; 3]),
        ([0.18; 3], [0.104_062_4; 3]),
        ([0.5; 3], [0.376_449_2; 3]),
        ([1.0; 3], [0.624_320_6; 3]),
        ([2.0; 3], [0.794_812_3; 3]),
        ([4.0; 3], [0.901_270_2; 3]),
        ([8.0; 3], [0.964_953_7; 3]),
        ([16.0; 3], [0.999_409_1; 3]),
        ([64.0; 3], [1.038_689_1; 3]),
        ([0.8, 0.05, 0.05], [0.500_056_9, 0.019_550_3, 0.021_039_4]),
        ([0.05, 0.6, 0.1], [0.033_387_9, 0.442_971_5, 0.065_355]),
        ([0.05, 0.1, 0.9], [0.010_040_2, 0.044_647_5, 0.598_372_3]),
        ([1.5, 0.9, 0.2], [0.757_800_6, 0.597_724_8, 0.205_565_7]),
        ([0.3, 0.2, 0.6], [0.208_965_5, 0.125_980_3, 0.432_536_7]),
        ([4.0, 0.5, 0.1], [1.022_632_4, 0.512_437_5, 0.142_544_9]),
        ([0.02, 0.03, 0.2], [0.000_011, 0.006_200_3, 0.108_395_3]),
        ([10.0, 8.0, 2.0], [0.983_511_6, 0.965_467_8, 0.855_400_1]),
    ];

    #[test]
    fn matches_opencolorio_s_aces_1_sdr_video() {
        let mut worst = 0.0f32;
        for (input, want) in OCIO {
            let got = aces_1_sdr_video(input);
            for k in 0..3 {
                let err = (got[k] - want[k]).abs();
                worst = worst.max(err);
                assert!(err < 2e-3, "{input:?}: {got:?} against OCIO {want:?}");
            }
        }
        eprintln!("worst difference from OCIO: {worst}");
    }
}
