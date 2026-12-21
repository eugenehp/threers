//! What the path tracer does with an object beyond drawing it: which kinds of
//! ray see it, whether it is a shadow catcher or a holdout, and which objects a
//! light lights and which shadow it — Blender's Object ▸ Visibility panel and
//! light linking, for [`crate::raytrace`].
//!
//! The raster renderers draw every object as they always have; none of this
//! is visible there.

use std::sync::Arc;

use crate::math::Matrix4;
use crate::textures::Texture;

/// Which rays see an object, as Cycles's ray visibility has it. A ray that
/// does not see an object passes straight through it, as if it were not
/// there; everything else about the object stays.
///
/// The studio uses: a softbox or bounce card hidden from the `camera` that
/// still lights the subject and shows in its reflections; a black flag
/// visible only to `glossy` rays, to cut a reflection without casting a
/// shadow or darkening the bounce; a prop with `shadow` off that sits on the
/// floor without a shadow.
///
/// On a light (or an emitting mesh), `diffuse`, `glossy` and `transmission`
/// say which kinds of surface response it feeds: a light with `glossy` off
/// fills without a highlight, one with `diffuse` off is a highlight only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RayVisibility {
    /// Seen directly by the camera (and through what is transparent in
    /// front of it).
    pub camera: bool,
    /// Seen by rays a diffuse surface scattered: it lights them and bounces
    /// light onto them.
    pub diffuse: bool,
    /// Seen in reflections: rays a specular or clear-coat lobe scattered.
    pub glossy: bool,
    /// Seen through refracting surfaces.
    pub transmission: bool,
    /// Blocks shadow rays: casts shadows.
    pub shadow: bool,
}

impl Default for RayVisibility {
    fn default() -> Self {
        Self::ALL
    }
}

impl RayVisibility {
    /// Visible to every kind of ray.
    pub const ALL: Self = Self {
        camera: true,
        diffuse: true,
        glossy: true,
        transmission: true,
        shadow: true,
    };

    /// Everything but the camera: a light source or card that lights and
    /// reflects without appearing in the frame.
    pub const HIDDEN_FROM_CAMERA: Self = Self {
        camera: false,
        ..Self::ALL
    };

    /// The bits the path tracer packs: camera, diffuse, glossy,
    /// transmission, shadow from bit 0.
    pub fn bits(self) -> u8 {
        self.camera as u8
            | (self.diffuse as u8) << 1
            | (self.glossy as u8) << 2
            | (self.transmission as u8) << 3
            | (self.shadow as u8) << 4
    }
}

/// Which objects a light (or an emitting mesh) reaches, and which objects
/// shadow it — Blender's light linking and shadow linking. Objects are named
/// as light groups name them: an object belongs to a set if its own name, or
/// any ancestor's, is in the list. An empty list is "everything", which is
/// the default.
///
/// With `receivers` the light lights only those objects; with `blockers`
/// only those objects cast its shadows. A rim light that lights the product
/// and not the backdrop; a key whose shadow the logo card does not catch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct LightLinking {
    pub receivers: Vec<String>,
    pub blockers: Vec<String>,
}

impl LightLinking {
    /// Light only these objects.
    pub fn receivers<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Self {
        Self {
            receivers: names.into_iter().map(Into::into).collect(),
            blockers: Vec::new(),
        }
    }

    /// Only these objects cast this light's shadows.
    pub fn with_blockers<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.blockers = names.into_iter().map(Into::into).collect();
        self
    }
}

/// The path tracer's per-object options
/// ([`Object3D::path_trace`](super::Object3D::path_trace)). Set on an object,
/// they apply to it and to everything under it that does not set its own —
/// so a whole loaded product can be made a holdout from its root.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PathTraceOptions {
    pub visibility: RayVisibility,
    /// A shadow catcher (Cycles's): invisible to the camera except for the
    /// shadows the rest of the scene casts on it. What the camera sees there
    /// is what is behind the catcher, darkened by those shadows — so with
    /// [`BackgroundMode::Transparent`](crate::raytrace::BackgroundMode) the
    /// shadow comes out as black with alpha, ready to lay over any plate.
    /// Every other ray sees it as an ordinary surface: it still bounces
    /// light onto the product and shows in its reflections.
    pub shadow_catcher: bool,
    /// A holdout: where the camera sees it, the frame is cut out — alpha 0
    /// and no light — while it still occludes, reflects and casts shadows
    /// for everything else.
    pub holdout: bool,
    /// On a light or an emitting mesh: which objects it lights and which
    /// shadow it. `None` is everything.
    pub light_linking: Option<LightLinking>,
    /// Decals laid over this object's surfaces (and its descendants'):
    /// labels, logos, printing. Each is projected in this object's own
    /// space, so it moves with it.
    pub decals: Vec<Decal>,
    /// Nested dielectrics: where this object's volume overlaps another's,
    /// the one of higher priority is what is there, and the other's surface
    /// inside it is not an interface at all. Liquid in a glass: model the
    /// liquid a little larger than the glass's inside, so the two overlap,
    /// and give the glass the higher priority — the light then crosses glass
    /// to liquid at their relative index (1.33 / 1.5), as it does in life,
    /// with no film of air between. Ice in a drink, a drop on a bottle: the
    /// same. Equal priorities (the default, 0) still refract by the relative
    /// index where one volume sits inside another.
    pub priority: u8,
    /// Rounded edges without remodelling — Cycles's Bevel node: the shading
    /// normal is blended with the surface's within this radius (world
    /// units), so a CAD part's razor edge catches a line of light as a
    /// machined one does. The silhouette stays sharp; only the shading
    /// rounds. 0 (the default) is off; it costs a few short rays a hit.
    pub bevel: f32,
    /// Metallic flakes under the clearcoat — car paint, a pearlescent
    /// plastic, a glittered cosmetic case. `None` (the default) for none.
    pub flakes: Option<Flakes>,
    /// Wear driven by the shape: edges worn through, crevices dirty — what
    /// a shader network's curvature and ambient-occlusion masks are for,
    /// measured on the geometry as it renders, so it needs no UVs or bake.
    pub wear: Option<Wear>,
    /// A measured BRDF ([`crate::materials::MeasuredBrdf`], MERL's format)
    /// in place of the material's reflection: a captured paint, fabric or
    /// metal, exactly as the gonioreflectometer saw it. Opaque; the
    /// material's maps and colour no longer apply.
    pub measured: Option<Arc<crate::materials::MeasuredBrdf>>,
    /// Cycles's object "Pass Index": the number the object-index data pass
    /// ([`crate::raytrace::DataPass::ObjectIndex`]) reports for it, to pick
    /// it out in compositing. 0 (the default) for none.
    pub pass_index: u32,
    /// An IES photometric profile ([`crate::lights::IesProfile`]) shaping a
    /// point or spot light on this object: the light's intensity becomes the
    /// profile's peak, falling off with angle as the fixture's does. Its
    /// axis is the light's: a spot's direction, a point light's local −Y
    /// (straight down until the object is turned). Ignored on anything else.
    pub ies: Option<Arc<crate::lights::IesProfile>>,
}

/// Wear by shape ([`PathTraceOptions::wear`]): masks measured at each hit,
/// broken up by noise, mixing the material towards an edge material and a
/// cavity material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wear {
    /// How far round an edge counts (world units), as a bevel's radius.
    pub edge_radius: f32,
    /// How much edges wear, 0..1.
    pub edge_amount: f32,
    /// What shows through on a worn edge: linear colour, metalness,
    /// roughness — bare metal under paint, by default.
    pub edge_color: crate::math::Color,
    pub edge_metalness: f32,
    pub edge_roughness: f32,
    /// How far ambient-occlusion rays look for an enclosing surface.
    pub cavity_radius: f32,
    /// How much crevices collect, 0..1.
    pub cavity_amount: f32,
    /// The dirt: linear colour and roughness.
    pub cavity_color: crate::math::Color,
    pub cavity_roughness: f32,
    /// The noise breaking the masks up: its feature size, world units.
    pub noise_scale: f32,
}

impl Default for Wear {
    fn default() -> Self {
        Self {
            edge_radius: 0.003,
            edge_amount: 0.8,
            edge_color: crate::math::Color::new(0.75, 0.74, 0.72),
            edge_metalness: 1.0,
            edge_roughness: 0.35,
            cavity_radius: 0.01,
            cavity_amount: 0.7,
            cavity_color: crate::math::Color::new(0.12, 0.1, 0.08),
            cavity_roughness: 0.9,
            noise_scale: 0.004,
        }
    }
}

/// Metallic flakes suspended in a paint, under its clearcoat
/// ([`PathTraceOptions::flakes`]). Where a flake is, the surface under the
/// coat is a small tilted mirror of the flake's colour, so each catches a
/// light at its own angle and the paint sparkles; between them it is the
/// paint. The coat over them keeps the surface's own smooth normal, so the
/// paint's reflection stays sharp. Give the material a clearcoat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flakes {
    /// Linear colour of the metal.
    pub color: crate::math::Color,
    /// A flake's size, world units — about 0.0002 for car paint seen up
    /// close (60 µm flakes look this size at product scale).
    pub size: f32,
    /// The share of the surface flakes cover, 0..1.
    pub coverage: f32,
    /// How far, radians, a flake may tilt from the surface.
    pub spread: f32,
    /// A flake's own roughness: near 0 for glitter, more for a satin metallic.
    pub roughness: f32,
}

impl Default for Flakes {
    fn default() -> Self {
        Self {
            color: crate::math::Color::new(0.9, 0.9, 0.92),
            size: 0.0003,
            coverage: 0.35,
            spread: 0.35,
            roughness: 0.15,
        }
    }
}

/// A picture laid over a surface by projection — a label on a bottle, a
/// logo on a case — as a layer of the surface rather than geometry in front
/// of it, so it sits exactly on the surface and never flickers against it.
///
/// Where its texture's alpha covers the surface, the decal's colour,
/// roughness and metalness replace the material's, and the surface stops
/// transmitting: a paper label on glass is opaque. So the label can be
/// glossy ink on a matte paper, or a matte print on glossy plastic, with its
/// own roughness.
///
/// The projector is the unit box (±0.5 on each axis) moved by `transform`,
/// in the space of the object that carries the decal. The texture's u runs
/// along the box's x and v along its y (UV (0, 0) at its −x, −y corner).
/// Surfaces turned more than `max_angle` from facing it are left alone, so
/// a box deeper than the object does not print through to the far side.
#[derive(Debug, Clone)]
pub struct Decal {
    pub transform: Matrix4,
    pub texture: Arc<Texture>,
    pub projection: DecalProjection,
    /// Scales the texture's alpha.
    pub opacity: f32,
    pub roughness: f32,
    pub metalness: f32,
    /// Radians from facing the projector past which a surface gets none.
    pub max_angle: f32,
}

impl PartialEq for Decal {
    fn eq(&self, other: &Self) -> bool {
        self.transform == other.transform
            && Arc::ptr_eq(&self.texture, &other.texture)
            && self.projection == other.projection
            && self.opacity == other.opacity
            && self.roughness == other.roughness
            && self.metalness == other.metalness
            && self.max_angle == other.max_angle
    }
}

/// How a [`Decal`] maps its picture onto the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DecalProjection {
    /// Straight along the box's −z, faced by surfaces pointing +z: a sticker
    /// on a flat or gently curved face.
    Planar,
    /// Wrapped round the box's y axis: u by angle, the picture `arc`
    /// radians wide centred on the box's +z side, v up the axis — a label
    /// round a bottle, unstretched however far it wraps. Surfaces must face
    /// out from the axis; the box's x and z bound how far out it reaches.
    Cylindrical { arc: f32 },
}

impl Decal {
    /// A decal of `texture` projected by `transform`: opaque where the
    /// texture is, paper-matte (roughness 0.6), non-metallic, on faces
    /// within 80° of facing it.
    pub fn new(texture: Arc<Texture>, transform: Matrix4, projection: DecalProjection) -> Self {
        Self {
            transform,
            texture,
            projection,
            opacity: 1.0,
            roughness: 0.6,
            metalness: 0.0,
            max_angle: 80f32.to_radians(),
        }
    }

    /// A label round a vertical cylinder of `radius` about the object's y
    /// axis: `height` tall centred at `y`, `arc` radians round it, centred on
    /// +z.
    pub fn label(texture: Arc<Texture>, radius: f32, y: f32, height: f32, arc: f32) -> Self {
        let reach = radius * 2.4;
        let transform = Matrix4::translation(crate::math::Vector3::new(0.0, y, 0.0)).multiply(
            &Matrix4::scale(crate::math::Vector3::new(reach, height, reach)),
        );
        Self::new(texture, transform, DecalProjection::Cylindrical { arc })
    }
}

impl PathTraceOptions {
    /// Hidden from the camera, otherwise ordinary.
    pub fn hidden_from_camera() -> Self {
        Self {
            visibility: RayVisibility::HIDDEN_FROM_CAMERA,
            ..Self::default()
        }
    }

    /// A shadow catcher.
    pub fn shadow_catcher() -> Self {
        Self {
            shadow_catcher: true,
            ..Self::default()
        }
    }

    /// A holdout.
    pub fn holdout() -> Self {
        Self {
            holdout: true,
            ..Self::default()
        }
    }
}
