use std::sync::Arc;

use crate::math::Color;
use crate::textures::Texture;

/// Area light shaped like a rectangle — a softbox, a window, a strip.
///
/// Shaded as an area light, not as an approximation: the diffuse term is the
/// exact form factor over the quad, and the specular is a representative point
/// on the rectangle with the lobe widened by the light's angular size, so a
/// large panel gives a large soft highlight and a narrow one gives a hard
/// line. Anisotropy and iridescence apply, because it goes through the same
/// BRDF as every other light.
///
/// It emits along its local **−Z** and is single-sided, like three.js: a
/// surface behind it receives nothing. Orient it with the object's rotation.
///
/// This is what to reach for when a punctual light is doing nothing. Metal has
/// no diffuse term — it mirrors what is around it rather than responding to a
/// light — so a zero-area source contributes a near-delta specular that a
/// roughness of 0.25 all but swallows. An area light is something a rail can
/// actually reflect.
///
/// The path tracer treats it as Cycles treats an area light: a surface a ray
/// can *hit*, so it shows in mirrors, chrome and glass — the strip of light
/// down a bottle is a reflection of the softbox — and one that casts no
/// shadow and is seen only from its emitting side. Hide it from the camera
/// with [`RayVisibility::HIDDEN_FROM_CAMERA`](crate::core::RayVisibility).
/// `shape`, `spread` and `map` are the path tracer's; the raster renderers
/// light with the full rectangle, all of it, evenly.
#[derive(Debug, Clone)]
pub struct RectAreaLight {
    pub color: Color,
    pub intensity: f32,
    pub width: f32,
    pub height: f32,
    /// The emitting outline within `width × height`: the rectangle itself,
    /// or the ellipse inscribed in it (a disc when the two are equal).
    pub shape: AreaShape,
    /// The angle, in radians, the light spreads over — Cycles's *spread*.
    /// π (the default) is a bare panel, emitting over the whole hemisphere;
    /// smaller is a softbox with a honeycomb grid, the light falling off to
    /// nothing at half this angle from the axis, as through the grid's
    /// cells. Straight down the axis it is as bright either way.
    pub spread: f32,
    /// A texture multiplying the light's colour across its face — a
    /// gradient softbox, a window, a logo. UV (0, 0) is the corner at
    /// local (−x, −y). Read as linear colour (an sRGB texture is decoded).
    /// See [`crate::textures::procedural::softbox_gradient`].
    pub map: Option<Arc<Texture>>,
    /// A light portal: an opening — a window, a skylight — that the sky's
    /// light comes in by. It gives no light of its own. The path tracer aims
    /// sky samples through it, which is what clears the noise from a room
    /// lit through a small window; the picture it settles on is the same.
    /// The raster renderers ignore a portal. Place it in the opening, facing
    /// either way. See [`as_portal`](Self::as_portal).
    pub portal: bool,
}

/// The outline of a [`RectAreaLight`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AreaShape {
    #[default]
    Rectangle,
    /// The ellipse inscribed in the rectangle: a disc, or an oval.
    Ellipse,
}

impl Default for RectAreaLight {
    fn default() -> Self {
        Self::new(Color::WHITE, 1.0, 10.0, 10.0)
    }
}

impl RectAreaLight {
    pub const fn new(color: Color, intensity: f32, width: f32, height: f32) -> Self {
        Self {
            color,
            intensity,
            width,
            height,
            shape: AreaShape::Rectangle,
            spread: std::f32::consts::PI,
            map: None,
            portal: false,
        }
    }

    /// A light portal of this width and height: see [`portal`](Self::portal).
    pub const fn portal(width: f32, height: f32) -> Self {
        let mut p = Self::new(Color::WHITE, 0.0, width, height);
        p.portal = true;
        p
    }

    /// This light's outline as a portal: no light of its own (its intensity
    /// becomes 0, so the raster renderers draw nothing for it).
    pub fn as_portal(mut self) -> Self {
        self.portal = true;
        self.intensity = 0.0;
        self
    }

    /// A disc (or, unequal, an ellipse) of these width and height.
    pub fn ellipse(color: Color, intensity: f32, width: f32, height: f32) -> Self {
        Self {
            shape: AreaShape::Ellipse,
            ..Self::new(color, intensity, width, height)
        }
    }

    /// With [`spread`](Self::spread) set.
    pub fn with_spread(mut self, spread: f32) -> Self {
        self.spread = spread;
        self
    }

    /// With [`map`](Self::map) set.
    pub fn with_map(mut self, map: Arc<Texture>) -> Self {
        self.map = Some(map);
        self
    }
}
