use super::ShadowSettings;
use crate::math::{Color, Vector3};
use crate::textures::Texture;
use std::sync::Arc;

/// Conical light from `position` along `direction`, with an outer half-angle
/// and a `penumbra` (0..=1) fading region at the cone's edge.
#[derive(Debug, Clone)]
pub struct SpotLight {
    pub color: Color,
    pub intensity: f32,
    pub direction: Vector3,
    /// Cutoff distance, 0 for none. With one, a clustered light list
    /// evaluates the light only inside its cone and range; see
    /// [`PointLight::distance`](super::PointLight::distance).
    pub distance: f32,
    pub decay: f32,
    /// Half-angle of the cone in radians.
    pub angle: f32,
    /// Soft edge as a fraction of the angle. 0 = hard, 1 = entire cone.
    pub penumbra: f32,
    pub cast_shadow: bool,
    pub shadow: ShadowSettings,
    /// three.js `SpotLight.map` (r162+): a texture projected from the light
    /// through its cone — a cookie, or gobo — that multiplies its colour.
    ///
    /// The projection is the light's shadow camera (a square frustum `2 ·
    /// angle` wide, looking along `direction` with +Y up), whether or not the
    /// light casts shadows. UV (0, 0) is the frustum's lower left, as three.js
    /// has it, and light outside the frustum is not tinted. Colour textures are
    /// decoded from sRGB. The texture's offset, repeat and rotation apply, so
    /// a gobo can be turned without a new image; it is resampled to at most
    /// 1024² once, with mipmaps. Fur, sand and snow take it as meshes do,
    /// and so does refracting glass (`TransparencyMode::Refract`) on Metal and
    /// native wgpu; on WebGL2 and in a browser's WebGPU, whose sixteen texture
    /// units that pass already uses, glass is lit without it.
    pub map: Option<Arc<Texture>>,
}

impl Default for SpotLight {
    fn default() -> Self {
        Self::new(Color::WHITE, 1.0)
    }
}

impl SpotLight {
    pub fn new(color: Color, intensity: f32) -> Self {
        Self {
            color,
            intensity,
            direction: Vector3::new(0.0, -1.0, 0.0),
            distance: 0.0,
            decay: 2.0,
            angle: std::f32::consts::FRAC_PI_4,
            penumbra: 0.0,
            cast_shadow: false,
            shadow: ShadowSettings::default(),
            map: None,
        }
    }
}
