//! Where parameters are written: [`ParamTarget`], and what implements it.

use super::expr::component_index;
use super::value::ParamValue;
use crate::animation::three::{
    parse_track_name, AnimationHost, PropertySlots, SceneHost, SceneTarget, ValueType,
};
use crate::cameras::{OrthographicCamera, PerspectiveCamera};
use crate::core::{ObjectId, ObjectKind};
use crate::materials::{Material, UniformKind};
use crate::math::{Color, Euler, Quaternion, Vector3};
use crate::scene::Scene;

/// Something with properties a parameter can drive, found by path.
///
/// Implement [`read_param`](Self::read_param) and
/// [`write_param`](Self::write_param) for a type of your own to link
/// parameters to it; components of a property (`position.x`, `color.r`)
/// come with them.
///
/// ```
/// use threers::params::{ParamLinks, ParamTarget, ParamValue, Params};
///
/// struct Synth { cutoff: f64 }
/// impl ParamTarget for Synth {
///     fn read_param(&mut self, path: &str) -> Result<ParamValue, String> {
///         match path {
///             "cutoff" => Ok(self.cutoff.into()),
///             _ => Err("a synth has no such property".into()),
///         }
///     }
///     fn write_param(&mut self, path: &str, value: ParamValue) -> Result<(), String> {
///         match (path, value.as_number()) {
///             ("cutoff", Some(v)) => self.cutoff = v,
///             _ => return Err("a synth has no such property".into()),
///         }
///         Ok(())
///     }
/// }
///
/// let mut params = Params::new();
/// params.set("bright", 0.5).unwrap();
/// params.set_expr("cutoff", "200 + 4000 * bright").unwrap();
/// params.update(0.0).unwrap();
/// let mut synth = Synth { cutoff: 0.0 };
/// let mut links = ParamLinks::new();
/// links.link("cutoff", "cutoff");
/// links.apply(&params, &mut synth).unwrap();
/// assert_eq!(synth.cutoff, 2200.0);
/// ```
pub trait ParamTarget {
    /// The whole property at `path`.
    fn read_param(&mut self, path: &str) -> Result<ParamValue, String>;

    /// Writes the whole property at `path`. A value of a type it cannot
    /// take is an error, and changes nothing.
    fn write_param(&mut self, path: &str, value: ParamValue) -> Result<(), String>;

    /// The property at `path`, or a component of one.
    fn get_param(&mut self, path: &str) -> Result<ParamValue, String> {
        match split_component(path) {
            Some((base, i)) => self
                .read_param(base)?
                .component(i)
                .map(Into::into)
                .ok_or_else(|| no_component(base)),
            None => self.read_param(path),
        }
    }

    /// Writes the property at `path`, or a component of one, leaving the
    /// others.
    ///
    /// An object keeps its rotation as a quaternion, and one rotation has
    /// several sets of Euler angles: writing `rotation.y` here past a
    /// quarter turn can find the other two changed next time.
    /// [`ParamLinks`](super::ParamLinks) keeps the angles it wrote, and so
    /// turns all the way round.
    fn set_param(&mut self, path: &str, value: ParamValue) -> Result<(), String> {
        match split_component(path) {
            Some((base, i)) => {
                let n = one_number(value)?;
                let whole = self
                    .read_param(base)?
                    .with_component(i, n)
                    .ok_or_else(|| no_component(base))?;
                self.write_param(base, whole)
            }
            None => self.write_param(path, value),
        }
    }
}

/// `position.x` as `position` and 0.
pub(super) fn split_component(path: &str) -> Option<(&str, usize)> {
    let (base, last) = path.rsplit_once('.')?;
    (!base.is_empty()).then_some((base, component_index(last)?))
}

pub(super) fn no_component(base: &str) -> String {
    format!("{base:?} has no such component")
}

pub(super) fn one_number(v: ParamValue) -> Result<f64, String> {
    v.as_number().ok_or_else(|| takes("a number", v))
}

fn takes(what: &str, got: ParamValue) -> String {
    format!("it takes {what}, not a {}", got.kind())
}

fn three(v: ParamValue, what: &str) -> Result<[f64; 3], String> {
    v.as_vector().ok_or_else(|| takes(what, v))
}

fn vector3(v: ParamValue) -> Result<Vector3, String> {
    let c = three(v, "a vector")?;
    Ok(Vector3::new(c[0] as f32, c[1] as f32, c[2] as f32))
}

fn color(v: ParamValue) -> Result<Color, String> {
    let c = three(v, "a color")?;
    Ok(Color::new(c[0] as f32, c[1] as f32, c[2] as f32))
}

/// A scene's properties, by three.js's track names:
///
/// - `Name.position`, `.quaternion`, `.rotation` (Euler angles, radians),
///   `.scale` (a number scales all three) and `.visible`, of the object of
///   that name; `Name.bones[hip].rotation` of a skeleton's bone. An object
///   with no name is `@` and its id, which
///   [`SceneHost::uuid_of`] writes. A name's spaces stay as they are;
/// - `Name.morphTargetInfluences[smile]`, by name or number;
/// - `Name.material.color`, `opacity`, `roughness` and the others of
///   [`MaterialProperty`](crate::animation::three::MaterialProperty), or
///   `Name.material[1].color` in a list of materials. Every object drawn
///   with that material changes;
/// - `Name.uniforms.glow`: a named uniform of a
///   [`ShaderMaterial`](crate::materials::ShaderMaterial) (written, not read);
/// - `Name.color`, `intensity`, `distance`, `decay`, `angle`, `penumbra`,
///   `width`, `height` of a light that has it;
/// - `scene.background`, `backgroundAlpha`, `environmentIntensity`,
///   `environmentRotation`, and `scene.fog.color`, `near`, `far`, `density`.
///
/// Rotations and quaternions each take a rotation or a vector of Euler
/// angles.
impl ParamTarget for Scene {
    fn read_param(&mut self, path: &str) -> Result<ParamValue, String> {
        if let Some(own) = path.strip_prefix("scene.")
            && let Some(v) = read_scene(self, own)
        {
            return Ok(v);
        }
        if uniform_path(path).is_some() {
            return Err("a shader's uniforms can be written, not read".into());
        }
        let target = find(self, path)?;
        let mut c = [0.0; 4];
        SceneHost::new(&mut self.arena).get_value(&target, &mut c);
        Ok(match shape(&target) {
            Shape::Number => c[0].into(),
            Shape::Bool => (c[0] != 0.0).into(),
            Shape::Vector | Shape::Scale | Shape::Euler(_) => {
                ParamValue::Vector([c[0], c[1], c[2]])
            }
            Shape::Color => ParamValue::Color([c[0], c[1], c[2]]),
            Shape::Quaternion(_) => ParamValue::Rotation(c),
        })
    }

    fn write_param(&mut self, path: &str, value: ParamValue) -> Result<(), String> {
        if let Some(own) = path.strip_prefix("scene.")
            && read_scene(self, own).is_some()
        {
            return write_scene(self, own, value);
        }
        if let Some((name, uniform)) = uniform_path(path) {
            return write_uniform(self, name, uniform, value);
        }
        let mut target = find(self, path)?;
        let values: Vec<f64> = match (shape(&target), value) {
            (Shape::Number, v) => vec![one_number(v)?],
            (Shape::Bool, v) => {
                vec![v.as_bool().ok_or_else(|| takes("a bool", v))? as u8 as f64]
            }
            (Shape::Scale, ParamValue::Number(n)) => vec![n; 3],
            (Shape::Vector | Shape::Scale, v) => three(v, "a vector")?.to_vec(),
            (Shape::Color, v) => three(v, "a color")?.to_vec(),
            // Either kind of rotation is written as what it is.
            (Shape::Euler(node) | Shape::Quaternion(node), ParamValue::Rotation(q)) => {
                target = SceneTarget::Quaternion(node);
                q.to_vec()
            }
            (Shape::Euler(node) | Shape::Quaternion(node), v) => {
                target = SceneTarget::Rotation(node);
                three(v, "a rotation or a vector of angles")?.to_vec()
            }
        };
        SceneHost::new(&mut self.arena).set_value(&target, &values);
        Ok(())
    }
}

/// What a scene's property holds.
enum Shape {
    Number,
    Bool,
    Vector,
    Scale,
    Color,
    Euler(ObjectId),
    Quaternion(ObjectId),
}

fn shape(t: &SceneTarget) -> Shape {
    use crate::animation::three::MaterialProperty as M;
    match t {
        SceneTarget::Position(_) => Shape::Vector,
        SceneTarget::Scale(_) => Shape::Scale,
        SceneTarget::Rotation(n) => Shape::Euler(*n),
        SceneTarget::Quaternion(n) => Shape::Quaternion(*n),
        SceneTarget::Visible(_) => Shape::Bool,
        SceneTarget::LightColor(_) => Shape::Color,
        SceneTarget::Material {
            property: M::Color | M::Emissive,
            ..
        } => Shape::Color,
        _ => Shape::Number,
    }
}

fn find_object(scene: &mut Scene, name: Option<&str>) -> Result<ObjectId, String> {
    let root = scene.root;
    SceneHost::new(&mut scene.arena)
        .find_node(&root, name)
        .ok_or_else(|| format!("the scene has no object {:?}", name.unwrap_or("")))
}

fn find(scene: &mut Scene, path: &str) -> Result<SceneTarget, String> {
    let parsed = parse_track_name(path)
        .map_err(|_| format!("{path:?} is not an object's name, a dot and a property"))?;
    let node = find_object(scene, parsed.node_name.as_deref())?;
    // With slots to give, the host binds what it does not know to one,
    // which is how it says so without logging it every frame.
    let mut slots = PropertySlots::new();
    let found = SceneHost::with_slots(&mut scene.arena, &mut slots).bind(
        &node,
        &parsed,
        path,
        ValueType::Number,
        1,
    );
    match found {
        None | Some(SceneTarget::Slot(..)) => {
            Err(format!("the object has no property for {path:?}"))
        }
        Some(SceneTarget::MorphInfluences(_)) => {
            Err("give one morph target, morphTargetInfluences[name]".into())
        }
        Some(t) => Ok(t),
    }
}

/// `Name.uniforms.glow` as the name and the uniform.
fn uniform_path(path: &str) -> Option<(&str, &str)> {
    let (name, uniform) = path.rsplit_once(".uniforms.")?;
    (!name.is_empty() && !uniform.contains('.')).then_some((name, uniform))
}

fn write_uniform(
    scene: &mut Scene,
    name: &str,
    uniform: &str,
    value: ParamValue,
) -> Result<(), String> {
    let id = find_object(scene, Some(name))?;
    let material = match &scene.arena.nodes[id].kind {
        ObjectKind::Mesh(m) => &m.material,
        ObjectKind::SkinnedMesh(m) => &m.material,
        ObjectKind::InstancedMesh(m) => &m.material,
        ObjectKind::LineSegments(m) => &m.material,
        ObjectKind::Points(m) => &m.material,
        ObjectKind::Sprite(m) => &m.material,
        _ => return Err(format!("{name:?} has no material")),
    };
    let Material::Shader(shader) = &**material else {
        return Err(format!("{name:?} is not drawn with a shader material"));
    };
    let kind = shader
        .uniform_layout
        .as_ref()
        .and_then(|l| l.field(uniform))
        .map(|f| f.kind)
        .ok_or_else(|| format!("the shader has no uniform {uniform:?}"))?;
    let mut c: Vec<f32> = match value.as_number() {
        Some(n) => vec![n as f32],
        None => value.components().iter().map(|&c| c as f32).collect(),
    };
    // A color is opaque in a vec4.
    if matches!((kind, value), (UniformKind::Vec4, ParamValue::Color(_))) {
        c.push(1.0);
    }
    if kind.components() != c.len() {
        return Err(format!(
            "the uniform holds {} numbers, and a {} is {}",
            kind.components(),
            value.kind(),
            c.len()
        ));
    }
    shader.set_named_uniform(uniform, &c);
    Ok(())
}

fn read_scene(s: &Scene, path: &str) -> Option<ParamValue> {
    let r = &s.environment_rotation;
    Some(match path {
        "background" => s.background.into(),
        "backgroundAlpha" => s.background_alpha.into(),
        "environmentIntensity" => s.environment_intensity.into(),
        "environmentRotation" => Vector3::new(r.x, r.y, r.z).into(),
        "fog.color" => s.fog.color.into(),
        "fog.near" => s.fog.near.into(),
        "fog.far" => s.fog.far.into(),
        "fog.density" => s.fog.density.into(),
        _ => return None,
    })
}

fn write_scene(s: &mut Scene, path: &str, v: ParamValue) -> Result<(), String> {
    let n = || one_number(v).map(|n| n as f32);
    match path {
        "background" => s.background = color(v)?,
        "backgroundAlpha" => s.background_alpha = n()?,
        "environmentIntensity" => s.environment_intensity = n()?,
        "environmentRotation" => {
            let order = s.environment_rotation.order;
            s.environment_rotation = match v {
                ParamValue::Rotation(q) => {
                    let q = q.map(|c| c as f32);
                    Euler::from_quaternion(Quaternion::new(q[0], q[1], q[2], q[3]), order)
                }
                _ => {
                    let e = vector3(v)?;
                    Euler::with_order(e.x, e.y, e.z, order)
                }
            }
        }
        "fog.color" => s.fog.color = color(v)?,
        "fog.near" => s.fog.near = n()?,
        "fog.far" => s.fog.far = n()?,
        "fog.density" => s.fog.density = n()?,
        _ => return Err(format!("a scene has no property {path:?}")),
    }
    Ok(())
}

/// Reads and writes for a type whose properties are fields.
macro_rules! fields {
    ($t:ty, $what:literal, vectors { $($vp:literal => $vf:ident),* $(,)? }, numbers { $($np:literal => $nf:ident),* $(,)? }) => {
        fn read_param(&mut self, path: &str) -> Result<ParamValue, String> {
            Ok(match path {
                $($vp => self.$vf.into(),)*
                $($np => self.$nf.into(),)*
                _ => return Err(format!(concat!($what, " has no property {:?}"), path)),
            })
        }
        fn write_param(&mut self, path: &str, value: ParamValue) -> Result<(), String> {
            match path {
                $($vp => self.$vf = vector3(value)?,)*
                $($np => self.$nf = one_number(value)? as f32,)*
                _ => return Err(format!(concat!($what, " has no property {:?}"), path)),
            }
            Ok(())
        }
    };
}

struct Lens<'a>(&'a mut PerspectiveCamera);

impl std::ops::Deref for Lens<'_> {
    type Target = PerspectiveCamera;
    fn deref(&self) -> &PerspectiveCamera {
        self.0
    }
}
impl std::ops::DerefMut for Lens<'_> {
    fn deref_mut(&mut self) -> &mut PerspectiveCamera {
        self.0
    }
}

impl ParamTarget for Lens<'_> {
    fields! {
        PerspectiveCamera, "a perspective camera",
        vectors { "position" => position, "target" => target, "up" => up },
        numbers {
            "aspect" => aspect, "near" => near, "far" => far,
            "focusDistance" => focus_distance, "aperture" => aperture, "fStop" => f_stop,
            "anamorphicRatio" => anamorphic_ratio, "filmGauge" => film_gauge,
            "shiftX" => shift_x, "shiftY" => shift_y,
        }
    }
}

/// `position`, `target`, `up`, `fov` (the vertical field of view in
/// **degrees**, as three.js has it), `aspect`, `near`, `far`,
/// `focusDistance`, `aperture`, `fStop`, `anamorphicRatio`, `filmGauge`,
/// `shiftX` and `shiftY`.
impl ParamTarget for PerspectiveCamera {
    fn read_param(&mut self, path: &str) -> Result<ParamValue, String> {
        if path == "fov" {
            return Ok(self.fov_degrees().into());
        }
        Lens(self).read_param(path)
    }
    fn write_param(&mut self, path: &str, value: ParamValue) -> Result<(), String> {
        if path == "fov" {
            self.set_fov_degrees(one_number(value)? as f32);
            return Ok(());
        }
        Lens(self).write_param(path, value)
    }
}

/// `position`, `target`, `up`, `left`, `right`, `top`, `bottom`, `near`,
/// `far` and `zoom`.
impl ParamTarget for OrthographicCamera {
    fields! {
        OrthographicCamera, "an orthographic camera",
        vectors { "position" => position, "target" => target, "up" => up },
        numbers {
            "left" => left, "right" => right, "top" => top, "bottom" => bottom,
            "near" => near, "far" => far, "zoom" => zoom,
        }
    }
}

/// The modifier's inputs by name, spaces and all (`Count X`), and `Frame`
/// and `Time`. A whole-number input stays one: it is given the nearest.
#[cfg(not(threers_lean))]
impl ParamTarget for crate::geometry_nodes::GeometryNodesModifier {
    fn read_param(&mut self, path: &str) -> Result<ParamValue, String> {
        use crate::geometry_nodes::Value;
        match path {
            "Frame" => return Ok(self.frame.into()),
            "Time" => return Ok(self.time.into()),
            _ => {}
        }
        Ok(match self.tree.group_inputs.get(path) {
            Some(Value::Float(v)) => (*v).into(),
            Some(Value::Int(v)) => (*v).into(),
            Some(Value::Bool(v)) => (*v).into(),
            Some(Value::Vector(v)) => (*v).into(),
            Some(Value::Color(c)) => Color::new(c[0], c[1], c[2]).into(),
            Some(Value::Rotation(q)) => (*q).into(),
            None => return Err(format!("the modifier's input {path:?} has no value")),
        })
    }

    fn write_param(&mut self, path: &str, value: ParamValue) -> Result<(), String> {
        use crate::geometry_nodes::Value;
        match path {
            "Frame" => {
                self.frame = one_number(value)? as f32;
                return Ok(());
            }
            "Time" => {
                self.time = one_number(value)? as f32;
                return Ok(());
            }
            _ => {}
        }
        let rotation = |q: [f64; 4]| {
            let q = q.map(|c| c as f32);
            Quaternion::new(q[0], q[1], q[2], q[3])
        };
        let new = match (self.tree.group_inputs.get(path), value) {
            (Some(Value::Float(_)), v) => Value::Float(one_number(v)? as f32),
            (Some(Value::Int(_)), v) => Value::Int(one_number(v)?.round() as i32),
            (Some(Value::Bool(_)), v) => {
                Value::Bool(v.as_bool().ok_or_else(|| takes("a bool", v))?)
            }
            (Some(Value::Vector(_)), ParamValue::Number(n)) => {
                Value::Vector(Vector3::new(n as f32, n as f32, n as f32))
            }
            (Some(Value::Vector(_)), v) => Value::Vector(vector3(v)?),
            (Some(Value::Color(old)), v) => {
                let c = color(v)?;
                Value::Color([c.r, c.g, c.b, old[3]])
            }
            (Some(Value::Rotation(_)), ParamValue::Rotation(q)) => Value::Rotation(rotation(q)),
            (Some(Value::Rotation(_)), v) => {
                let e = vector3(v)?;
                Value::Rotation(Quaternion::from_euler(Euler::new(e.x, e.y, e.z)))
            }
            // One the tree reads that nothing has set yet: as it comes.
            (None, v) => {
                if !self.inputs().iter().any(|i| i.name == path) {
                    return Err(format!("the modifier has no input {path:?}"));
                }
                match v {
                    ParamValue::Number(n) => Value::Float(n as f32),
                    ParamValue::Bool(b) => Value::Bool(b),
                    ParamValue::Vector(_) => Value::Vector(vector3(v)?),
                    ParamValue::Color(c) => {
                        Value::Color([c[0] as f32, c[1] as f32, c[2] as f32, 1.0])
                    }
                    ParamValue::Rotation(q) => Value::Rotation(rotation(q)),
                }
            }
        };
        self.set_input(path, new);
        Ok(())
    }
}
