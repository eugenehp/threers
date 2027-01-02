//! A clear sky worked out from where the sun is: the light that
//! [`SkyMaterial`] draws, on the CPU.
//!
//! The raster renderers draw a `SkyMaterial` dome with the Preetham model in
//! their shader, as three.js's `Sky` does. [`sky_radiance`] is that shader's
//! arithmetic, and [`sky_environment`] fills a cube with it, so the same sky
//! can light a scene: as `scene.environment`, for the raster renderers'
//! image-based light and for the path tracer, which samples it by its
//! brightness and so finds the sun.
//!
//! ```
//! use threers::extras::sky::{sky_environment, sky_radiance};
//! use threers::materials::SkyMaterial;
//! use threers::Vector3;
//!
//! let sky = SkyMaterial { sun_position: Vector3::new(1.0, 0.4, 0.0), ..Default::default() };
//! let up = sky_radiance(&sky, Vector3::new(0.0, 1.0, 0.0));
//! assert!(up.z > up.x, "blue overhead");
//! let cube = sky_environment(&sky, 32);
//! assert_eq!(cube.size, 32);
//! ```

use crate::materials::SkyMaterial;
use crate::math::Vector3;
use crate::textures::CubeTexture;

/// The light from `direction` under a sky, linear and before tone mapping:
/// what the `SkyMaterial` shader works out for a fragment that way from the
/// camera. Below the horizon it goes on as the shader does, a haze that
/// mirrors the sky just above.
pub fn sky_radiance(sky: &SkyMaterial, direction: Vector3) -> Vector3 {
    use std::f32::consts::{E, PI};
    const CUTOFF_ANGLE: f32 = 1.611_073_1;
    const STEEPNESS: f32 = 1.5;
    const EE: f32 = 1000.0;
    let each = |f: &dyn Fn(usize) -> f32| Vector3::new(f(0), f(1), f(2));
    let direction = direction.normalize();
    let sun = sky.sun_position.normalize();

    let sunfade = 1.0 - (1.0 - (sky.sun_position.y / 450_000.0).exp()).clamp(0.0, 1.0);
    let rayleigh = sky.rayleigh - (1.0 - sunfade);
    let beta_r = [5.804_543e-6, 1.356_291_1e-5, 3.026_590_2e-5].map(|c: f32| c * rayleigh);
    let mie = 0.434 * (0.2 * sky.turbidity * 1.0e-17) * sky.mie_coefficient;
    let beta_m = [1.839_991_9e14, 2.779_802_4e14, 4.079_048e14].map(|c: f32| c * mie);

    let sun_up = sun.y.clamp(-1.0, 1.0);
    let sun_e = EE * (1.0 - E.powf(-((CUTOFF_ANGLE - sun_up.acos()) / STEEPNESS))).max(0.0);

    let zenith = direction.y.max(0.0).acos();
    let inv = 1.0 / (zenith.cos() + 0.15 * (93.885 - zenith.to_degrees()).max(0.001).powf(-1.253));
    let (s_r, s_m) = (8.4e3 * inv, 1.25e3 * inv);
    let fex = [0, 1, 2].map(|k| (-(beta_r[k] * s_r + beta_m[k] * s_m)).exp());

    let cos = direction.dot(sun);
    let r_phase = 0.059_683_104 * (1.0 + (cos * 0.5 + 0.5).powi(2));
    let g = sky.mie_directional_g;
    let m_phase =
        0.079_577_47 * (1.0 - g * g) / (1.0 - 2.0 * g * cos + g * g).max(0.0001).powf(1.5);
    let ratio = [0, 1, 2].map(|k| {
        (beta_r[k] * r_phase + beta_m[k] * m_phase) / (beta_r[k] + beta_m[k]).max(1.0e-12)
    });
    let low = (1.0 - sun.y).powi(5).clamp(0.0, 1.0);
    let lin = each(&|k| {
        let a = (sun_e * ratio[k] * (1.0 - fex[k])).max(0.0).powf(1.5);
        let b = (sun_e * ratio[k] * fex[k]).max(0.0).sqrt();
        a * (1.0 + (b - 1.0) * low)
    });
    let disk = {
        let t = ((cos - 0.999_956_7) / (0.999_976_7 - 0.999_956_7)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let l0 = each(&|k| 0.1 * fex[k] + sun_e * 19000.0 * fex[k] * disk);
    let tint = [0.0, 0.0003, 0.00075];
    let power = 1.0 / (1.2 + 1.2 * sunfade);
    each(&|k| {
        let c = ((lin.to_array()[k] + l0.to_array()[k]) * 0.04 + tint[k]).max(0.0);
        c.powf(power)
    })
    .max(Vector3::ZERO)
    .min(Vector3::new(PI * 2.0e4, PI * 2.0e4, PI * 2.0e4))
}

/// The direction the middle of a cube face's texel looks: `face` in
/// [`CubeTexture`] order (+X, −X, +Y, −Y, +Z, −Z), `u` and `v` from 0 to 1
/// across and down the face.
pub fn cube_direction(face: usize, u: f32, v: f32) -> Vector3 {
    let (s, t) = (2.0 * u - 1.0, 2.0 * v - 1.0);
    match face {
        0 => Vector3::new(1.0, -t, -s),
        1 => Vector3::new(-1.0, -t, s),
        2 => Vector3::new(s, 1.0, t),
        3 => Vector3::new(s, -1.0, -t),
        4 => Vector3::new(s, -t, 1.0),
        _ => Vector3::new(-s, -t, -1.0),
    }
    .normalize()
}

/// A sky as an environment: a cube of `size` texels a side, in linear light
/// with the sun far above one.
///
/// The sun's disc is half a degree across, which is less than a texel of a
/// small cube. So each texel holds the mean of the sky over it, from a few
/// looks spread across it, and the disc gives the light it should whatever
/// the size: at 64 a side it is a bright texel, from 256 a disc.
pub fn sky_environment(sky: &SkyMaterial, size: u32) -> CubeTexture {
    let size = size.max(1);
    let n = size as usize;
    // A texel half a degree wide sees the disc whole; wider ones look more
    // often so that they do not step over it.
    let looks = ((90.0 / size as f32 / 0.12).ceil() as usize).clamp(1, 12);
    let sun = sky.sun_position.normalize();
    let near = (1.5 * std::f32::consts::FRAC_PI_2 / size as f32 + 0.01).cos();
    let faces: [Vec<f32>; 6] = std::array::from_fn(|face| {
        let mut out = Vec::with_capacity(n * n * 4);
        for y in 0..n {
            for x in 0..n {
                let middle = cube_direction(
                    face,
                    (x as f32 + 0.5) / n as f32,
                    (y as f32 + 0.5) / n as f32,
                );
                // Only the texels round the sun need more than one look.
                let k = if middle.dot(sun) > near { looks } else { 1 };
                let mut sum = Vector3::ZERO;
                for j in 0..k {
                    for i in 0..k {
                        let u = (x as f32 + (i as f32 + 0.5) / k as f32) / n as f32;
                        let v = (y as f32 + (j as f32 + 0.5) / k as f32) / n as f32;
                        sum = sum + sky_radiance(sky, cube_direction(face, u, v));
                    }
                }
                let c = sum * (1.0 / (k * k) as f32);
                out.extend([c.x, c.y, c.z, 1.0]);
            }
        }
        out
    });
    CubeTexture::new_f32(size, faces)
}
