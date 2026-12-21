//! Material options → material state: the `opts` handling of every
//! `*Material` class, `_applyCommon`, map slots, defines/uniform reflection for
//! ShaderMaterial, `Material.copy`/`clone`/`toJSON`, and the presets.
//!
//! Options arrive as an [`Options`]: anything that can say what a three.js
//! options object holds under a key, as a [`Value`]. The bindings read a JS
//! object through it; the tests build one from a list of pairs. Each resolver
//! applies three.js's defaults and its coercions (`Number(v)`, `!!v`, `??`,
//! `'key' in o`) exactly where the shim applied them.

/// What a three.js options object holds under one key, as far as option
/// resolution needs to know it.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// The key is not in the object (or there is no object).
    Missing,
    /// Present and `undefined`.
    Undefined,
    /// `null`.
    Null,
    /// A number.
    Number(f64),
    /// A boolean.
    Bool(bool),
    /// An array (or typed array), its entries as numbers.
    Array(Vec<f64>),
    /// Anything else (a string, an object): what `Number(v)` and `!!v` make
    /// of it.
    Other { number: f64, truthy: bool },
}

impl Value {
    /// `v === undefined || v === null`: what `??` falls through.
    pub fn is_nullish(&self) -> bool {
        matches!(self, Value::Missing | Value::Undefined | Value::Null)
    }

    /// `v !== undefined`.
    pub fn is_defined(&self) -> bool {
        !matches!(self, Value::Missing | Value::Undefined)
    }

    /// JavaScript's `Number(v)`.
    pub fn to_number(&self) -> f64 {
        match self {
            Value::Missing | Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Number(x) => *x,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Array(a) => match a.as_slice() {
                [] => 0.0,
                [x] => *x,
                _ => f64::NAN,
            },
            Value::Other { number, .. } => *number,
        }
    }

    /// JavaScript's `!!v`.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Missing | Value::Undefined | Value::Null => false,
            Value::Number(x) => *x != 0.0 && !x.is_nan(),
            Value::Bool(b) => *b,
            Value::Array(_) => true,
            Value::Other { truthy, .. } => *truthy,
        }
    }

    /// `typeof v === 'number' ? v : None`.
    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Number(x) => Some(*x),
            _ => None,
        }
    }

    /// `v ?? def`, as a number (`Number(v)`).
    pub fn number_or(&self, def: f64) -> f64 {
        if self.is_nullish() {
            def
        } else {
            self.to_number()
        }
    }

    /// `v ?? def`, as a flag (`!!v`).
    pub fn flag_or(&self, def: bool) -> bool {
        if self.is_nullish() {
            def
        } else {
            self.truthy()
        }
    }
}

/// A three.js options object: the value under each key.
pub trait Options {
    fn get(&self, key: &str) -> Value;
}

/// A list of pairs, for tests and for building options in Rust.
impl Options for [(&str, Value)] {
    fn get(&self, key: &str) -> Value {
        self.iter()
            .find(|(k, _)| *k == key)
            .map_or(Value::Missing, |(_, v)| v.clone())
    }
}

impl<const N: usize> Options for [(&str, Value); N] {
    fn get(&self, key: &str) -> Value {
        Options::get(self.as_slice(), key)
    }
}

/// three.js `LessEqualDepth`, the default `depthFunc`.
pub const LESS_EQUAL_DEPTH: f64 = 3.0;

/// The options every material takes (`_initMaterialBase`), with three.js's
/// defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BaseOptions {
    pub side: f64,
    pub alpha_test: f64,
    pub transparent: bool,
    pub clip_intersection: bool,
    pub clip_shadows: bool,
    pub polygon_offset: bool,
    pub polygon_offset_factor: f64,
    pub polygon_offset_units: f64,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_func: f64,
    pub color_write: bool,
    pub tone_mapped: bool,
    pub blending: f64,
    pub opacity: f64,
    pub visible: bool,
    pub wireframe: bool,
}

impl Default for BaseOptions {
    fn default() -> Self {
        BaseOptions {
            side: 0.0,
            alpha_test: 0.0,
            transparent: false,
            clip_intersection: false,
            clip_shadows: false,
            polygon_offset: false,
            polygon_offset_factor: 0.0,
            polygon_offset_units: 0.0,
            depth_test: true,
            depth_write: true,
            depth_func: LESS_EQUAL_DEPTH,
            color_write: true,
            tone_mapped: true,
            // NormalBlending
            blending: 1.0,
            opacity: 1.0,
            visible: true,
            wireframe: false,
        }
    }
}

impl BaseOptions {
    /// `opts` over the defaults. `alpha_test` and `transparent` fall back to
    /// what the material already holds (a subclass may have set them before
    /// `_initMaterialBase`), then to three.js's defaults.
    pub fn resolve(
        o: &(impl Options + ?Sized),
        alpha_test: Option<f64>,
        transparent: Option<bool>,
    ) -> Self {
        let d = BaseOptions::default();
        let alpha_test = match o.get("alphaTest") {
            v if v.is_nullish() => alpha_test.unwrap_or(0.0),
            v => v.to_number(),
        };
        BaseOptions {
            side: o.get("side").number_or(d.side),
            // `Number(x) || 0`
            alpha_test: if alpha_test.is_nan() { 0.0 } else { alpha_test },
            transparent: o
                .get("transparent")
                .flag_or(transparent.unwrap_or(d.transparent)),
            clip_intersection: o.get("clipIntersection").flag_or(d.clip_intersection),
            clip_shadows: o.get("clipShadows").flag_or(d.clip_shadows),
            polygon_offset: o.get("polygonOffset") == Value::Bool(true),
            polygon_offset_factor: o
                .get("polygonOffsetFactor")
                .number_or(d.polygon_offset_factor),
            polygon_offset_units: o
                .get("polygonOffsetUnits")
                .number_or(d.polygon_offset_units),
            depth_test: o.get("depthTest").flag_or(d.depth_test),
            depth_write: o.get("depthWrite").flag_or(d.depth_write),
            depth_func: o.get("depthFunc").number_or(d.depth_func),
            color_write: o.get("colorWrite").flag_or(d.color_write),
            tone_mapped: o.get("toneMapped").flag_or(d.tone_mapped),
            blending: o.get("blending").number_or(d.blending),
            opacity: o.get("opacity").number_or(d.opacity),
            visible: o.get("visible").flag_or(d.visible),
            wireframe: o.get("wireframe").flag_or(d.wireframe),
        }
    }
}

/// `material.version` after a `needsUpdate = true`.
pub fn next_version(version: f64) -> f64 {
    version + 1.0
}

/// The fields `Material.copy` takes from its source, where it has them.
pub const COPY_KEYS: [&str; 11] = [
    "opacity",
    "transparent",
    "side",
    "visible",
    "alphaTest",
    "blending",
    "depthTest",
    "depthWrite",
    "colorWrite",
    "toneMapped",
    "wireframe",
];

/// MeshPhysicalMaterial's own scalars, in three.js's names and order: what
/// `setPhysical` takes, with `iridescenceThicknessRange` as two.
pub const PHYSICAL_KEYS: [&str; 15] = [
    "clearcoat",
    "clearcoatRoughness",
    "ior",
    "specularIntensity",
    "sheen",
    "sheenRoughness",
    "iridescence",
    "iridescenceIOR",
    "iridescenceThicknessRange",
    "anisotropy",
    "anisotropyRotation",
    "transmission",
    "thickness",
    "attenuationDistance",
    "dispersion",
];

/// MeshPhysicalMaterial's own map slots.
pub const PHYSICAL_MAP_KEYS: [&str; 12] = [
    "specularIntensityMap",
    "specularColorMap",
    "clearcoatMap",
    "clearcoatRoughnessMap",
    "clearcoatNormalMap",
    "iridescenceMap",
    "iridescenceThicknessMap",
    "sheenColorMap",
    "sheenRoughnessMap",
    "transmissionMap",
    "thicknessMap",
    "anisotropyMap",
];

/// The colour options of `MeshPhysicalMaterial.preset`, arriving as linear
/// `[r, g, b]`.
pub const PRESET_COLOR_KEYS: [&str; 4] =
    ["color", "specularColor", "sheenColor", "attenuationColor"];

/// MeshPhysicalMaterial's options, with three.js's defaults: the scalars
/// [`PHYSICAL_KEYS`] names, and the roughness / metalness its constructor
/// takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalOptions {
    pub roughness: f64,
    pub metalness: f64,
    pub clearcoat: f64,
    pub clearcoat_roughness: f64,
    pub ior: f64,
    pub specular_intensity: f64,
    pub sheen: f64,
    pub sheen_roughness: f64,
    pub iridescence: f64,
    pub iridescence_ior: f64,
    pub iridescence_thickness_range: [f64; 2],
    pub anisotropy: f64,
    pub anisotropy_rotation: f64,
    pub transmission: f64,
    pub thickness: f64,
    pub attenuation_distance: f64,
    pub dispersion: f64,
}

impl Default for PhysicalOptions {
    fn default() -> Self {
        PhysicalOptions {
            roughness: 1.0,
            metalness: 0.0,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            ior: 1.5,
            specular_intensity: 1.0,
            sheen: 0.0,
            sheen_roughness: 1.0,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness_range: [100.0, 400.0],
            anisotropy: 0.0,
            anisotropy_rotation: 0.0,
            transmission: 0.0,
            thickness: 0.0,
            attenuation_distance: f64::INFINITY,
            dispersion: 0.0,
        }
    }
}

impl PhysicalOptions {
    /// `opts` over the defaults: each key in `opts` as `Number(v)`, and
    /// `reflectivity` as three.js's other view of `ior` when `ior` is not
    /// given.
    pub fn resolve(o: &(impl Options + ?Sized)) -> Self {
        let mut p = PhysicalOptions::default();
        for key in ["roughness", "metalness"].into_iter().chain(PHYSICAL_KEYS) {
            match o.get(key) {
                Value::Missing => {}
                Value::Array(a) if key == "iridescenceThicknessRange" => {
                    let at = |i: usize| a.get(i).copied().unwrap_or(f64::NAN);
                    p.iridescence_thickness_range = [at(0), at(1)];
                }
                v => p.set(key, v.to_number()),
            }
        }
        let r = o.get("reflectivity");
        if r != Value::Missing && o.get("ior") == Value::Missing {
            p.ior = reflectivity_to_ior(r.to_number());
        }
        p
    }

    /// Set the scalar three.js calls `key`; unknown keys are ignored.
    pub fn set(&mut self, key: &str, x: f64) {
        match key {
            "roughness" => self.roughness = x,
            "metalness" => self.metalness = x,
            "clearcoat" => self.clearcoat = x,
            "clearcoatRoughness" => self.clearcoat_roughness = x,
            "ior" => self.ior = x,
            "specularIntensity" => self.specular_intensity = x,
            "sheen" => self.sheen = x,
            "sheenRoughness" => self.sheen_roughness = x,
            "iridescence" => self.iridescence = x,
            "iridescenceIOR" => self.iridescence_ior = x,
            "anisotropy" => self.anisotropy = x,
            "anisotropyRotation" => self.anisotropy_rotation = x,
            "transmission" => self.transmission = x,
            "thickness" => self.thickness = x,
            "attenuationDistance" => self.attenuation_distance = x,
            "dispersion" => self.dispersion = x,
            _ => {}
        }
    }
}

/// three.js `MeshPhysicalMaterial.reflectivity` from `ior`.
pub fn ior_to_reflectivity(ior: f64) -> f64 {
    (2.5 * (ior - 1.0) / (ior + 1.0)).clamp(0.0, 1.0)
}

/// three.js `MeshPhysicalMaterial.ior` from `reflectivity`.
pub fn reflectivity_to_ior(r: f64) -> f64 {
    (1.0 + 0.4 * r) / (1.0 - 0.4 * r)
}

/// threers's glass modes by name, as `WebMaterial.setTransparencyMode` takes
/// them; `None` for anything else.
pub fn transparency_mode(name: &str) -> Option<u32> {
    match name {
        "blend" => Some(0),
        "glass" => Some(1),
        "oit" => Some(2),
        "refract" => Some(3),
        _ => None,
    }
}

/// `AtmosphereMaterial`'s options, with its defaults; numbers only where
/// they are numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereOptions {
    pub planet_radius: f64,
    pub atmosphere_radius: f64,
    pub intensity: f64,
    pub falloff: f64,
    pub opacity: f64,
    pub airglow: f64,
}

impl AtmosphereOptions {
    pub fn resolve(o: &(impl Options + ?Sized)) -> Self {
        let num = |key: &str, def: f64| o.get(key).number().unwrap_or(def);
        let planet_radius = num("planetRadius", 1.0);
        AtmosphereOptions {
            planet_radius,
            atmosphere_radius: num("atmosphereRadius", planet_radius * 1.025),
            intensity: num("intensity", 1.5),
            falloff: num("falloff", 3.0),
            opacity: num("opacity", 1.0),
            airglow: num("airglow", 0.0),
        }
    }
}

/// `ShaderMaterial`'s storage slot options, by slot.
pub const SHADER_STORAGE_KEYS: [&str; 3] = ["storage0", "storage1", "storage2"];

/// `ShaderMaterial`'s pipeline options: what is set on the wasm material,
/// `None` (or `false`) where the shim leaves its default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShaderOptions {
    pub transparent: bool,
    pub opacity: Option<f64>,
    pub side: Option<f64>,
    pub depth_write: Option<bool>,
    pub screen_space: bool,
    pub alpha_to_coverage: bool,
}

impl ShaderOptions {
    pub fn resolve(o: &(impl Options + ?Sized)) -> Self {
        let side = o.get("side");
        let opacity = o.get("opacity");
        let depth_write = o.get("depthWrite");
        ShaderOptions {
            transparent: o.get("transparent").truthy(),
            opacity: opacity.is_defined().then(|| opacity.to_number()),
            side: side.truthy().then(|| side.to_number()),
            depth_write: depth_write.is_defined().then(|| depth_write.truthy()),
            screen_space: o.get("screenSpace").truthy(),
            alpha_to_coverage: o.get("alphaToCoverage").truthy(),
        }
    }
}

/// Whether a volume upload failed only because no renderer exists yet (the
/// shim tries again at the next render).
pub fn is_no_renderer_error(message: &str) -> bool {
    message.contains("create a WebGLRenderer")
}

/// The top two rows of three.js's `Texture.matrix`: `offset`, `repeat`,
/// `rotation` and `center` through `Matrix3.setUvTransform`, or `matrix`
/// (column-major, as `Matrix3.elements`) when given — the texture's own, with
/// `matrixAutoUpdate` off. `flip` reads v the other way up: canvas and video
/// pixels arrive top row first, and with `flipY` three.js flips them on upload.
pub fn texture_uv_rows(
    matrix: Option<&[f64]>,
    offset: [f64; 2],
    repeat: [f64; 2],
    center: [f64; 2],
    rotation: f64,
    flip: bool,
) -> [f64; 6] {
    let [a, b, c, mut d, mut e, mut f] = match matrix {
        Some(m) if m.len() >= 9 => [m[0], m[3], m[6], m[1], m[4], m[7]],
        _ => {
            let [tx, ty] = offset;
            let [sx, sy] = repeat;
            let [cx, cy] = center;
            let (cs, sn) = (rotation.cos(), rotation.sin());
            [
                sx * cs,
                sx * sn,
                -sx * (cs * cx + sn * cy) + cx + tx,
                -sy * sn,
                sy * cs,
                -sy * (-sn * cx + cs * cy) + cy + ty,
            ]
        }
    };
    if flip {
        d = -d;
        e = -e;
        f = 1.0 - f;
    }
    [a, b, c, d, e, f]
}

/// The indices where `flag` holds, for the shim to act on.
fn slots_where(n: usize, flag: impl Fn(usize) -> bool) -> Vec<u32> {
    (0..n).filter(|&i| flag(i)).map(|i| i as u32).collect()
}

fn set(flags: &[u8], i: usize) -> bool {
    flags.get(i).is_some_and(|&f| f != 0)
}

/// Before each render, the map slots of a material (`held[i]`: slot `i` holds
/// a texture) whose texture's uv matrix is pushed: every one, as three.js
/// reads each texture's matrix every frame.
pub fn texture_uv_sync_slots(held: &[u8]) -> Vec<u32> {
    slots_where(held.len(), |i| set(held, i))
}

/// The slots whose texture's filters and wraps are pushed too: three.js sets
/// them when it first uploads a texture, so only those not drawn yet
/// (`drawn[i]`), which are then marked drawn.
pub fn texture_filter_sync_slots(held: &[u8], drawn: &[u8]) -> Vec<u32> {
    slots_where(held.len(), |i| set(held, i) && !set(drawn, i))
}

/// The slots whose texture is bound again: its uv matrix or its sampler
/// state changed.
pub fn texture_rebind_slots(uv_changed: &[u8], filters_changed: &[u8]) -> Vec<u32> {
    slots_where(uv_changed.len().max(filters_changed.len()), |i| {
        set(uv_changed, i) || set(filters_changed, i)
    })
}

/// The material slots a changed texture is bound again in: those whose
/// material is still alive (`alive[i]`) and still holds the texture
/// (`holds[i]`).
pub fn texture_live_slots(alive: &[u8], holds: &[u8]) -> Vec<u32> {
    slots_where(alive.len(), |i| set(alive, i) && set(holds, i))
}

/// The rest: slots whose material was collected or moved on to another
/// texture, dropped from the texture's list.
pub fn texture_stale_slots(alive: &[u8], holds: &[u8]) -> Vec<u32> {
    slots_where(alive.len(), |i| !(set(alive, i) && set(holds, i)))
}

/// The Colors every material pushes to its wasm side when they change, with
/// the wasm setter for each (`_initMaterialBase`).
pub const COLOR_SLOT_KEYS: [&str; 2] = ["color", "emissive"];
pub const COLOR_SLOT_SETTERS: [&str; 2] = ["setColor", "setEmissive"];

/// `ShaderMaterial`'s volume slots, `u_vol0` and `u_vol1`.
pub const SHADER_VOLUME_SLOTS: usize = 2;
/// three.js `FloatType`, `RGBAFormat`: a float volume, a four-channel one.
const FLOAT_TYPE: f64 = 1015.0;
const RGBA_FORMAT: f64 = 1023.0;

/// `_syncVolumes`: the slots to clear, emptied since they were last sent.
pub fn volume_clear_slots(present: &[u8], sent: &[u8]) -> Vec<u32> {
    slots_where(present.len(), |i| !set(present, i) && set(sent, i))
}

/// `_syncVolumes`: the slots to upload, holding a texture other than the one
/// last sent, or the same one at another version (`same` is the two at once).
pub fn volume_upload_slots(present: &[u8], same: &[u8]) -> Vec<u32> {
    slots_where(present.len(), |i| set(present, i) && !set(same, i))
}

/// A volume goes up as float when three.js says `FloatType` or its data is a
/// Float32Array; else as bytes.
pub fn volume_is_f32(ty: Option<f64>, f32_data: bool) -> bool {
    f32_data || ty == Some(FLOAT_TYPE)
}

/// A byte volume's channels: four for `RGBAFormat`, else one (red).
pub fn volume_channels(format: Option<f64>) -> u32 {
    if format == Some(RGBA_FORMAT) {
        4
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [(&str, Value); 0] = [];

    #[test]
    fn base_defaults_are_three_js_defaults() {
        let b = BaseOptions::resolve(&NONE, None, None);
        assert_eq!(b, BaseOptions::default());
        assert_eq!(b.depth_func, 3.0);
        assert!(b.depth_test && b.depth_write && b.color_write && b.tone_mapped && b.visible);
        assert!(!b.transparent && !b.wireframe && !b.polygon_offset);
        assert_eq!(
            (b.blending, b.opacity, b.alpha_test, b.side),
            (1.0, 1.0, 0.0, 0.0)
        );
    }

    #[test]
    fn base_options_resolve_like_the_shim() {
        let o = [
            (
                "alphaTest",
                Value::Other {
                    number: f64::NAN,
                    truthy: true,
                },
            ),
            ("transparent", Value::Number(1.0)),
            ("depthWrite", Value::Bool(false)),
            (
                "depthFunc",
                Value::Other {
                    number: 2.0,
                    truthy: true,
                },
            ),
            // only `true` turns polygon offset on, as in the shim
            ("polygonOffset", Value::Number(1.0)),
            ("polygonOffsetFactor", Value::Number(-1.0)),
            ("opacity", Value::Null),
            ("side", Value::Number(2.0)),
        ];
        let b = BaseOptions::resolve(&o, Some(0.5), None);
        // `Number('x') || 0`
        assert_eq!(b.alpha_test, 0.0);
        assert!(b.transparent && !b.depth_write && !b.polygon_offset);
        assert_eq!(
            (b.depth_func, b.polygon_offset_factor, b.opacity, b.side),
            (2.0, -1.0, 1.0, 2.0)
        );
        // the material's own values come after the options, before the defaults
        let b = BaseOptions::resolve(&[("alphaTest", Value::Undefined)], Some(0.5), Some(true));
        assert_eq!((b.alpha_test, b.transparent), (0.5, true));
    }

    #[test]
    fn physical_defaults_and_reflectivity() {
        let p = PhysicalOptions::resolve(&NONE);
        assert_eq!(p, PhysicalOptions::default());
        assert_eq!((p.roughness, p.metalness, p.ior), (1.0, 0.0, 1.5));
        assert_eq!(p.iridescence_thickness_range, [100.0, 400.0]);
        assert!(p.attenuation_distance.is_infinite());
        // reflectivity 0.5 is three.js's default ior, both ways
        assert!((reflectivity_to_ior(0.5) - 1.5).abs() < 1e-15);
        assert!((ior_to_reflectivity(1.5) - 0.5).abs() < 1e-15);
        assert_eq!(ior_to_reflectivity(10.0), 1.0);
        let p = PhysicalOptions::resolve(&[("reflectivity", Value::Number(0.0))]);
        assert_eq!(p.ior, 1.0);
        // ior wins over reflectivity
        let p = PhysicalOptions::resolve(&[
            ("reflectivity", Value::Number(0.0)),
            ("ior", Value::Number(2.0)),
        ]);
        assert_eq!(p.ior, 2.0);
    }

    #[test]
    fn physical_options_coerce_like_number() {
        let p = PhysicalOptions::resolve(&[
            (
                "roughness",
                Value::Other {
                    number: 0.25,
                    truthy: true,
                },
            ),
            ("clearcoat", Value::Null),
            ("sheen", Value::Bool(true)),
            ("iridescenceThicknessRange", Value::Array(vec![10.0, 20.0])),
            ("transmission", Value::Undefined),
        ]);
        assert_eq!((p.roughness, p.clearcoat, p.sheen), (0.25, 0.0, 1.0));
        assert_eq!(p.iridescence_thickness_range, [10.0, 20.0]);
        // present and undefined: Number(undefined), as the shim did
        assert!(p.transmission.is_nan());
    }

    #[test]
    fn transparency_modes() {
        assert_eq!(
            ["blend", "glass", "oit", "refract"].map(transparency_mode),
            [Some(0), Some(1), Some(2), Some(3)]
        );
        assert_eq!(transparency_mode("Glass"), None);
    }

    #[test]
    fn atmosphere_options() {
        let a = AtmosphereOptions::resolve(&NONE);
        assert_eq!(a.planet_radius, 1.0);
        assert!((a.atmosphere_radius - 1.025).abs() < 1e-15);
        assert_eq!(
            (a.intensity, a.falloff, a.opacity, a.airglow),
            (1.5, 3.0, 1.0, 0.0)
        );
        // numbers only: a string radius is not one
        let a = AtmosphereOptions::resolve(&[
            ("planetRadius", Value::Number(2.0)),
            (
                "intensity",
                Value::Other {
                    number: 4.0,
                    truthy: true,
                },
            ),
        ]);
        assert_eq!((a.atmosphere_radius, a.intensity), (2.0 * 1.025, 1.5));
    }

    #[test]
    fn shader_options() {
        assert_eq!(ShaderOptions::resolve(&NONE), ShaderOptions::default());
        let s = ShaderOptions::resolve(&[
            ("side", Value::Number(0.0)),
            ("opacity", Value::Null),
            ("depthWrite", Value::Number(0.0)),
            (
                "transparent",
                Value::Other {
                    number: f64::NAN,
                    truthy: true,
                },
            ),
        ]);
        assert_eq!(s.side, None);
        assert_eq!(s.opacity, Some(0.0));
        assert_eq!(s.depth_write, Some(false));
        assert!(s.transparent);
        assert!(is_no_renderer_error("Error: create a WebGLRenderer first"));
        assert!(!is_no_renderer_error("bad size"));
    }

    #[test]
    fn uv_rows() {
        let id = texture_uv_rows(None, [0.0, 0.0], [1.0, 1.0], [0.0, 0.0], 0.0, false);
        assert_eq!(id, [1.0, 0.0, 0.0, -0.0, 1.0, 0.0]);
        let r = texture_uv_rows(None, [0.25, 0.5], [2.0, 3.0], [0.0, 0.0], 0.0, false);
        assert_eq!(r, [2.0, 0.0, 0.25, -0.0, 3.0, 0.5]);
        // a quarter turn about the centre keeps the centre fixed
        let q = texture_uv_rows(
            None,
            [0.0, 0.0],
            [1.0, 1.0],
            [0.5, 0.5],
            std::f64::consts::FRAC_PI_2,
            false,
        );
        let at = |u: f64, v: f64| (q[0] * u + q[1] * v + q[2], q[3] * u + q[4] * v + q[5]);
        let (u, v) = at(0.5, 0.5);
        assert!((u - 0.5).abs() < 1e-15 && (v - 0.5).abs() < 1e-15);
        // an explicit matrix, column-major
        let m = [1.0, 2.0, 0.0, 3.0, 4.0, 0.0, 5.0, 6.0, 1.0];
        assert_eq!(
            texture_uv_rows(Some(&m), [9.0; 2], [9.0; 2], [9.0; 2], 9.0, false),
            [1.0, 3.0, 5.0, 2.0, 4.0, 6.0]
        );
        assert_eq!(
            texture_uv_rows(Some(&m), [0.0; 2], [1.0; 2], [0.0; 2], 0.0, true),
            [1.0, 3.0, 5.0, -2.0, -4.0, -5.0]
        );
    }

    #[test]
    fn texture_sync_and_rebind_slots() {
        // Slots: empty, a fresh texture, a drawn one, another drawn one.
        let held = [0, 1, 1, 1];
        let drawn = [0, 0, 1, 1];
        assert_eq!(texture_uv_sync_slots(&held), [1, 2, 3]);
        assert_eq!(texture_filter_sync_slots(&held, &drawn), [1]);
        // The fresh one's sampler changed, the third's matrix moved.
        assert_eq!(texture_rebind_slots(&[0, 0, 0, 1], &[0, 1, 0, 0]), [1, 3]);
        assert_eq!(
            texture_rebind_slots(&[0, 0, 0, 0], &[0, 0, 0, 0]),
            [] as [u32; 0]
        );
        // Bound slots: collected, moved on, still holding it.
        let alive = [0, 1, 1];
        let holds = [0, 0, 1];
        assert_eq!(texture_live_slots(&alive, &holds), [2]);
        assert_eq!(texture_stale_slots(&alive, &holds), [0, 1]);
    }

    #[test]
    fn volume_slots() {
        // Slots: emptied after a send, never filled, filled and sent as is,
        // filled with something new.
        let present = [0, 0, 1, 1];
        let sent = [1, 0, 1, 1];
        let same = [0, 0, 1, 0];
        assert_eq!(volume_clear_slots(&present, &sent), [0]);
        assert_eq!(volume_upload_slots(&present, &same), [3]);
        assert!(volume_is_f32(Some(1015.0), false));
        assert!(volume_is_f32(None, true));
        assert!(!volume_is_f32(Some(1009.0), false));
        assert_eq!(volume_channels(Some(1023.0)), 4);
        assert_eq!(volume_channels(None), 1);
    }

    #[test]
    fn value_coercions() {
        assert!(Value::Missing.to_number().is_nan());
        assert_eq!(Value::Null.to_number(), 0.0);
        assert_eq!(Value::Array(vec![]).to_number(), 0.0);
        assert!(!Value::Number(f64::NAN).truthy());
        assert!(Value::Array(vec![]).truthy());
        assert_eq!(Value::Null.number_or(7.0), 7.0);
        assert!(!Value::Number(0.0).flag_or(true));
    }
}
