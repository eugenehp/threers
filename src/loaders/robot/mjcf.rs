//! MJCF, MuJoCo's format: `<mujoco>` with a `<worldbody>` of nested bodies,
//! default classes, assets and a compiler block that sets the units.

use super::*;
use crate::loaders::xml::Element;
use crate::math::Matrix4;
use std::collections::HashMap;

/// Parse an MJCF document. `<include>`d files and mesh files are fetched
/// through `assets` by the path the file gives (meshes under the compiler's
/// `meshdir` or `assetdir`).
pub fn parse_mjcf(text: &str, assets: &dyn AssetResolver) -> Result<RobotModel, RobotLoadError> {
    let root =
        crate::loaders::xml::parse(text).map_err(|e| RobotLoadError::Xml(format!("{e:?}")))?;
    from_element(&root, assets)
}

type Attrs = HashMap<String, String>;

/// `<compiler>`: what the numbers mean.
struct Compiler {
    degrees: bool,
    eulerseq: String,
    meshdir: String,
    texturedir: String,
    autolimits: bool,
}

/// One default class: its parent and, per element kind, its attributes.
struct Class {
    parent: Option<String>,
    attrs: HashMap<String, Attrs>,
}

struct Ctx<'a> {
    compiler: Compiler,
    classes: HashMap<String, Class>,
    meshes: HashMap<String, Arc<BufferGeometry>>,
    hfields: HashMap<String, Arc<RobotHeightField>>,
    materials: HashMap<String, [f32; 4]>,
    assets: &'a dyn AssetResolver,
}

pub(super) fn from_element(
    root: &Element,
    assets: &dyn AssetResolver,
) -> Result<RobotModel, RobotLoadError> {
    if root.name != "mujoco" {
        return Err(RobotLoadError::NotThisFormat(format!(
            "MJCF's root is <mujoco>, not <{}>",
            root.name
        )));
    }
    let root = expand_includes(root, assets, 0)?;
    let mut model = RobotModel {
        name: root.attributes.get("model").cloned().unwrap_or_default(),
        ..Default::default()
    };

    let mut compiler = Compiler {
        degrees: true,
        eulerseq: "xyz".into(),
        meshdir: String::new(),
        texturedir: String::new(),
        autolimits: true,
    };
    for c in root.find_children("compiler") {
        if let Some(a) = c.attributes.get("angle") {
            compiler.degrees = a != "radian";
        }
        if let Some(s) = c.attributes.get("eulerseq") {
            compiler.eulerseq = s.clone();
        }
        if let Some(d) = c.attributes.get("assetdir") {
            compiler.meshdir = d.clone();
            compiler.texturedir = d.clone();
        }
        if let Some(d) = c.attributes.get("texturedir") {
            compiler.texturedir = d.clone();
        }
        if let Some(d) = c.attributes.get("meshdir") {
            compiler.meshdir = d.clone();
        }
        if let Some(a) = c.attributes.get("autolimits") {
            compiler.autolimits = a == "true";
        }
    }
    let mut ctx = Ctx {
        compiler,
        classes: HashMap::new(),
        meshes: HashMap::new(),
        hfields: HashMap::new(),
        materials: HashMap::new(),
        assets,
    };
    for d in root.find_children("default") {
        read_default(d, None, &mut ctx.classes);
    }
    for a in root.find_children("asset") {
        read_assets(a, &mut ctx, &mut model)?;
    }
    for v in root.find_children("visual") {
        if let Some(h) = v.find_child("headlight") {
            let rgb = |k: &str, d: [f32; 3]| -> Result<[f32; 3], RobotLoadError> {
                Ok(match h.attributes.get(k) {
                    Some(s) => {
                        let v = vec3(s)?;
                        [v.x, v.y, v.z]
                    }
                    None => d,
                })
            };
            let d = Headlight::default();
            model.headlight = Headlight {
                ambient: rgb("ambient", d.ambient)?,
                diffuse: rgb("diffuse", d.diffuse)?,
                specular: rgb("specular", d.specular)?,
                active: h.attributes.get("active").is_none_or(|a| a != "0"),
            };
        }
    }
    for o in root.find_children("option") {
        read_options(o, &mut model.options)?;
        if let Some(g) = o.attributes.get("gravity") {
            model.gravity = Some(vec3(g)?);
        }
        if let Some(b) = o.attributes.get("magnetic") {
            model.magnetic = Some(vec3(b)?);
        }
    }

    let worlds: Vec<Element> = root
        .find_children("worldbody")
        .into_iter()
        .map(|w| flatten(w, &ctx))
        .collect::<Result<_, _>>()?;
    for w in &worlds {
        // The world's own geoms: a fixed body, when there are any.
        // The world's own geoms and sites: a fixed body, when there are any.
        let geoms = body_geoms(w, "main", &ctx, &mut model)?;
        let framed = ["site", "camera", "light"]
            .iter()
            .any(|t| !w.find_children(t).is_empty());
        if !geoms.is_empty() || framed {
            let me = model.bodies.len();
            model.bodies.push(RobotBody {
                name: "world".into(),
                geoms,
                ..Default::default()
            });
            read_sites(w, me, "main", &ctx, &mut model)?;
            read_cameras_and_lights(w, me, "main", &ctx, &mut model)?;
        }
        if !w.find_children("flexcomp").is_empty() {
            let world = match model.bodies.iter().position(|b| b.name == "world") {
                Some(i) => i,
                None => {
                    model.bodies.push(RobotBody {
                        name: "world".into(),
                        ..Default::default()
                    });
                    model.bodies.len() - 1
                }
            };
            read_flexcomps(w, world, "main", &ctx, &mut model)?;
        }
        note_extras(w, &mut model);
        for b in w.find_children("body") {
            read_body(b, None, "main", &ctx, &mut model)?;
        }
    }

    for c in root.find_children("contact") {
        for e in c.find_children("exclude") {
            let get = |k: &str| e.attributes.get(k).and_then(|n| model.body(n));
            match (get("body1"), get("body2")) {
                (Some(a), Some(b)) => model.excluded_pairs.push((a, b)),
                _ => {
                    return Err(RobotLoadError::Invalid(format!(
                        "<exclude> names a body that is not defined: {:?}",
                        e.attributes
                    )));
                }
            }
        }
        for p in c.find_children("pair") {
            let a = ctx.resolve(p, "pair", "main");
            let one = |k: &str, d: f32| -> Result<f32, RobotLoadError> {
                Ok(a.get(k)
                    .map(|v| floats(v))
                    .transpose()?
                    .and_then(|v| v.first().copied())
                    .unwrap_or(d))
            };
            let fill = |k: &str, d: &[f32]| -> Result<Vec<f32>, RobotLoadError> {
                let mut out = d.to_vec();
                if let Some(v) = a.get(k) {
                    for (i, x) in floats(v)?.into_iter().take(d.len()).enumerate() {
                        out[i] = x;
                    }
                }
                Ok(out)
            };
            let f = fill("friction", &[1.0, 1.0, 0.005, 0.0001, 0.0001])?;
            let sr = fill("solref", &[0.02, 1.0])?;
            let si = fill("solimp", &[0.9, 0.95, 0.001, 0.5, 2.0])?;
            let (Some(g1), Some(g2)) = (a.get("geom1"), a.get("geom2")) else {
                return Err(RobotLoadError::Invalid(
                    "<pair> needs geom1 and geom2".into(),
                ));
            };
            model.pairs.push(ContactPair {
                name: a.get("name").cloned().unwrap_or_default(),
                geom1: g1.clone(),
                geom2: g2.clone(),
                condim: one("condim", 3.0)? as u32,
                friction: [f[0], f[1], f[2], f[3], f[4]],
                margin: one("margin", 0.0)?,
                gap: one("gap", 0.0)?,
                solref: [sr[0], sr[1]],
                solimp: [si[0], si[1], si[2], si[3], si[4]],
            });
        }
    }
    for a in root.find_children("actuator") {
        read_actuators(a, &ctx, &mut model)?;
    }
    for t in root.find_children("tendon") {
        read_tendons(t, &ctx, &mut model)?;
    }
    for e in root.find_children("equality") {
        read_equalities(e, &ctx, &mut model)?;
    }
    for k in root.find_children("keyframe") {
        for (i, key) in k.find_children("key").into_iter().enumerate() {
            let list = |name: &str| {
                key.attributes
                    .get(name)
                    .map_or(Ok(Vec::new()), |v| floats(v))
            };
            model.keyframes.push(RobotKeyframe {
                name: key
                    .attributes
                    .get("name")
                    .cloned()
                    .unwrap_or_else(|| format!("key{i}")),
                time: list("time")?.first().copied().unwrap_or(0.0),
                qpos: list("qpos")?,
                qvel: list("qvel")?,
                ctrl: list("ctrl")?,
                act: list("act")?,
                mpos: list("mpos")?,
                mquat: list("mquat")?,
            });
        }
    }
    for s in root.find_children("sensor") {
        read_sensors(s, &mut model);
    }
    for (tag, what) in [
        ("deformable", "deformable (flex and skin) elements"),
        ("extension", "plugins"),
    ] {
        if !root.find_children(tag).is_empty() {
            model.warn_once(format!("MJCF: ignored {what}"));
        }
    }
    Ok(model)
}

/// Splice each `<include file>`'s children in its place, recursively.
fn expand_includes(
    e: &Element,
    assets: &dyn AssetResolver,
    depth: usize,
) -> Result<Element, RobotLoadError> {
    if depth > 16 {
        return Err(RobotLoadError::Invalid(
            "<include> nested more than 16 deep".into(),
        ));
    }
    let mut out = Element {
        name: e.name.clone(),
        attributes: e.attributes.clone(),
        children: Vec::with_capacity(e.children.len()),
        text: e.text.clone(),
    };
    for c in &e.children {
        if c.name == "include" {
            let file = c.attributes.get("file").cloned().unwrap_or_default();
            let bytes = assets.resolve(&file).ok_or_else(|| {
                RobotLoadError::Invalid(format!("<include file={file:?}> could not be read"))
            })?;
            let text = String::from_utf8(bytes)
                .map_err(|_| RobotLoadError::Invalid(format!("{file}: not text")))?;
            let inc = crate::loaders::xml::parse(&text)
                .map_err(|err| RobotLoadError::Xml(format!("{file}: {err:?}")))?;
            let inc = expand_includes(&inc, assets, depth + 1)?;
            out.children.extend(inc.children);
        } else {
            out.children.push(expand_includes(c, assets, depth)?);
        }
    }
    Ok(out)
}

fn read_default(d: &Element, parent: Option<&str>, classes: &mut HashMap<String, Class>) {
    let name = d
        .attributes
        .get("class")
        .cloned()
        .unwrap_or_else(|| "main".into());
    let mut attrs: HashMap<String, Attrs> = HashMap::new();
    for c in &d.children {
        if c.name != "default" {
            attrs
                .entry(c.name.clone())
                .or_default()
                .extend(c.attributes.clone());
        }
    }
    classes.insert(
        name.clone(),
        Class {
            parent: parent.map(String::from),
            attrs,
        },
    );
    for c in d.find_children("default") {
        read_default(c, Some(&name), classes);
    }
}

impl Ctx<'_> {
    /// `e`'s attributes over its class's defaults for its kind (`tag`, which
    /// is `e.name` except for `freejoint`).
    fn resolve(&self, e: &Element, tag: &str, class: &str) -> Attrs {
        let class = e
            .attributes
            .get("class")
            .map(String::as_str)
            .unwrap_or(class);
        let mut chain = Vec::new();
        let mut c = Some(class.to_string());
        while let Some(name) = c {
            if chain.len() > 64 {
                break;
            }
            c = self.classes.get(&name).and_then(|k| k.parent.clone());
            chain.push(name);
        }
        if chain.last().map(String::as_str) != Some("main") {
            chain.push("main".into());
        }
        let mut out = Attrs::new();
        for name in chain.iter().rev() {
            if let Some(a) = self.classes.get(name).and_then(|k| k.attrs.get(tag)) {
                out.extend(a.clone());
            }
        }
        out.extend(e.attributes.clone());
        out
    }

    fn angle(&self, v: f32) -> f32 {
        if self.compiler.degrees {
            v.to_radians()
        } else {
            v
        }
    }

    /// The orientation an element's attributes give, in whichever of MJCF's
    /// five forms it uses.
    fn orientation(&self, a: &Attrs) -> Result<Quaternion, RobotLoadError> {
        if let Some(s) = a.get("quat") {
            let v = floats(s)?;
            if v.len() >= 4 {
                return Ok(Quaternion {
                    w: v[0],
                    x: v[1],
                    y: v[2],
                    z: v[3],
                }
                .normalize());
            }
        }
        if let Some(s) = a.get("axisangle") {
            let v = floats(s)?;
            if v.len() >= 4 {
                let axis = Vector3::new(v[0], v[1], v[2]).normalize();
                return Ok(Quaternion::from_axis_angle(axis, self.angle(v[3])));
            }
        }
        if let Some(s) = a.get("euler") {
            let v = floats(s)?;
            let mut q = Quaternion::identity();
            for (k, c) in self.compiler.eulerseq.chars().take(3).enumerate() {
                let axis = match c.to_ascii_lowercase() {
                    'x' => Vector3::new(1.0, 0.0, 0.0),
                    'y' => Vector3::new(0.0, 1.0, 0.0),
                    _ => Vector3::new(0.0, 0.0, 1.0),
                };
                let r =
                    Quaternion::from_axis_angle(axis, self.angle(v.get(k).copied().unwrap_or(0.0)));
                // Lower case turns about the moving axes, upper about the fixed.
                q = if c.is_ascii_lowercase() {
                    q.multiply(r)
                } else {
                    r.multiply(q)
                };
            }
            return Ok(q.normalize());
        }
        if let Some(s) = a.get("xyaxes") {
            let v = floats(s)?;
            if v.len() >= 6 {
                let x = Vector3::new(v[0], v[1], v[2]).normalize();
                let y0 = Vector3::new(v[3], v[4], v[5]);
                let y = (y0 - x * x.dot(y0)).normalize();
                return Ok(from_axes(x, y, x.cross(y)));
            }
        }
        if let Some(s) = a.get("zaxis") {
            let z = vec3(s)?.normalize();
            return Ok(Quaternion::from_unit_vectors(
                Vector3::new(0.0, 0.0, 1.0),
                z,
            ));
        }
        Ok(Quaternion::identity())
    }

    fn pose(&self, a: &Attrs) -> Result<Pose, RobotLoadError> {
        let position = match a.get("pos") {
            Some(s) => vec3(s)?,
            None => Vector3::ZERO,
        };
        Ok(Pose::new(position, self.orientation(a)?))
    }
}

/// The rotation whose columns are `x`, `y`, `z`.
fn from_axes(x: Vector3, y: Vector3, z: Vector3) -> Quaternion {
    let mut m = Matrix4::identity();
    let e = &mut m.elements;
    e[0] = x.x;
    e[1] = x.y;
    e[2] = x.z;
    e[4] = y.x;
    e[5] = y.y;
    e[6] = y.z;
    e[8] = z.x;
    e[9] = z.y;
    e[10] = z.z;
    Quaternion::from_rotation_matrix(&m).normalize()
}

fn read_assets(a: &Element, ctx: &mut Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    for m in a.find_children("mesh") {
        let attrs = ctx.resolve(m, "mesh", "main");
        let Some(file) = attrs.get("file") else {
            match (attrs.get("name"), attrs.get("vertex")) {
                (Some(name), Some(v)) => {
                    let scale = match attrs.get("scale") {
                        Some(s) => vec3(s)?,
                        None => Vector3::ONE,
                    };
                    let g = mesh_from_data(
                        &floats(v)?,
                        attrs.get("face").map(|f| floats(f)).transpose()?,
                    )?;
                    ctx.meshes.insert(name.clone(), Arc::new(scaled(g, scale)));
                }
                _ => model.warn_once(
                    "MJCF: a mesh with neither file nor vertices (or no name) is left out".into(),
                ),
            }
            continue;
        };
        let name = attrs.get("name").cloned().unwrap_or_else(|| {
            let stem = file.rsplit(['/', '\\']).next().unwrap_or(file);
            stem.rsplit_once('.').map_or(stem, |(s, _)| s).to_string()
        });
        let path = if ctx.compiler.meshdir.is_empty() {
            file.clone()
        } else {
            format!("{}/{}", ctx.compiler.meshdir.trim_end_matches('/'), file)
        };
        let Some(bytes) = ctx.assets.resolve(&path) else {
            model.warn_once(format!(
                "MJCF: mesh {path:?} could not be read; geoms using it are left out"
            ));
            continue;
        };
        let scale = match attrs.get("scale") {
            Some(s) => vec3(s)?,
            None => Vector3::ONE,
        };
        let g = scaled(mesh_from_bytes(&path, &bytes)?, scale);
        ctx.meshes.insert(name, Arc::new(g));
    }
    for t in a.find_children("texture") {
        if let Some(tex) =
            super::visual::read_texture(&t.attributes, &ctx.compiler.texturedir, ctx.assets, model)
        {
            if tex.kind == TextureKind::Skybox && model.skybox.is_none() {
                model.skybox = Some(tex.name.clone());
            }
            model.textures.retain(|old| old.name != tex.name);
            model.textures.push(tex);
        }
    }
    for m in a.find_children("material") {
        let attrs = ctx.resolve(m, "material", "main");
        let Some(name) = attrs.get("name") else {
            continue;
        };
        let one = |k: &str| -> Result<Option<f32>, RobotLoadError> {
            Ok(attrs
                .get(k)
                .map(|v| floats(v))
                .transpose()?
                .and_then(|v| v.first().copied()))
        };
        let mut mat = RobotMaterial {
            name: name.clone(),
            ..Default::default()
        };
        if let Some(rgba) = attrs.get("rgba") {
            mat.rgba = linear_rgba(&floats(rgba)?);
        }
        // A material's texture: its attribute, or its RGB layer.
        mat.texture = attrs.get("texture").cloned().or_else(|| {
            m.find_children("layer")
                .into_iter()
                .find(|l| l.attributes.get("role").is_none_or(|r| r == "rgb"))
                .and_then(|l| l.attributes.get("texture").cloned())
        });
        if let Some(r) = attrs.get("texrepeat") {
            let v = floats(r)?;
            mat.texrepeat = [
                v.first().copied().unwrap_or(1.0),
                v.get(1).copied().unwrap_or(1.0),
            ];
        }
        mat.texuniform = attrs.get("texuniform").is_some_and(|v| v == "true");
        mat.emission = one("emission")?.unwrap_or(0.0);
        mat.specular = one("specular")?.unwrap_or(0.5);
        mat.shininess = one("shininess")?.unwrap_or(0.5);
        mat.reflectance = one("reflectance")?.unwrap_or(0.0);
        mat.metallic = one("metallic")?.filter(|v| *v >= 0.0);
        mat.roughness = one("roughness")?.filter(|v| *v >= 0.0);
        ctx.materials.insert(name.clone(), mat.rgba);
        model.materials.retain(|old| old.name != mat.name);
        model.materials.push(mat);
    }
    for h in a.find_children("hfield") {
        if let Some(field) = read_hfield(&h.attributes, &ctx.compiler.meshdir, ctx.assets, model)? {
            ctx.hfields.insert(field.name.clone(), Arc::new(field));
        }
    }
    Ok(())
}

/// Elements of a body the model has no place for.
fn note_extras(b: &Element, model: &mut RobotModel) {
    if !b.find_children("composite").is_empty() {
        model.warn_once("MJCF: ignored composites".into());
    }
}

fn read_body(
    b: &Element,
    parent: Option<usize>,
    class: &str,
    ctx: &Ctx,
    model: &mut RobotModel,
) -> Result<(), RobotLoadError> {
    let attrs = b.attributes.clone();
    let class = attrs
        .get("childclass")
        .map(String::as_str)
        .unwrap_or(class)
        .to_string();
    let mut body = RobotBody {
        name: attrs
            .get("name")
            .cloned()
            .unwrap_or_else(|| format!("body{}", model.bodies.len())),
        parent,
        pose: ctx.pose(&attrs)?,
        mocap: attrs.get("mocap").is_some_and(|m| m == "true"),
        gravcomp: attrs
            .get("gravcomp")
            .map(|g| floats(g))
            .transpose()?
            .and_then(|v| v.first().copied())
            .unwrap_or(0.0),
        ..Default::default()
    };

    for j in &b.children {
        let (tag, kind) = match j.name.as_str() {
            "joint" => ("joint", None),
            "freejoint" => ("joint", Some(RobotJointKind::Free)),
            _ => continue,
        };
        let a = if kind.is_some() {
            j.attributes.clone()
        } else {
            ctx.resolve(j, tag, &class)
        };
        let kind = match kind {
            Some(k) => k,
            None => match a.get("type").map(String::as_str).unwrap_or("hinge") {
                "hinge" => RobotJointKind::Hinge,
                "slide" => RobotJointKind::Slide,
                "ball" => RobotJointKind::Ball,
                "free" => RobotJointKind::Free,
                other => {
                    return Err(RobotLoadError::Invalid(format!(
                        "joint type {other:?} is not MJCF's"
                    )));
                }
            },
        };
        let name = a
            .get("name")
            .cloned()
            .unwrap_or_else(|| format!("{}_joint{}", body.name, body.joints.len()));
        let mut joint = RobotJoint::new(name, kind);
        if let Some(p) = a.get("pos") {
            joint.position = vec3(p)?;
        }
        if let Some(ax) = a.get("axis") {
            let v = vec3(ax)?;
            if v.length() > 0.0 {
                joint.axis = v.normalize();
            }
        }
        let num = |k: &str| a.get(k).and_then(|v| floats(v).ok()?.first().copied());
        let angular = matches!(kind, RobotJointKind::Hinge | RobotJointKind::Ball);
        let unit = |v: f32| if angular { ctx.angle(v) } else { v };
        let limited = match a.get("limited").map(String::as_str) {
            Some("true") => true,
            Some("false") => false,
            _ => ctx.compiler.autolimits && a.contains_key("range"),
        };
        if limited && let Some(r) = a.get("range") {
            let r = floats(r)?;
            if r.len() >= 2 && r[0] < r[1] {
                // A ball's range is a cone: its second number, the most it
                // may turn from the model's pose whichever way.
                joint.range = Some((unit(r[0]), unit(r[1])));
            }
        }
        joint.reference = num("ref").map(unit).unwrap_or(0.0);
        joint.spring_reference = num("springref").map(unit).unwrap_or(0.0);
        joint.damping = num("damping").unwrap_or(0.0);
        joint.stiffness = num("stiffness").unwrap_or(0.0);
        joint.friction = num("frictionloss").unwrap_or(0.0);
        body.joints.push(joint);
    }

    if let Some(i) = b.find_child("inertial") {
        let a = &i.attributes;
        let pose = ctx.pose(a)?;
        let mass = a
            .get("mass")
            .map(|m| floats(m))
            .transpose()?
            .and_then(|v| v.first().copied())
            .unwrap_or(0.0);
        let inertia = if let Some(full) = a.get("fullinertia") {
            let v = floats(full)?;
            let t = [0, 1, 2, 3, 4, 5].map(|k| v.get(k).copied().unwrap_or(0.0));
            Inertial::rotate_tensor(t, pose.rotation)
        } else {
            let d = match a.get("diaginertia") {
                Some(s) => vec3(s)?,
                None => Vector3::ZERO,
            };
            Inertial::rotated_diagonal(d, pose.rotation)
        };
        body.inertial = Some(Inertial {
            mass,
            center: pose.position,
            inertia,
        });
    }

    body.geoms = body_geoms(b, &class, ctx, model)?;
    note_extras(b, model);
    let me = model.bodies.len();
    model.bodies.push(body);
    read_sites(b, me, &class, ctx, model)?;
    read_cameras_and_lights(b, me, &class, ctx, model)?;
    read_flexcomps(b, me, &class, ctx, model)?;
    for c in b.find_children("body") {
        read_body(c, Some(me), &class, ctx, model)?;
    }
    Ok(())
}

fn body_geoms(
    b: &Element,
    class: &str,
    ctx: &Ctx,
    model: &mut RobotModel,
) -> Result<Vec<RobotGeom>, RobotLoadError> {
    let mut out = Vec::new();
    for (k, g) in b.find_children("geom").into_iter().enumerate() {
        let a = ctx.resolve(g, "geom", class);
        let num = |key: &str| a.get(key).and_then(|v| floats(v).ok()?.first().copied());
        let size = match a.get("size") {
            Some(s) => floats(s)?,
            None => Vec::new(),
        };
        let s = |i: usize| size.get(i).copied().unwrap_or(0.0);
        let ty = a.get("type").map(String::as_str).unwrap_or("sphere");
        let mut pose = ctx.pose(&a)?;

        // `fromto`: a capsule or cylinder from one point to another.
        let mut half_length = s(1);
        if let Some(ft) = a.get("fromto") {
            let v = floats(ft)?;
            if v.len() >= 6 && matches!(ty, "capsule" | "cylinder") {
                let from = Vector3::new(v[0], v[1], v[2]);
                let to = Vector3::new(v[3], v[4], v[5]);
                let d = to - from;
                half_length = d.length() * 0.5;
                pose.position = (from + to) * 0.5;
                pose.rotation = if d.length() > 0.0 {
                    Quaternion::from_unit_vectors(Vector3::new(0.0, 0.0, 1.0), d.normalize())
                } else {
                    Quaternion::identity()
                };
            } else if v.len() >= 6 {
                model.warn_once(format!(
                    "MJCF: fromto on a {ty} geom is not read; its pos is used"
                ));
            }
        }

        let shape = match ty {
            "sphere" => GeomShape::Sphere { radius: s(0) },
            "capsule" => GeomShape::Capsule {
                radius: s(0),
                half_length,
            },
            "cylinder" => GeomShape::Cylinder {
                radius: s(0),
                half_length,
            },
            "box" => GeomShape::Box {
                half_extents: Vector3::new(s(0), s(1), s(2)),
            },
            "ellipsoid" => GeomShape::Ellipsoid {
                radii: Vector3::new(s(0), s(1), s(2)),
            },
            "plane" => GeomShape::Plane {
                half_size: (s(0), s(1)),
            },
            "mesh" => {
                let name = a.get("mesh").cloned().unwrap_or_default();
                match ctx.meshes.get(&name) {
                    Some(g) => GeomShape::Mesh {
                        geometry: g.clone(),
                    },
                    None => {
                        model.warn_once(format!(
                            "MJCF: mesh {name:?} is not available; its geoms are left out"
                        ));
                        continue;
                    }
                }
            }
            "hfield" => {
                let name = a.get("hfield").cloned().unwrap_or_default();
                match ctx.hfields.get(&name) {
                    Some(f) => GeomShape::HeightField { field: f.clone() },
                    None => {
                        model.warn_once(format!(
                            "MJCF: height field {name:?} is not available; its geoms are left out"
                        ));
                        continue;
                    }
                }
            }
            other => {
                model.warn_once(format!(
                    "MJCF: geom type {other:?} is not supported; left out"
                ));
                continue;
            }
        };

        let contype = num("contype").unwrap_or(1.0) as i64;
        let conaffinity = num("conaffinity").unwrap_or(1.0) as i64;
        let group = num("group").unwrap_or(0.0) as i64;
        let rgba = match a.get("rgba") {
            Some(c) => Some(linear_rgba(&floats(c)?)),
            None => a
                .get("material")
                .and_then(|m| ctx.materials.get(m))
                .copied(),
        }
        .or(Some(linear_rgba(&[0.5, 0.5, 0.5, 1.0])));
        let visible = group < 3 && rgba.is_none_or(|c| c[3] > 0.0);
        let contact = geom_contact(&a, contype, conaffinity)?;
        let fluid = match a.get("fluidshape").map(String::as_str) {
            Some("ellipsoid") => {
                let mut c = [0.5, 0.25, 1.5, 1.0, 1.0];
                if let Some(v) = a.get("fluidcoef") {
                    for (k, x) in floats(v)?.into_iter().take(5).enumerate() {
                        c[k] = x;
                    }
                }
                Some(c)
            }
            _ => None,
        };
        out.push(RobotGeom {
            contact,
            fluid,
            material: a
                .get("material")
                .filter(|m| ctx.materials.contains_key(*m))
                .cloned(),
            name: a.get("name").cloned().unwrap_or_else(|| {
                format!(
                    "{}_geom{k}",
                    b.attributes
                        .get("name")
                        .map(String::as_str)
                        .unwrap_or("world")
                )
            }),
            shape,
            pose,
            usage: GeomUse {
                collision: contype != 0 || conaffinity != 0,
                visual: visible,
            },
            rgba,
            friction: num("friction"),
            density: Some(num("density").unwrap_or(1000.0)),
            mass: num("mass"),
        });
    }
    Ok(out)
}

/// `<actuator>`: every kind MuJoCo has, as a motor, position or velocity
/// servo when it is one, else as its general model (gain, bias, dynamics).
fn read_actuators(a: &Element, ctx: &Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    for e in &a.children {
        let tag = e.name.as_str();
        let attrs = ctx.resolve(e, tag, "main");
        let num = |k: &str| attrs.get(k).and_then(|v| floats(v).ok()?.first().copied());
        let list = |k: &str| -> Result<Vec<f32>, RobotLoadError> {
            attrs.get(k).map_or(Ok(Vec::new()), |v| floats(v))
        };
        let name = attrs
            .get("name")
            .cloned()
            .unwrap_or_else(|| format!("actuator{}", model.actuators.len()));
        let range = |r: &str, limited: &str| -> Result<Option<(f32, f32)>, RobotLoadError> {
            let on = match attrs.get(limited).map(String::as_str) {
                Some("true") => true,
                Some("false") => false,
                _ => ctx.compiler.autolimits && attrs.contains_key(r),
            };
            let v = list(r)?;
            Ok((on && v.len() >= 2 && v[0] <= v[1]).then(|| (v[0], v[1])))
        };
        let general = |dynamics, gain, bias| -> Result<ActuatorKind, RobotLoadError> {
            let lr = list("lengthrange")?;
            Ok(ActuatorKind::General(Box::new(GeneralActuator {
                dynamics,
                gain,
                bias,
                act_range: range("actrange", "actlimited")?,
                length_range: (lr.len() >= 2 && lr[0] < lr[1]).then(|| (lr[0], lr[1])),
            })))
        };
        let kp = num("kp").unwrap_or(1.0);
        let kv = num("kv").unwrap_or(0.0);
        let kind = match tag {
            "motor" => ActuatorKind::Motor { gain: 1.0 },
            "position" => {
                if attrs.contains_key("dampratio")
                    || attrs.get("inheritrange").is_some_and(|v| v != "0")
                {
                    model.warn_once(
                        "MJCF: position actuators' dampratio and inheritrange are not modelled"
                            .into(),
                    );
                }
                match num("timeconst").filter(|t| *t > 0.0) {
                    // Filtered: the setpoint follows the control.
                    Some(tau) => general(
                        ActuatorDynamics::FilterExact { tau },
                        ActuatorGain::Fixed(kp),
                        ActuatorBias::Affine([0.0, -kp, -kv]),
                    )?,
                    None => ActuatorKind::Position { kp, kv },
                }
            }
            "velocity" => ActuatorKind::Velocity {
                kv: num("kv").unwrap_or(1.0),
            },
            "intvelocity" => general(
                ActuatorDynamics::Integrator,
                ActuatorGain::Fixed(kp),
                ActuatorBias::Affine([0.0, -kp, -kv]),
            )?,
            "damper" => general(
                ActuatorDynamics::None,
                ActuatorGain::Affine([0.0, 0.0, -num("kv").unwrap_or(1.0)]),
                ActuatorBias::None,
            )?,
            "cylinder" => {
                let area = match num("diameter") {
                    Some(d) => std::f32::consts::PI / 4.0 * d * d,
                    None => num("area").unwrap_or(1.0),
                };
                let b = list("bias")?;
                let b = |i: usize| b.get(i).copied().unwrap_or(0.0);
                general(
                    ActuatorDynamics::Filter {
                        tau: num("timeconst").unwrap_or(1.0),
                    },
                    ActuatorGain::Fixed(area),
                    ActuatorBias::Affine([b(0), b(1), b(2)]),
                )?
            }
            "muscle" => {
                let tc = list("timeconst")?;
                let d = MuscleParams::default();
                let r = list("range")?;
                let p = MuscleParams {
                    range: (
                        r.first().copied().unwrap_or(d.range.0),
                        r.get(1).copied().unwrap_or(d.range.1),
                    ),
                    force: num("force").unwrap_or(d.force),
                    scale: num("scale").unwrap_or(d.scale),
                    lmin: num("lmin").unwrap_or(d.lmin),
                    lmax: num("lmax").unwrap_or(d.lmax),
                    vmax: num("vmax").unwrap_or(d.vmax),
                    fpmax: num("fpmax").unwrap_or(d.fpmax),
                    fvmax: num("fvmax").unwrap_or(d.fvmax),
                };
                general(
                    ActuatorDynamics::Muscle {
                        tau_act: tc.first().copied().unwrap_or(0.01),
                        tau_deact: tc.get(1).copied().unwrap_or(0.04),
                        smoothing: num("tausmooth").unwrap_or(0.0),
                    },
                    ActuatorGain::Muscle(p),
                    ActuatorBias::Muscle(p),
                )?
            }
            "adhesion" => general(
                ActuatorDynamics::None,
                ActuatorGain::Fixed(num("gain").unwrap_or(1.0)),
                ActuatorBias::None,
            )?,
            "general" => {
                let gain = list("gainprm")?;
                let bias = list("biasprm")?;
                let dynprm = list("dynprm")?;
                let g = |i: usize| {
                    gain.get(i)
                        .copied()
                        .unwrap_or(if i == 0 { 1.0 } else { 0.0 })
                };
                let b = |i: usize| bias.get(i).copied().unwrap_or(0.0);
                let dyn0 = dynprm.first().copied().unwrap_or(1.0);
                let dynamics = match attrs.get("dyntype").map_or("none", String::as_str) {
                    "none" => ActuatorDynamics::None,
                    "integrator" => ActuatorDynamics::Integrator,
                    "filter" => ActuatorDynamics::Filter { tau: dyn0 },
                    "filterexact" => ActuatorDynamics::FilterExact { tau: dyn0 },
                    "muscle" => ActuatorDynamics::Muscle {
                        tau_act: dynprm.first().copied().unwrap_or(0.01),
                        tau_deact: dynprm.get(1).copied().unwrap_or(0.04),
                        smoothing: dynprm.get(2).copied().unwrap_or(0.0),
                    },
                    other => {
                        model.warn_once(format!(
                            "MJCF: actuator dynamics {other:?} are not modelled"
                        ));
                        continue;
                    }
                };
                let gaintype = match attrs.get("gaintype").map_or("fixed", String::as_str) {
                    "fixed" => ActuatorGain::Fixed(g(0)),
                    "affine" => ActuatorGain::Affine([g(0), g(1), g(2)]),
                    "muscle" => ActuatorGain::Muscle(MuscleParams::from_prm(&gain)),
                    other => {
                        model.warn_once(format!("MJCF: actuator gain {other:?} is not modelled"));
                        continue;
                    }
                };
                let biastype = match attrs.get("biastype").map_or("none", String::as_str) {
                    "none" => ActuatorBias::None,
                    "affine" => ActuatorBias::Affine([b(0), b(1), b(2)]),
                    "muscle" => ActuatorBias::Muscle(MuscleParams::from_prm(&bias)),
                    other => {
                        model.warn_once(format!("MJCF: actuator bias {other:?} is not modelled"));
                        continue;
                    }
                };
                // The plain shapes keep their exact, implicit mappings.
                match (dynamics, gaintype, biastype) {
                    (ActuatorDynamics::None, ActuatorGain::Fixed(g0), ActuatorBias::None) => {
                        ActuatorKind::Motor { gain: g0 }
                    }
                    (
                        ActuatorDynamics::None,
                        ActuatorGain::Fixed(g0),
                        ActuatorBias::Affine([b0, b1, b2]),
                    ) if b0 == 0.0 && (b1 + g0).abs() <= 1e-6 * g0.abs().max(1.0) => {
                        ActuatorKind::Position { kp: g0, kv: -b2 }
                    }
                    (d, g, b) => general(d, g, b)?,
                }
            }
            other => {
                model.warn_once(format!("MJCF: {other} actuators are not modelled"));
                continue;
            }
        };
        let gears = list("gear")?;
        let gear6 = [0, 1, 2, 3, 4, 5].map(|i| {
            gears
                .get(i)
                .copied()
                .unwrap_or(if i == 0 { 1.0 } else { 0.0 })
        });
        let target = match (
            attrs.get("joint").or(attrs.get("jointinparent")),
            attrs.get("tendon"),
            attrs.get("site"),
            attrs.get("body"),
        ) {
            (Some(j), ..) => ActuatorTarget::Joint(j.clone()),
            (None, Some(t), ..) => ActuatorTarget::Tendon(t.clone()),
            (None, None, Some(site), _) => ActuatorTarget::Site {
                site: site.clone(),
                refsite: attrs.get("refsite").cloned(),
                gear: gear6,
            },
            (None, None, None, Some(b)) => ActuatorTarget::Body(b.clone()),
            _ => {
                model.warn_once("MJCF: slider-crank actuators are not modelled".into());
                continue;
            }
        };
        let gear = if matches!(target, ActuatorTarget::Site { .. }) {
            1.0
        } else {
            gear6[0]
        };
        model.actuators.push(RobotActuator {
            name,
            target,
            kind,
            gear,
            ctrl_range: range("ctrlrange", "ctrllimited")?,
            force_range: range("forcerange", "forcelimited")?,
            delay: read_delay(&attrs)?,
        });
    }
    Ok(())
}

fn read_sites(
    b: &Element,
    body: usize,
    class: &str,
    ctx: &Ctx,
    model: &mut RobotModel,
) -> Result<(), RobotLoadError> {
    for (k, e) in b.find_children("site").into_iter().enumerate() {
        let a = ctx.resolve(e, "site", class);
        let size = match a.get("size") {
            Some(v) => floats(v)?,
            None => Vec::new(),
        };
        let s = |i: usize| size.get(i).copied().unwrap_or(0.005);
        let zone = match a.get("type").map(String::as_str).unwrap_or("sphere") {
            "capsule" => SiteZone::Capsule {
                radius: s(0),
                half_length: s(1),
            },
            "cylinder" => SiteZone::Cylinder {
                radius: s(0),
                half_length: s(1),
            },
            "box" => SiteZone::Box {
                half_extents: Vector3::new(s(0), s(1), s(2)),
            },
            "ellipsoid" => SiteZone::Ellipsoid {
                radii: Vector3::new(s(0), s(1), s(2)),
            },
            _ => SiteZone::Sphere { radius: s(0) },
        };
        let name = a
            .get("name")
            .cloned()
            .unwrap_or_else(|| format!("{}_site{k}", model.bodies[body].name));
        model.sites.push(RobotSite {
            name,
            body,
            pose: ctx.pose(&a)?,
            zone,
        });
    }
    Ok(())
}

/// `<sensor>`: those that read what a rigid-body simulation has. The rest are
/// named in the warnings.
fn read_sensors(e: &Element, model: &mut RobotModel) {
    for (k, s) in e.children.iter().enumerate() {
        let a = &s.attributes;
        let get = |key: &str| a.get(key).cloned().unwrap_or_default();
        let opt = |key: &str| a.get(key).cloned();
        let object_of = |ty: Option<&String>, name: String| -> Option<SensorObject> {
            Some(match ty?.as_str() {
                "body" => SensorObject::Body(name),
                "xbody" => SensorObject::XBody(name),
                "geom" => SensorObject::Geom(name),
                "site" => SensorObject::Site(name),
                "camera" => SensorObject::Camera(name),
                _ => return None,
            })
        };
        let object = || object_of(a.get("objtype"), get("objname"));
        let frame = |f: fn(SensorObject) -> SensorKind| object().map(f);
        // Geom-distance sides: geom1 or body1, geom2 or body2.
        let side = |n: u8| -> Option<GeomSet> {
            match (opt(&format!("geom{n}")), opt(&format!("body{n}"))) {
                (Some(g), _) => Some(GeomSet::Geom(g)),
                (None, Some(b)) => Some(GeomSet::Body(b)),
                _ => None,
            }
        };
        let kind = match s.name.as_str() {
            "jointpos" => Some(SensorKind::JointPos(get("joint"))),
            "jointvel" => Some(SensorKind::JointVel(get("joint"))),
            "ballquat" => Some(SensorKind::BallQuat(get("joint"))),
            "ballangvel" => Some(SensorKind::BallAngVel(get("joint"))),
            "actuatorpos" => Some(SensorKind::ActuatorPos(get("actuator"))),
            "actuatorvel" => Some(SensorKind::ActuatorVel(get("actuator"))),
            "actuatorfrc" => Some(SensorKind::ActuatorFrc(get("actuator"))),
            "jointactuatorfrc" => Some(SensorKind::JointActuatorFrc(get("joint"))),
            "tendonactuatorfrc" => Some(SensorKind::TendonActuatorFrc(get("tendon"))),
            "jointlimitpos" => Some(SensorKind::JointLimitPos(get("joint"))),
            "jointlimitvel" => Some(SensorKind::JointLimitVel(get("joint"))),
            "jointlimitfrc" => Some(SensorKind::JointLimitFrc(get("joint"))),
            "tendonlimitpos" => Some(SensorKind::TendonLimitPos(get("tendon"))),
            "tendonlimitvel" => Some(SensorKind::TendonLimitVel(get("tendon"))),
            "tendonlimitfrc" => Some(SensorKind::TendonLimitFrc(get("tendon"))),
            "framepos" => frame(SensorKind::FramePos),
            "framequat" => frame(SensorKind::FrameQuat),
            "framexaxis" => frame(SensorKind::FrameXAxis),
            "frameyaxis" => frame(SensorKind::FrameYAxis),
            "framezaxis" => frame(SensorKind::FrameZAxis),
            "framelinvel" => frame(SensorKind::FrameLinVel),
            "frameangvel" => frame(SensorKind::FrameAngVel),
            "framelinacc" => frame(SensorKind::FrameLinAcc),
            "frameangacc" => frame(SensorKind::FrameAngAcc),
            "subtreecom" => Some(SensorKind::SubtreeCom(get("body"))),
            "subtreelinvel" => Some(SensorKind::SubtreeLinVel(get("body"))),
            "subtreeangmom" => Some(SensorKind::SubtreeAngMom(get("body"))),
            "gyro" => Some(SensorKind::Gyro(get("site"))),
            "velocimeter" => Some(SensorKind::Velocimeter(get("site"))),
            "accelerometer" => Some(SensorKind::Accelerometer(get("site"))),
            "touch" => Some(SensorKind::Touch(get("site"))),
            "force" => Some(SensorKind::Force(get("site"))),
            "torque" => Some(SensorKind::Torque(get("site"))),
            "rangefinder" => Some(SensorKind::Rangefinder(get("site"))),
            "magnetometer" => Some(SensorKind::Magnetometer(get("site"))),
            "camprojection" => Some(SensorKind::CamProjection {
                site: get("site"),
                camera: get("camera"),
            }),
            "tendonpos" => Some(SensorKind::TendonPos(get("tendon"))),
            "tendonvel" => Some(SensorKind::TendonVel(get("tendon"))),
            "insidesite" => object().map(|object| SensorKind::InsideSite {
                object,
                site: get("site"),
            }),
            "geomdist" | "geomnormal" | "geomfromto" => {
                side(1)
                    .zip(side(2))
                    .map(|(from, to)| match s.name.as_str() {
                        "geomdist" => SensorKind::GeomDist { from, to },
                        "geomnormal" => SensorKind::GeomNormal { from, to },
                        _ => SensorKind::GeomFromTo { from, to },
                    })
            }
            "e_potential" => Some(SensorKind::EnergyPotential),
            "e_kinetic" => Some(SensorKind::EnergyKinetic),
            "clock" => Some(SensorKind::Clock),
            "user" => Some(SensorKind::User {
                dim: a
                    .get("dim")
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(1),
            }),
            "contact" => {
                let fields = [
                    "found", "force", "torque", "dist", "pos", "normal", "tangent",
                ];
                let mut data = [false; 7];
                let asked = a.get("data").map_or("found", String::as_str);
                for word in asked.split_whitespace() {
                    if let Some(i) = fields.iter().position(|f| *f == word) {
                        data[i] = true;
                    }
                }
                Some(SensorKind::Contact(ContactSpec {
                    geom1: opt("geom1"),
                    geom2: opt("geom2"),
                    body1: opt("body1"),
                    body2: opt("body2"),
                    subtree1: opt("subtree1"),
                    subtree2: opt("subtree2"),
                    site: opt("site"),
                    num: a
                        .get("num")
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(1),
                    data,
                    reduce: match a.get("reduce").map(String::as_str) {
                        Some("mindist") => ContactReduce::MinDist,
                        Some("maxforce") => ContactReduce::MaxForce,
                        Some("netforce") => ContactReduce::NetForce,
                        _ => ContactReduce::None,
                    },
                }))
            }
            other => {
                model.warn_once(format!("MJCF: {other} sensors are not modelled"));
                continue;
            }
        };
        let Some(kind) = kind else {
            model.warn_once(format!(
                "MJCF: {} sensors on objtype {:?} are not modelled",
                s.name,
                get("objtype")
            ));
            continue;
        };
        // A reference frame, for the frame sensors.
        let reference = match a.get("reftype") {
            Some(_) if !s.name.starts_with("frame") => None,
            Some(ty) => match object_of(Some(ty), get("refname")) {
                Some(r) => Some(r),
                None => {
                    model.warn_once(format!(
                        "MJCF: frame sensors relative to a {ty} are not modelled"
                    ));
                    continue;
                }
            },
            None => None,
        };
        model.sensors.push(RobotSensor {
            name: a
                .get("name")
                .cloned()
                .unwrap_or_else(|| format!("sensor{k}")),
            kind,
            reference,
            cutoff: a
                .get("cutoff")
                .and_then(|v| floats(v).ok()?.first().copied())
                .unwrap_or(0.0),
            delay: read_delay(a).unwrap_or_default(),
        });
    }
}

/// `<tendon>`: each one's path or joint coefficients, and its range,
/// spring and damper.
fn read_tendons(t: &Element, ctx: &Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    for (k, e) in t.children.iter().enumerate() {
        let a = ctx.resolve(e, "tendon", "main");
        let name = a
            .get("name")
            .cloned()
            .unwrap_or_else(|| format!("tendon{k}"));
        let path = match e.name.as_str() {
            "spatial" => {
                let mut steps = Vec::new();
                for c in &e.children {
                    match c.name.as_str() {
                        "site" => steps.push(TendonStep::Site(
                            c.attributes.get("site").cloned().unwrap_or_default(),
                        )),
                        "geom" => steps.push(TendonStep::Geom {
                            geom: c.attributes.get("geom").cloned().unwrap_or_default(),
                            side_site: c.attributes.get("sidesite").cloned(),
                        }),
                        "pulley" => steps.push(TendonStep::Pulley {
                            divisor: c
                                .attributes
                                .get("divisor")
                                .and_then(|v| floats(v).ok()?.first().copied())
                                .unwrap_or(1.0),
                        }),
                        _ => {}
                    }
                }
                TendonPath::Spatial(steps)
            }
            "fixed" => TendonPath::Fixed(
                e.find_children("joint")
                    .into_iter()
                    .map(|j| {
                        let coef = j
                            .attributes
                            .get("coef")
                            .and_then(|v| floats(v).ok()?.first().copied())
                            .unwrap_or(1.0);
                        (j.attributes.get("joint").cloned().unwrap_or_default(), coef)
                    })
                    .collect(),
            ),
            _ => continue,
        };
        let num = |key: &str| a.get(key).and_then(|v| floats(v).ok()?.first().copied());
        let limited = match a.get("limited").map(String::as_str) {
            Some("true") => true,
            Some("false") => false,
            _ => ctx.compiler.autolimits && a.contains_key("range"),
        };
        let range = match (limited, a.get("range")) {
            (true, Some(r)) => {
                let r = floats(r)?;
                (r.len() >= 2 && r[0] <= r[1]).then(|| (r[0], r[1]))
            }
            _ => None,
        };
        // `springlength` "-1" (MuJoCo's default) means the model's length.
        let spring_length = num("springlength").filter(|l| *l >= 0.0);
        let friction = num("frictionloss").unwrap_or(0.0);
        model.tendons.push(RobotTendon {
            name,
            path,
            range,
            stiffness: num("stiffness").unwrap_or(0.0),
            damping: num("damping").unwrap_or(0.0),
            spring_length,
            friction,
        });
    }
    Ok(())
}

/// `<equality>`: connects, welds, and joint and tendon couplings.
fn read_equalities(e: &Element, ctx: &Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    for (k, c) in e.children.iter().enumerate() {
        let a = ctx.resolve(c, "equality", "main");
        let get = |key: &str| a.get(key).cloned();
        let vec_or = |key: &str| -> Result<Vector3, RobotLoadError> {
            a.get(key).map_or(Ok(Vector3::ZERO), |v| vec3(v))
        };
        let poly = || -> Result<[f32; 5], RobotLoadError> {
            let v = match a.get("polycoef") {
                Some(p) => floats(p)?,
                None => vec![0.0, 1.0],
            };
            Ok([0, 1, 2, 3, 4].map(|i| v.get(i).copied().unwrap_or(0.0)))
        };
        let sites = || match (get("site1"), get("site2")) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => None,
        };
        let kind = match c.name.as_str() {
            "connect" => match sites() {
                Some((site1, site2)) => EqualityKind::ConnectSites { site1, site2 },
                None => EqualityKind::Connect {
                    body1: get("body1").unwrap_or_default(),
                    body2: get("body2"),
                    anchor: vec_or("anchor")?,
                },
            },
            "weld" => {
                // `relpose`'s default has an all-zero quaternion, meaning "as
                // in the model"; a stated one is a pose to pull to.
                if let Some(r) = a.get("relpose")
                    && floats(r)?.iter().skip(3).any(|q| *q != 0.0)
                {
                    model.warn_once(
                        "MJCF: weld relpose is not modelled; the model's relative pose is held"
                            .into(),
                    );
                }
                match sites() {
                    Some((site1, site2)) => EqualityKind::WeldSites { site1, site2 },
                    None => EqualityKind::Weld {
                        body1: get("body1").unwrap_or_default(),
                        body2: get("body2"),
                        anchor: vec_or("anchor")?,
                    },
                }
            }
            "joint" => EqualityKind::Joint {
                joint1: get("joint1").unwrap_or_default(),
                joint2: get("joint2"),
                poly: poly()?,
            },
            "tendon" => EqualityKind::Tendon {
                tendon1: get("tendon1").unwrap_or_default(),
                tendon2: get("tendon2"),
                poly: poly()?,
            },
            other => {
                model.warn_once(format!(
                    "MJCF: {other} equality constraints are not modelled"
                ));
                continue;
            }
        };
        model.equalities.push(RobotEquality {
            name: get("name").unwrap_or_else(|| format!("equality{k}")),
            kind,
            active: a.get("active").is_none_or(|v| v != "false"),
        });
    }
    Ok(())
}

/// A body's `<camera>`s and `<light>`s.
fn read_cameras_and_lights(
    b: &Element,
    body: usize,
    class: &str,
    ctx: &Ctx,
    model: &mut RobotModel,
) -> Result<(), RobotLoadError> {
    let mode = |a: &Attrs| match a.get("mode").map(String::as_str) {
        Some("track") => CamLightMode::Track,
        Some("trackcom") => CamLightMode::TrackCom,
        Some("targetbody") => {
            CamLightMode::TargetBody(a.get("target").cloned().unwrap_or_default())
        }
        Some("targetbodycom") => {
            CamLightMode::TargetBodyCom(a.get("target").cloned().unwrap_or_default())
        }
        _ => CamLightMode::Fixed,
    };
    let pair = |a: &Attrs, k: &str| -> Result<Option<[f32; 2]>, RobotLoadError> {
        Ok(match a.get(k) {
            Some(v) => {
                let v = floats(v)?;
                Some([
                    v.first().copied().unwrap_or(0.0),
                    v.get(1).copied().unwrap_or(0.0),
                ])
            }
            None => None,
        })
    };
    for (k, e) in b.find_children("camera").into_iter().enumerate() {
        let a = ctx.resolve(e, "camera", class);
        let resolution = match pair(&a, "resolution")? {
            Some([w, h]) => [w.max(1.0) as u32, h.max(1.0) as u32],
            None => [1, 1],
        };
        // Intrinsics count only against a sensor size; pixel forms are
        // converted through the resolution, as MuJoCo compiles them.
        let intrinsics = match pair(&a, "sensorsize")? {
            Some(sensor) if sensor[0] > 0.0 && sensor[1] > 0.0 => {
                let per = |px: [f32; 2]| {
                    [
                        px[0] / resolution[0] as f32 * sensor[0],
                        px[1] / resolution[1] as f32 * sensor[1],
                    ]
                };
                let focal = match (pair(&a, "focal")?, pair(&a, "focalpixel")?) {
                    (Some(f), _) => f,
                    (None, Some(p)) => per(p),
                    _ => [0.0, 0.0],
                };
                let principal = match (pair(&a, "principal")?, pair(&a, "principalpixel")?) {
                    (Some(p), _) => p,
                    (None, Some(p)) => per(p),
                    _ => [0.0, 0.0],
                };
                Some(CameraIntrinsics {
                    focal,
                    principal,
                    sensor_size: sensor,
                })
            }
            _ => None,
        };
        model.cameras.push(RobotCamera {
            name: a
                .get("name")
                .cloned()
                .unwrap_or_else(|| format!("{}_camera{k}", model.bodies[body].name)),
            body,
            pose: ctx.pose(&a)?,
            mode: mode(&a),
            // Degrees whatever the compiler's angle unit, as in MuJoCo.
            fovy: a
                .get("fovy")
                .map(|v| floats(v))
                .transpose()?
                .and_then(|v| v.first().copied())
                .unwrap_or(45.0),
            orthographic: a.get("projection").is_some_and(|p| p == "orthographic"),
            resolution,
            intrinsics,
        });
    }
    for (k, e) in b.find_children("light").into_iter().enumerate() {
        let a = ctx.resolve(e, "light", class);
        let v3 = |key: &str, d: Vector3| -> Result<Vector3, RobotLoadError> {
            Ok(match a.get(key) {
                Some(s) => vec3(s)?,
                None => d,
            })
        };
        let rgb = |key: &str, d: f32| -> Result<[f32; 3], RobotLoadError> {
            let v = v3(key, Vector3::new(d, d, d))?;
            Ok([v.x, v.y, v.z])
        };
        let one = |key: &str, d: f32| -> Result<f32, RobotLoadError> {
            Ok(a.get(key)
                .map(|v| floats(v))
                .transpose()?
                .and_then(|v| v.first().copied())
                .unwrap_or(d))
        };
        let kind = match (
            a.get("type").map(String::as_str),
            a.get("directional").map(String::as_str),
        ) {
            (Some("directional"), _) | (None, Some("true")) => LightKind::Directional,
            (Some("point"), _) => LightKind::Point,
            (Some("image"), _) => {
                model.warn_once("MJCF: image lights are drawn as spot lights".into());
                LightKind::Spot
            }
            _ => LightKind::Spot,
        };
        let direction = v3("dir", Vector3::new(0.0, 0.0, -1.0))?;
        let att = v3("attenuation", Vector3::new(1.0, 0.0, 0.0))?;
        model.lights.push(RobotLight {
            name: a
                .get("name")
                .cloned()
                .unwrap_or_else(|| format!("{}_light{k}", model.bodies[body].name)),
            body,
            position: v3("pos", Vector3::ZERO)?,
            direction: if direction.length() > 0.0 {
                direction.normalize()
            } else {
                Vector3::new(0.0, 0.0, -1.0)
            },
            mode: mode(&a),
            kind,
            cast_shadow: a.get("castshadow").is_none_or(|v| v == "true"),
            active: a.get("active").is_none_or(|v| v == "true"),
            attenuation: [att.x, att.y, att.z],
            cutoff: one("cutoff", 45.0)?,
            exponent: one("exponent", 10.0)?,
            ambient: rgb("ambient", 0.0)?,
            diffuse: rgb("diffuse", 0.7)?,
            specular: rgb("specular", 0.3)?,
            intensity: one("intensity", 0.0)?,
            range: one("range", 10.0)?,
        });
    }
    Ok(())
}

/// One `<hfield>`: from a PNG (grey levels, its top row at +Y), MuJoCo's
/// binary format (two ints, rows and columns, then the floats), the
/// `elevation` attribute, or flat when only its size is given; then
/// normalized to 0..1, as MuJoCo does. Files are under `meshdir`.
fn read_hfield(
    a: &Attrs,
    meshdir: &str,
    assets: &dyn AssetResolver,
    model: &mut RobotModel,
) -> Result<Option<RobotHeightField>, RobotLoadError> {
    let name = a.get("name").cloned().or_else(|| {
        let file = a.get("file")?;
        let stem = file.rsplit(['/', '\\']).next().unwrap_or(file);
        Some(stem.rsplit_once('.').map_or(stem, |(s, _)| s).to_string())
    });
    let Some(name) = name else {
        model.warn_once("MJCF: an unnamed height field can be nothing's; left out".into());
        return Ok(None);
    };
    let size = match a.get("size") {
        Some(s) => floats(s)?,
        None => Vec::new(),
    };
    if size.len() < 4 || size.iter().take(4).any(|v| *v <= 0.0) {
        return Err(RobotLoadError::Invalid(format!(
            "height field {name:?} needs a size of four positive numbers"
        )));
    }
    let count = |k: &str| -> Result<usize, RobotLoadError> {
        Ok(a.get(k)
            .map(|v| floats(v))
            .transpose()?
            .and_then(|v| v.first().copied())
            .unwrap_or(0.0) as usize)
    };
    let (mut nrow, mut ncol) = (count("nrow")?, count("ncol")?);
    let mut data: Vec<f32> = match a.get("elevation") {
        Some(e) => floats(e)?,
        None => Vec::new(),
    };
    if let Some(file) = a.get("file") {
        let path = if meshdir.is_empty() {
            file.clone()
        } else {
            format!("{}/{}", meshdir.trim_end_matches('/'), file)
        };
        let Some(bytes) = assets.resolve(&path) else {
            model.warn_once(format!(
                "MJCF: height field {path:?} could not be read; its geoms are left out"
            ));
            return Ok(None);
        };
        let png = a
            .get("content_type")
            .map_or(path.to_ascii_lowercase().ends_with(".png"), |t| {
                t == "image/png"
            });
        if png {
            let Ok(img) = crate::utils::png::decode_png16(&bytes) else {
                model.warn_once(format!(
                    "MJCF: height field {path:?} is not a PNG this can read; left out"
                ));
                return Ok(None);
            };
            (nrow, ncol) = (img.height as usize, img.width as usize);
            // Rows reversed: the image's bottom row is row 0, at −Y.
            data = Vec::with_capacity(nrow * ncol);
            for r in 0..nrow {
                for c in 0..ncol {
                    let i = ((nrow - 1 - r) * ncol + c) * 4;
                    let px = &img.rgba[i..i + 3];
                    data.push((px[0] as f32 + px[1] as f32 + px[2] as f32) / 3.0);
                }
            }
        } else {
            let int = |k: usize| {
                bytes
                    .get(4 * k..4 * k + 4)
                    .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            };
            match (int(0), int(1)) {
                (Some(r), Some(c))
                    if r > 0 && c > 0 && bytes.len() == 8 + 4 * (r as usize) * (c as usize) =>
                {
                    (nrow, ncol) = (r as usize, c as usize);
                    data = bytes[8..]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect();
                }
                _ => {
                    model.warn_once(format!(
                        "MJCF: height field {path:?} is not in MuJoCo's format; left out"
                    ));
                    return Ok(None);
                }
            }
        }
    } else if data.is_empty() {
        // Only a size: flat until written, as MuJoCo starts it.
        data = vec![0.0; nrow * ncol];
    }
    if nrow < 2 || ncol < 2 || data.len() != nrow * ncol {
        return Err(RobotLoadError::Invalid(format!(
            "height field {name:?} needs at least 2 × 2 samples, nrow × ncol of them"
        )));
    }
    let (lo, hi) = data
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(*v), hi.max(*v))
        });
    if lo > hi {
        return Err(RobotLoadError::Invalid(format!(
            "height field {name:?} has no finite samples"
        )));
    }
    for v in &mut data {
        *v -= lo;
        if hi - lo > f32::EPSILON {
            *v /= hi - lo;
        }
    }
    Ok(Some(RobotHeightField {
        name,
        nrow,
        ncol,
        elevation: data,
        size: [size[0], size[1], size[2], size[3]],
    }))
}

/// A geom's contact parameters, from its attributes over its defaults.
fn geom_contact(a: &Attrs, contype: i64, conaffinity: i64) -> Result<GeomContact, RobotLoadError> {
    let d = GeomContact::default();
    let one = |k: &str, d: f32| -> Result<f32, RobotLoadError> {
        Ok(a.get(k)
            .map(|v| floats(v))
            .transpose()?
            .and_then(|v| v.first().copied())
            .unwrap_or(d))
    };
    let fill = |k: &str, d: &[f32]| -> Result<Vec<f32>, RobotLoadError> {
        let mut out = d.to_vec();
        if let Some(v) = a.get(k) {
            for (i, x) in floats(v)?.into_iter().take(d.len()).enumerate() {
                out[i] = x;
            }
        }
        Ok(out)
    };
    let f = fill("friction", &d.friction)?;
    let sr = fill("solref", &d.solref)?;
    let si = fill("solimp", &d.solimp)?;
    Ok(GeomContact {
        contype: contype.clamp(0, u32::MAX as i64) as u32,
        conaffinity: conaffinity.clamp(0, u32::MAX as i64) as u32,
        condim: one("condim", 3.0)? as u32,
        friction: [f[0], f[1], f[2]],
        margin: one("margin", 0.0)?,
        gap: one("gap", 0.0)?,
        priority: one("priority", 0.0)? as i32,
        solmix: one("solmix", 1.0)?,
        solref: [sr[0], sr[1]],
        solimp: [si[0], si[1], si[2], si[3], si[4]],
    })
}

/// An actuator's or sensor's `delay`, `nsample` and `interp`. A delay with
/// no samples keeps enough for it at MuJoCo's default step.
fn read_delay(a: &Attrs) -> Result<Delay, RobotLoadError> {
    let one = |k: &str| -> Result<Option<f32>, RobotLoadError> {
        Ok(a.get(k)
            .map(|v| floats(v))
            .transpose()?
            .and_then(|v| v.first().copied()))
    };
    let seconds = one("delay")?.unwrap_or(0.0).max(0.0);
    let samples = one("nsample")?.unwrap_or(0.0).max(0.0) as usize;
    let interp = match a.get("interp").map(String::as_str) {
        Some("linear") => Interp::Linear,
        Some("cubic") => Interp::Cubic,
        _ => Interp::Hold,
    };
    let samples = if seconds > 0.0 && samples == 0 {
        (seconds / 0.002).ceil() as usize + 2
    } else {
        samples
    };
    Ok(Delay {
        seconds,
        samples,
        interp,
    })
}

/// `<option>` and its `<flag>`s.
fn read_options(o: &Element, opt: &mut ModelOptions) -> Result<(), RobotLoadError> {
    let a = &o.attributes;
    let one = |k: &str| -> Result<Option<f32>, RobotLoadError> {
        Ok(a.get(k)
            .map(|v| floats(v))
            .transpose()?
            .and_then(|v| v.first().copied()))
    };
    if let Some(t) = one("timestep")? {
        opt.timestep = t;
    }
    if let Some(r) = one("impratio")? {
        opt.impratio = r;
    }
    if let Some(d) = one("density")? {
        opt.density = d;
    }
    if let Some(v) = one("viscosity")? {
        opt.viscosity = v;
    }
    if let Some(w) = a.get("wind") {
        opt.wind = vec3(w)?;
    }
    if let Some(i) = a.get("integrator") {
        opt.integrator = match i.as_str() {
            "RK4" => Integrator::RK4,
            "implicit" => Integrator::Implicit,
            "implicitfast" => Integrator::ImplicitFast,
            _ => Integrator::Euler,
        };
    }
    if let Some(c) = a.get("cone") {
        opt.elliptic_cones = c == "elliptic";
    }
    for f in o.find_children("flag") {
        for (name, value) in &f.attributes {
            opt.flags.retain(|(n, _)| n != name);
            opt.flags.push((name.clone(), value == "enable"));
        }
    }
    Ok(())
}

/// `e` with its `<frame>`s and `<replicate>`s expanded into their contents,
/// placed — each child's pose composed with the frame's, written back as
/// `pos` and `quat` — so the rest of the reader never sees them. Bodies'
/// subtrees are expanded too.
fn flatten(e: &Element, ctx: &Ctx) -> Result<Element, RobotLoadError> {
    let mut out = Element {
        name: e.name.clone(),
        attributes: e.attributes.clone(),
        children: Vec::with_capacity(e.children.len()),
        text: e.text.clone(),
    };
    for c in &e.children {
        match c.name.as_str() {
            "frame" => {
                let pose = ctx.pose(&c.attributes)?;
                let class = c.attributes.get("childclass");
                for k in flatten(c, ctx)?.children {
                    out.children.push(place(k, &pose, class, ctx)?);
                }
            }
            "replicate" => {
                let a = &c.attributes;
                let count = a
                    .get("count")
                    .map(|v| floats(v))
                    .transpose()?
                    .and_then(|v| v.first().copied())
                    .unwrap_or(0.0) as usize;
                let offset = match a.get("offset") {
                    Some(o) => vec3(o)?,
                    None => Vector3::ZERO,
                };
                let euler = match a.get("euler") {
                    Some(v) => floats(v)?,
                    None => vec![0.0; 3],
                };
                let turn = |k: f32| -> Result<Quaternion, RobotLoadError> {
                    let mut at = Attrs::new();
                    at.insert(
                        "euler".into(),
                        euler
                            .iter()
                            .map(|e| (e * k).to_string())
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                    ctx.orientation(&at)
                };
                let rotation = turn(1.0)?;
                let sep = a.get("sep").cloned().unwrap_or_default();
                let digits = count.to_string().len();
                let class = a.get("childclass");
                let inner = flatten(c, ctx)?;
                // As MuJoCo accumulates it: each copy's place is the last's
                // plus the offset turned back by the turns so far.
                let (mut position, mut accumulated) = (Vector3::ZERO, Quaternion::identity());
                for i in 0..count {
                    let pose = Pose::new(position, turn(i as f32)?);
                    let suffix = format!("{sep}{i:0digits$}");
                    for k in &inner.children {
                        out.children
                            .push(place(suffixed(k, &suffix), &pose, class, ctx)?);
                    }
                    position = position + offset.apply_quaternion(accumulated.conjugate());
                    accumulated = accumulated.multiply(rotation);
                }
            }
            "body" => out.children.push(flatten(c, ctx)?),
            _ => out.children.push(c.clone()),
        }
    }
    Ok(out)
}

/// `e` and everything in it with `suffix` on their names.
fn suffixed(e: &Element, suffix: &str) -> Element {
    let mut out = e.clone();
    if let Some(n) = out.attributes.get_mut("name") {
        n.push_str(suffix);
    }
    out.children = e.children.iter().map(|c| suffixed(c, suffix)).collect();
    out
}

/// One element of a frame's, placed in the frame's parent: its pose composed
/// with the frame's, and the frame's `childclass` its class unless it has
/// one.
fn place(
    mut e: Element,
    frame: &Pose,
    class: Option<&String>,
    ctx: &Ctx,
) -> Result<Element, RobotLoadError> {
    let fmt = |v: Vector3| format!("{} {} {}", v.x, v.y, v.z);
    if let Some(c) = class {
        let key = if e.name == "body" {
            "childclass"
        } else {
            "class"
        };
        if !e.attributes.contains_key(key) && !e.attributes.contains_key("class") {
            e.attributes.insert(key.into(), c.clone());
        }
    }
    match e.name.as_str() {
        "light" => {
            let p = e
                .attributes
                .get("pos")
                .map(|v| vec3(v))
                .transpose()?
                .unwrap_or(Vector3::ZERO);
            e.attributes
                .insert("pos".into(), fmt(frame.transform_point(p)));
            if let Some(d) = e.attributes.get("dir") {
                let d = vec3(d)?.apply_quaternion(frame.rotation);
                e.attributes.insert("dir".into(), fmt(d));
            }
        }
        "joint" => {
            let p = e
                .attributes
                .get("pos")
                .map(|v| vec3(v))
                .transpose()?
                .unwrap_or(Vector3::ZERO);
            e.attributes
                .insert("pos".into(), fmt(frame.transform_point(p)));
            if let Some(axis) = e.attributes.get("axis") {
                let axis = vec3(axis)?.apply_quaternion(frame.rotation);
                e.attributes.insert("axis".into(), fmt(axis));
            }
        }
        "geom" if e.attributes.contains_key("fromto") => {
            let v = floats(&e.attributes["fromto"])?;
            if v.len() >= 6 {
                let a = frame.transform_point(Vector3::new(v[0], v[1], v[2]));
                let b = frame.transform_point(Vector3::new(v[3], v[4], v[5]));
                e.attributes
                    .insert("fromto".into(), format!("{} {}", fmt(a), fmt(b)));
            }
        }
        "body" | "geom" | "site" | "camera" | "frame" => {
            let pose = frame.compose(&ctx.pose(&e.attributes)?);
            for k in ["euler", "axisangle", "xyaxes", "zaxis"] {
                e.attributes.remove(k);
            }
            let q = pose.rotation;
            e.attributes.insert("pos".into(), fmt(pose.position));
            e.attributes
                .insert("quat".into(), format!("{} {} {} {}", q.w, q.x, q.y, q.z));
        }
        _ => {}
    }
    Ok(e)
}

/// A mesh from its `vertex` list and, if given, its `face` list; without
/// faces, the vertices' convex hull, as MuJoCo makes it.
fn mesh_from_data(
    vertex: &[f32],
    face: Option<Vec<f32>>,
) -> Result<BufferGeometry, RobotLoadError> {
    let points: Vec<Vector3> = vertex
        .as_chunks::<3>()
        .0
        .iter()
        .map(|v| Vector3::new(v[0], v[1], v[2]))
        .collect();
    if points.len() < 4 && face.is_none() {
        return Err(RobotLoadError::Invalid(
            "a mesh's vertices need at least 4 points for a hull".into(),
        ));
    }
    let Some(face) = face else {
        return Ok(crate::geometries::ConvexGeometry::new(&points));
    };
    let mut indices = Vec::with_capacity(face.len());
    for f in &face {
        let i = *f as usize;
        if i >= points.len() {
            return Err(RobotLoadError::Invalid(format!(
                "a mesh face names vertex {i}, past its {}",
                points.len()
            )));
        }
        indices.push(i as u32);
    }
    let mut g = BufferGeometry::new();
    g.set_attribute(
        "position",
        crate::core::BufferAttribute::new(points.iter().flat_map(|p| [p.x, p.y, p.z]).collect(), 3),
    );
    g.set_index(indices);
    crate::utils::compute_vertex_normals(&mut g);
    Ok(g)
}

/// A body's `<flexcomp>`s: `grid` (and `direct`) objects, as MuJoCo lays
/// them out — points centred, each square two triangles, each cube six
/// tetrahedra.
fn read_flexcomps(
    b: &Element,
    body: usize,
    class: &str,
    ctx: &Ctx,
    model: &mut RobotModel,
) -> Result<(), RobotLoadError> {
    for (k, e) in b.find_children("flexcomp").into_iter().enumerate() {
        let a = ctx.resolve(e, "flexcomp", class);
        let one = |a: &Attrs, key: &str, d: f32| -> Result<f32, RobotLoadError> {
            Ok(a.get(key)
                .map(|v| floats(v))
                .transpose()?
                .and_then(|v| v.first().copied())
                .unwrap_or(d))
        };
        let name = a.get("name").cloned().unwrap_or_else(|| format!("flex{k}"));
        let dim = one(&a, "dim", 2.0)? as usize;
        let ty = a.get("type").map(String::as_str).unwrap_or("grid");
        let count = match a.get("count") {
            Some(c) => floats(c)?,
            None => vec![10.0, 10.0, 1.0],
        };
        let n = [0, 1, 2].map(|i| count.get(i).copied().unwrap_or(1.0).max(1.0) as usize);
        let (mut points, mut elements): (Vec<Vector3>, Vec<Vec<usize>>) = (Vec::new(), Vec::new());
        match ty {
            "grid" => {
                let spacing = match a.get("spacing") {
                    Some(c) => floats(c)?,
                    None => vec![0.02; 3],
                };
                let sp = [0, 1, 2].map(|i| spacing.get(i).copied().unwrap_or(0.02));
                let at =
                    |i: usize, axis: usize| sp[axis] * (i as f32 - 0.5 * (n[axis] as f32 - 1.0));
                match dim {
                    1 => {
                        for ix in 0..n[0] {
                            points.push(Vector3::new(at(ix, 0), 0.0, 0.0));
                            if ix + 1 < n[0] {
                                elements.push(vec![ix, ix + 1]);
                            }
                        }
                    }
                    2 => {
                        let id = |ix: usize, iy: usize| n[2] * n[1] * ix + n[2] * iy;
                        for ix in 0..n[0] {
                            for iy in 0..n[1] {
                                points.push(Vector3::new(at(ix, 0), at(iy, 1), 0.0));
                                if ix + 1 < n[0] && iy + 1 < n[1] {
                                    let v = [
                                        id(ix, iy),
                                        id(ix + 1, iy),
                                        id(ix + 1, iy + 1),
                                        id(ix, iy + 1),
                                    ];
                                    elements.push(vec![v[0], v[1], v[2]]);
                                    elements.push(vec![v[0], v[2], v[3]]);
                                }
                            }
                        }
                    }
                    _ => {
                        const CUBE: [[usize; 4]; 6] = [
                            [0, 3, 1, 7],
                            [0, 1, 4, 7],
                            [1, 3, 2, 7],
                            [1, 2, 6, 7],
                            [1, 5, 4, 7],
                            [1, 6, 5, 7],
                        ];
                        let id =
                            |ix: usize, iy: usize, iz: usize| n[2] * n[1] * ix + n[2] * iy + iz;
                        for ix in 0..n[0] {
                            for iy in 0..n[1] {
                                for iz in 0..n[2] {
                                    points.push(Vector3::new(at(ix, 0), at(iy, 1), at(iz, 2)));
                                    if ix + 1 < n[0] && iy + 1 < n[1] && iz + 1 < n[2] {
                                        let v = [
                                            id(ix, iy, iz),
                                            id(ix + 1, iy, iz),
                                            id(ix + 1, iy + 1, iz),
                                            id(ix, iy + 1, iz),
                                            id(ix, iy, iz + 1),
                                            id(ix + 1, iy, iz + 1),
                                            id(ix + 1, iy + 1, iz + 1),
                                            id(ix, iy + 1, iz + 1),
                                        ];
                                        for t in CUBE {
                                            elements.push(t.iter().map(|&c| v[c]).collect());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            "direct" => {
                let p = floats(a.get("point").map(String::as_str).unwrap_or(""))?;
                points = p
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| Vector3::new(c[0], c[1], c[2]))
                    .collect();
                let el = floats(a.get("element").map(String::as_str).unwrap_or(""))?;
                elements = el
                    .chunks(dim + 1)
                    .map(|c| c.iter().map(|&x| x as usize).collect())
                    .collect();
            }
            other => {
                model.warn_once(format!(
                    "MJCF: flexcomp type {other:?} is not read; left out"
                ));
                continue;
            }
        }
        if elements.iter().flatten().any(|&i| i >= points.len()) {
            return Err(RobotLoadError::Invalid(format!(
                "flexcomp {name:?} names a point it does not have"
            )));
        }
        // Placed by its pos, orientation and scale.
        let scale = match a.get("scale") {
            Some(s) => vec3(s)?,
            None => Vector3::ONE,
        };
        let pose = ctx.pose(&a)?;
        for p in &mut points {
            *p = pose.transform_point(Vector3::new(p.x * scale.x, p.y * scale.y, p.z * scale.z));
        }
        // Pins: by point, by range of points, or by grid coordinates.
        let mut pinned = Vec::new();
        for pin in e.find_children("pin") {
            if let Some(ids) = pin.attributes.get("id") {
                pinned.extend(floats(ids)?.into_iter().map(|x| x as usize));
            }
            if let Some(r) = pin.attributes.get("range") {
                for pair in floats(r)?.chunks(2).filter(|c| c.len() == 2) {
                    pinned.extend(pair[0] as usize..=pair[1] as usize);
                }
            }
            if let Some(g) = pin.attributes.get("grid") {
                for c in floats(g)?.chunks(dim.max(1)) {
                    let c: Vec<usize> = c.iter().map(|&x| x as usize).collect();
                    let at = |k: usize| c.get(k).copied().unwrap_or(0);
                    pinned.push(
                        n[2] * n[1] * at(0) + n[2] * at(1) + if dim >= 3 { at(2) } else { 0 },
                    );
                }
            }
        }
        pinned.sort();
        pinned.dedup();
        pinned.retain(|&i| i < points.len());
        let edge = e
            .find_child("edge")
            .map(|x| x.attributes.clone())
            .unwrap_or_default();
        let elasticity = e
            .find_child("elasticity")
            .map(|x| x.attributes.clone())
            .unwrap_or_default();
        let contact_attrs = e
            .find_child("contact")
            .map(|x| x.attributes.clone())
            .unwrap_or_default();
        let contact = geom_contact(
            &contact_attrs,
            one(&contact_attrs, "contype", 1.0)? as i64,
            one(&contact_attrs, "conaffinity", 1.0)? as i64,
        )?;
        model.flexes.push(RobotFlex {
            name,
            body,
            dim,
            points,
            elements,
            pinned,
            mass: one(&a, "mass", 1.0)?,
            radius: one(&a, "radius", 0.005)?,
            edge_equality: edge.get("equality").is_some_and(|v| v == "true"),
            edge_stiffness: one(&edge, "stiffness", 0.0)?,
            edge_damping: one(&edge, "damping", 0.0)?,
            young: one(&elasticity, "young", 0.0)?,
            poisson: one(&elasticity, "poisson", 0.0)?,
            thickness: one(&elasticity, "thickness", -1.0)?,
            damping: one(&elasticity, "damping", 0.0)?,
            elastic2d: match elasticity.get("elastic2d").map(String::as_str) {
                Some("bend") => 1,
                Some("stretch") => 2,
                Some("both") => 3,
                _ => 0,
            },
            rgba: a
                .get("rgba")
                .map(|c| floats(c))
                .transpose()?
                .map(|c| linear_rgba(&c)),
            material: a.get("material").cloned(),
            contact,
        });
    }
    Ok(())
}
