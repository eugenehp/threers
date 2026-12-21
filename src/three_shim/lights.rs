//! Lights: the direction a targeted light shines in, the shadow camera's
//! defaults, the photometric power ↔ intensity conversions of `PointLight`,
//! `SpotLight` and `RectAreaLight`, the key a spot light's cookie is compared
//! by, and `SphericalHarmonics3` (the coefficients of a `LightProbe`).
//!
//! Each follows three.js r165's own operation order, so the last bits agree.

use std::f64::consts::PI;

use super::math::{m4_invert, Mat4};

/// `Light._lightDirection`: from the light toward its target's world
/// position, in the light's own frame (the inverse of the light's world
/// matrix's linear part applied to the world-space offset). The zero vector
/// when the light's matrix is singular, as three.js's `invert` gives zeros.
pub fn light_direction(light_world: &Mat4, target_world: &Mat4) -> [f64; 3] {
    let (e, t) = (light_world, target_world);
    let dx = t[12] - e[12];
    let dy = t[13] - e[13];
    let dz = t[14] - e[14];
    let inv = m4_invert(light_world);
    [
        inv[0] * dx + inv[4] * dy + inv[8] * dz,
        inv[1] * dx + inv[5] * dy + inv[9] * dz,
        inv[2] * dx + inv[6] * dy + inv[10] * dz,
    ]
}

/// `PointLight.power`: lumens from candela, over the full sphere.
pub fn point_power(intensity: f64) -> f64 {
    intensity * 4.0 * PI
}

/// `PointLight.power = p`: the intensity that gives it.
pub fn point_intensity(power: f64) -> f64 {
    power / (4.0 * PI)
}

/// `SpotLight.power`: three.js uses π whatever the cone (physically it would
/// be the cone's solid angle).
pub fn spot_power(intensity: f64) -> f64 {
    intensity * PI
}

/// `SpotLight.power = p`.
pub fn spot_intensity(power: f64) -> f64 {
    power / PI
}

/// `RectAreaLight.power`: intensity is nits, times the area and π.
pub fn rect_area_power(intensity: f64, width: f64, height: f64) -> f64 {
    intensity * width * height * PI
}

/// `RectAreaLight.power = p`.
pub fn rect_area_intensity(power: f64, width: f64, height: f64) -> f64 {
    power / (width * height * PI)
}

/// `SpotLight`'s default `angle`, `Math.PI / 3`.
pub const SPOT_DEFAULT_ANGLE: f64 = PI / 3.0;

/// The shadow frustum's planes, in the order the shim defines its
/// `shadow.camera` properties and `setShadowCamera` takes them.
pub const SHADOW_CAMERA_KEYS: [&str; 6] = ["left", "right", "top", "bottom", "near", "far"];

/// A new light's `shadow.camera`: the box around the origin the renderer's
/// directional shadow uses before an app sets its own.
pub const SHADOW_CAMERA_DEFAULTS: [f64; 6] = [-5.0, 5.0, 5.0, -5.0, 0.1, 500.0];

/// A new light's `shadow.mapSize` (three.js's 512 × 512).
pub const SHADOW_MAP_SIZE: f64 = 512.0;

/// A new light's `shadow.radius` (three.js's PCF blur radius, 1).
pub const SHADOW_RADIUS: f64 = 1.0;

/// `_lightMapKey`: a number that changes when a light's `map` does — another
/// texture (its `id`, counted from 1) or the same one marked `needsUpdate`
/// (its `version`). Zero for no map.
pub fn light_map_key(id: f64, version: f64) -> f64 {
    id * 4096.0 + version
}

/// three.js `SphericalHarmonics3`: nine RGB coefficients, coefficient `i` at
/// `[3i, 3i + 3)`, bands 0 to 2 in three.js's order.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sh3(pub [f64; 27]);

impl Sh3 {
    fn coeff(&self, i: usize) -> [f64; 3] {
        [self.0[3 * i], self.0[3 * i + 1], self.0[3 * i + 2]]
    }

    /// `target.copy(c[0]).multiplyScalar(k0)` then
    /// `target.addScaledVector(c[i], s[i])` for i in 1..9.
    fn weighted(&self, k0: f64, s: [f64; 8]) -> [f64; 3] {
        let c0 = self.coeff(0);
        let mut t = [c0[0] * k0, c0[1] * k0, c0[2] * k0];
        for (i, s) in s.iter().enumerate() {
            let c = self.coeff(i + 1);
            for k in 0..3 {
                t[k] += c[k] * s;
            }
        }
        t
    }

    /// `getAt(normal, target)`: the radiance toward the unit `normal`.
    pub fn get_at(&self, normal: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = normal;
        self.weighted(
            0.282095,
            [
                0.488603 * y,
                0.488603 * z,
                0.488603 * x,
                1.092548 * (x * y),
                1.092548 * (y * z),
                0.315392 * (3.0 * z * z - 1.0),
                1.092548 * (x * z),
                0.546274 * (x * x - y * y),
            ],
        )
    }

    /// `getIrradianceAt(normal, target)`: the radiance convolved with the
    /// cosine lobe around the unit `normal`.
    pub fn get_irradiance_at(&self, normal: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = normal;
        self.weighted(
            0.886227,
            [
                2.0 * 0.511664 * y,
                2.0 * 0.511664 * z,
                2.0 * 0.511664 * x,
                2.0 * 0.429043 * x * y,
                2.0 * 0.429043 * y * z,
                0.743125 * z * z - 0.247708,
                2.0 * 0.429043 * x * z,
                0.429043 * (x * x - y * y),
            ],
        )
    }

    /// `add(sh)`.
    pub fn add(&mut self, sh: &Sh3) {
        for (a, b) in self.0.iter_mut().zip(sh.0) {
            *a += b;
        }
    }

    /// `addScaledSH(sh, s)`.
    pub fn add_scaled(&mut self, sh: &Sh3, s: f64) {
        for (a, b) in self.0.iter_mut().zip(sh.0) {
            *a += b * s;
        }
    }

    /// `scale(s)`.
    pub fn scale(&mut self, s: f64) {
        for a in &mut self.0 {
            *a *= s;
        }
    }

    /// `lerp(sh, alpha)`: each coefficient's `Vector3.lerp`.
    pub fn lerp(&mut self, sh: &Sh3, alpha: f64) {
        for (a, b) in self.0.iter_mut().zip(sh.0) {
            *a += (b - *a) * alpha;
        }
    }

    /// `equals(sh)`: every coefficient `===`.
    pub fn equals(&self, sh: &Sh3) -> bool {
        self.0 == sh.0
    }

    /// `SphericalHarmonics3.getBasisAt(normal, shBasis)`.
    pub fn basis_at(normal: [f64; 3]) -> [f64; 9] {
        let [x, y, z] = normal;
        [
            0.282095,
            0.488603 * y,
            0.488603 * z,
            0.488603 * x,
            1.092548 * x * y,
            1.092548 * y * z,
            0.315392 * (3.0 * z * z - 1.0),
            1.092548 * x * z,
            0.546274 * (x * x - y * y),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Inputs and outputs printed by three.js 0.165.0 (17 significant digits):
    // two SH3s from `fromArray`, a unit normal from `Vector3.normalize`.
    const A: [f64; 27] = [
        0.26596818599520561,
        0.81836768414311356,
        -0.47685252681764367,
        -0.69548803880038890,
        0.65607213611328841,
        0.52642547360258551,
        -0.79172618397450301,
        -0.32240635401314433,
        0.87480675125547835,
        0.096978287069499652,
        -0.89979698796571006,
        0.13488948869665712,
        0.86503745205190485,
        -0.35780011480928964,
        -0.77283630234893652,
        0.55695151990803538,
        0.62931602848958801,
        -0.71911933079365231,
        -0.44400689546110050,
        0.83353501861247326,
        0.22921409955963157,
        -0.89260096809880329,
        0.00079934112513943805,
        0.89239498669272699,
        -0.23075970266971002,
        -0.83293075230419766,
        0.44539678579735975,
    ];
    const B: [f64; 27] = [
        1.2740865511936141,
        1.1922570696615866,
        0.68037573662714446,
        -0.076919821828392868,
        -0.80647009561648331,
        -1.2451234088190173,
        -1.2346557724065452,
        -0.77884290432999137,
        -0.042098313087642149,
        0.70983130657614280,
        1.2057219599672462,
        1.2667039225436976,
        0.87078075865282445,
        0.16076352307184411,
        -0.60724175259743929,
        -1.1562125208108569,
        -1.2881328491840474,
        -0.95541855229985306,
        -0.27808099602669517,
        0.49956147791229655,
        1.0970101463522399,
        1.2987629061156896,
        1.0320467369456789,
        0.39306721840715264,
        -0.38769320405076324,
        -1.0286111508718927,
        -1.2985049778410465,
    ];
    const N: [f64; 3] = [
        0.30304576336566319,
        -0.50507627227610530,
        0.80812203564176854,
    ];

    #[test]
    fn sh3_get_at_matches_three() {
        assert_eq!(
            Sh3(A).get_at(N),
            [
                -0.79718176138573826,
                -0.085724882008587674,
                0.81927211952761825
            ]
        );
    }

    #[test]
    fn sh3_irradiance_matches_three() {
        assert_eq!(
            Sh3(A).get_irradiance_at(N),
            [
                -0.61507051480538544,
                -0.076357872023291140,
                0.63474709761803294
            ]
        );
    }

    #[test]
    fn sh3_basis_matches_three() {
        assert_eq!(
            Sh3::basis_at(N),
            [
                0.28209499999999998,
                -0.24678178186292188,
                0.39485085098067502,
                0.14806906911775314,
                -0.16722673469387753,
                -0.44593795918367340,
                0.30251885714285709,
                0.26756277551020408,
                -0.089187591836734678,
            ]
        );
    }

    #[test]
    fn sh3_lerp_matches_three() {
        let mut a = Sh3(A);
        a.lerp(&Sh3(B), 0.37);
        let want = [
            0.63897198111861675,
            0.95670675678494854,
            -0.048678069343072061,
            -0.46661779852075036,
            0.11493151037327287,
            -0.12904761289340749,
            -0.95561013169435860,
            -0.49128787763037773,
            0.53555187744852373,
            0.32373390428695759,
            -0.12075497723051631,
            0.55366082922006199,
            0.86716247549424508,
            -0.16593156879327015,
            -0.71156631894088251,
            -0.076919175157954767,
            -0.080140056249657032,
            -0.80655004275094655,
            -0.38261431267037055,
            0.70996480855340782,
            0.55029863687289660,
            -0.081796334639441026,
            0.38236087757873904,
            0.70764371242706448,
            -0.28882509818069974,
            -0.90533249977424479,
            -0.19984686674885055,
        ];
        assert_eq!(a.0, want);
    }

    #[test]
    fn sh3_add_scaled_scale_add_match_three() {
        // `a.clone().addScaledSH(b, -0.6).scale(1.9).add(b)`.
        let mut a = Sh3(A);
        a.add_scaled(&Sh3(B), -0.6);
        a.scale(1.9);
        a.add(&Sh3(B));
        let want = [
            0.32696743622378477,
            1.3879826101192936,
            -1.0012724040813232,
            -1.3106584986647638,
            1.3594428720015554,
            1.1745256770795747,
            -1.3314279414146393,
            -0.50353406601877548,
            1.6680265912176786,
            0.084882362511389475,
            -1.8784153515302635,
            0.078951479367531219,
            1.5216618526872239,
            -0.70232711136770831,
            -1.3833751290993379,
            1.2200776407387870,
            1.3760390530159838,
            -1.2325681311859600,
            -0.80468176193235363,
            1.5137779284559776,
            0.28192536867398643,
            -1.8777686462439229,
            -0.14296779503462997,
            1.6405210641391799,
            -0.38416638650534224,
            -1.4385628682559106,
            1.0280445899127295,
        ];
        assert_eq!(a.0, want);
        assert!(a.equals(&a.clone()));
        assert!(!a.equals(&Sh3(A)));
    }

    #[test]
    fn power_round_trips() {
        assert_eq!(point_power(1.0), 4.0 * PI);
        assert_eq!(point_intensity(point_power(2.5)), 2.5);
        assert_eq!(spot_power(2.0), 2.0 * PI);
        assert_eq!(spot_intensity(PI), 1.0);
        assert_eq!(rect_area_power(1.0, 2.0, 3.0), 6.0 * PI);
        assert!(
            (rect_area_intensity(rect_area_power(0.7, 2.0, 3.0), 2.0, 3.0) - 0.7).abs() < 1e-15
        );
    }

    #[test]
    fn light_direction_in_light_frame() {
        // A light at (0, 10, 0) turned 90° about z ((x, y) → (−y, x)), its
        // target at the origin: world −y is the light's local −x.
        let mut light = [0.0; 16];
        light[1] = 1.0; // column 0 = (0, 1, 0)
        light[4] = -1.0; // column 1 = (−1, 0, 0)
        light[10] = 1.0;
        light[13] = 10.0;
        light[15] = 1.0;
        let mut target = [0.0; 16];
        for i in [0, 5, 10, 15] {
            target[i] = 1.0;
        }
        let d = light_direction(&light, &target);
        assert_eq!(d, [-10.0, 0.0, 0.0]);
        // A singular matrix inverts to zeros, as in three.js.
        assert_eq!(light_direction(&[0.0; 16], &target), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn map_key_changes_with_texture_and_version() {
        assert_eq!(light_map_key(1.0, 0.0), 4096.0);
        assert_ne!(light_map_key(1.0, 1.0), light_map_key(2.0, 0.0));
    }
}
