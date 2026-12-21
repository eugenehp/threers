//! URDF: `<robot>` with `<link>`s and the `<joint>`s that tree them.

use super::*;
use crate::loaders::xml::Element;
use std::collections::HashMap;

/// Parse a URDF document. Meshes are fetched through `assets` by the
/// filename the file gives (`package://…` or a relative path).
pub fn parse_urdf(text: &str, assets: &dyn AssetResolver) -> Result<RobotModel, RobotLoadError> {
    let root = super::document::parse(text)?;
    from_element(&root, assets)
}

pub(super) fn from_element(
    root: &Element,
    assets: &dyn AssetResolver,
) -> Result<RobotModel, RobotLoadError> {
    if root.name != "robot" {
        return Err(RobotLoadError::NotThisFormat(format!(
            "URDF's root is <robot>, not <{}>",
            root.name
        )));
    }
    let mut model = RobotModel {
        name: root.attributes.get("name").cloned().unwrap_or_default(),
        ..Default::default()
    };

    // Named materials, defined at the top level and referred to by visuals.
    let mut materials: HashMap<String, [f32; 4]> = HashMap::new();
    for m in root.find_children("material") {
        if let (Some(name), Some(rgba)) = (m.attributes.get("name"), material_rgba(m)?) {
            materials.insert(name.clone(), rgba);
        }
        if let Some(name) = m.attributes.get("name") {
            textured_material(m, name, assets, &mut model)?;
        }
    }

    let links: Vec<&Element> = root.find_children("link");
    let joints: Vec<&Element> = root.find_children("joint");
    let mut parent_of: HashMap<&str, &Element> = HashMap::new();
    for j in &joints {
        let child = attr_of_child(j, "child", "link")?;
        if parent_of.insert(child, j).is_some() {
            return Err(RobotLoadError::Invalid(format!(
                "link {child:?} is the child of two joints"
            )));
        }
    }
    let link_names: Vec<&str> = links
        .iter()
        .map(|l| l.attributes.get("name").map(String::as_str).unwrap_or(""))
        .collect();
    for j in &joints {
        for role in ["parent", "child"] {
            let name = attr_of_child(j, role, "link")?;
            if !link_names.contains(&name) {
                return Err(RobotLoadError::Invalid(format!(
                    "joint {:?} names {role} link {name:?}, which is not defined",
                    j.attributes.get("name").map(String::as_str).unwrap_or("")
                )));
            }
        }
    }

    // Parents before children: walk from the roots (links no joint names as
    // a child) down.
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut queue: Vec<(&str, Option<usize>)> = link_names
        .iter()
        .filter(|n| !parent_of.contains_key(*n))
        .map(|n| (*n, None))
        .collect();
    if queue.is_empty() && !links.is_empty() {
        return Err(RobotLoadError::Invalid(
            "the joints form a loop: no link is a root".into(),
        ));
    }
    let mut head = 0;
    while head < queue.len() {
        let (name, parent) = queue[head];
        head += 1;
        let link = links[link_names.iter().position(|n| *n == name).unwrap()];
        let mut body = link_body(link, &materials, assets, &mut model)?;
        body.parent = parent;
        if let Some(j) = parent_of.get(name) {
            apply_joint(j, &mut body, &mut model)?;
        }
        index.insert(name, model.bodies.len());
        let me = model.bodies.len();
        model.bodies.push(body);
        for j in &joints {
            if attr_of_child(j, "parent", "link")? == name {
                queue.push((attr_of_child(j, "child", "link")?, Some(me)));
            }
        }
    }
    if model.bodies.len() < links.len() {
        return Err(RobotLoadError::Invalid("the joints form a loop".into()));
    }

    for t in root.find_children("transmission") {
        read_transmission(t, &joints, &mut model)?;
    }
    if !root.find_children("gazebo").is_empty() {
        model.warn_once("URDF: ignored <gazebo> extensions".into());
    }
    Ok(model)
}

/// A `SimpleTransmission` to an effort interface (ros_control's usual) as a
/// motor on its joint: its mechanical reduction the gear, the joint's effort
/// limit the ceiling. Position and velocity interfaces name no gains, and
/// other transmissions couple joints in ways this has no model for; both are
/// named in the warnings.
fn read_transmission(
    t: &Element,
    joints: &[&Element],
    model: &mut RobotModel,
) -> Result<(), RobotLoadError> {
    let text = |e: Option<&Element>| e.map(|e| e.text.trim().to_string()).unwrap_or_default();
    // The type: an element (current) or an attribute (old).
    let ty = match t.find_child("type") {
        Some(e) => e.text.trim().to_string(),
        None => t.attributes.get("type").cloned().unwrap_or_default(),
    };
    if !ty.ends_with("SimpleTransmission") {
        model.warn_once(format!("URDF: transmission type {ty:?} is not modelled"));
        return Ok(());
    }
    let (Some(joint), Some(actuator)) = (t.find_child("joint"), t.find_child("actuator")) else {
        return Ok(());
    };
    let joint_name = joint.attributes.get("name").cloned().unwrap_or_default();
    // The interface on the joint (current) or the actuator (old).
    let interface = [joint, actuator]
        .iter()
        .map(|e| text(e.find_child("hardwareInterface")))
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    if !interface.contains("Effort") {
        model.warn_once(format!(
            "URDF: {interface:?} transmissions name no gains; only effort interfaces are modelled"
        ));
        return Ok(());
    }
    let gear = match text(actuator.find_child("mechanicalReduction")).as_str() {
        "" => 1.0,
        r => floats(r)?.first().copied().unwrap_or(1.0),
    };
    // The joint's effort limit is on the joint, after the reduction.
    let effort = joints
        .iter()
        .find(|j| j.attributes.get("name") == Some(&joint_name))
        .and_then(|j| j.find_child("limit"))
        .and_then(|l| l.attributes.get("effort"))
        .and_then(|e| floats(e).ok()?.first().copied())
        .filter(|e| *e > 0.0);
    model.actuators.push(RobotActuator {
        delay: Default::default(),
        native: None,
        prm_exact: None,
        exact: Default::default(),
        actearly: false,
        damping: [0.0; 3],
        armature: 0.0,
        dampratio: None,
        inheritrange: None,
        name: actuator
            .attributes
            .get("name")
            .cloned()
            .unwrap_or_else(|| format!("{joint_name}_motor")),
        target: ActuatorTarget::Joint(joint_name),
        kind: ActuatorKind::Motor { gain: 1.0 },
        gear,
        gear_full: [gear, 0.0, 0.0, 0.0, 0.0, 0.0],
        group: 0,
        ctrl_range: None,
        force_range: effort.map(|e| {
            let f = (e / gear).abs();
            (-f, f)
        }),
        pid: None,
    });
    Ok(())
}

fn attr_of_child<'a>(e: &'a Element, child: &str, attr: &str) -> Result<&'a str, RobotLoadError> {
    e.find_child(child)
        .and_then(|c| c.attributes.get(attr))
        .map(String::as_str)
        .ok_or_else(|| {
            RobotLoadError::Invalid(format!(
                "<{}> {:?} has no <{child} {attr}=…>",
                e.name,
                e.attributes.get("name").map(String::as_str).unwrap_or("")
            ))
        })
}

/// `<origin xyz rpy>`: rpy is roll about X, then pitch about Y, then yaw about
/// Z, each about the fixed axes — `Rz(y) · Ry(p) · Rx(r)`.
fn origin(e: &Element) -> Result<Pose, RobotLoadError> {
    let Some(o) = e.find_child("origin") else {
        return Ok(Pose::IDENTITY);
    };
    let position = match o.attributes.get("xyz") {
        Some(s) => vec3(s)?,
        None => Vector3::ZERO,
    };
    let rpy = match o.attributes.get("rpy") {
        Some(s) => vec3(s)?,
        None => Vector3::ZERO,
    };
    let q = |axis: Vector3, a: f32| Quaternion::from_axis_angle(axis, a);
    let rotation = q(Vector3::new(0.0, 0.0, 1.0), rpy.z)
        .multiply(q(Vector3::new(0.0, 1.0, 0.0), rpy.y))
        .multiply(q(Vector3::new(1.0, 0.0, 0.0), rpy.x))
        .normalize();
    Ok(Pose::new(position, rotation))
}

/// A URDF `<material>` with a `<texture filename>`, as a material of that
/// name with its texture. Whether it had one.
fn textured_material(
    m: &Element,
    name: &str,
    assets: &dyn AssetResolver,
    model: &mut RobotModel,
) -> Result<bool, RobotLoadError> {
    let Some(file) = m
        .find_child("texture")
        .and_then(|t| t.attributes.get("filename"))
    else {
        return Ok(false);
    };
    let Some(texture) = super::visual::image_texture(name, file, assets, model) else {
        return Ok(false);
    };
    model.textures.retain(|t| t.name != name);
    model.textures.push(texture);
    model.materials.retain(|t| t.name != name);
    model.materials.push(RobotMaterial {
        name: name.to_string(),
        rgba: material_rgba(m)?.unwrap_or([1.0; 4]),
        texture: Some(name.to_string()),
        ..Default::default()
    });
    Ok(true)
}

fn material_rgba(m: &Element) -> Result<Option<[f32; 4]>, RobotLoadError> {
    match m.find_child("color").and_then(|c| c.attributes.get("rgba")) {
        Some(s) => Ok(Some(linear_rgba(&floats(s)?))),
        None => Ok(None),
    }
}

fn link_body(
    link: &Element,
    materials: &HashMap<String, [f32; 4]>,
    assets: &dyn AssetResolver,
    model: &mut RobotModel,
) -> Result<RobotBody, RobotLoadError> {
    let name = link.attributes.get("name").cloned().unwrap_or_default();
    let mut body = RobotBody {
        name: name.clone(),
        ..Default::default()
    };

    if let Some(i) = link.find_child("inertial") {
        let pose = origin(i)?;
        let mass = i
            .find_child("mass")
            .and_then(|m| m.attributes.get("value"))
            .map(|v| floats(v).map(|f| f.first().copied().unwrap_or(0.0)))
            .transpose()?
            .unwrap_or(0.0);
        let mut t = [0.0f32; 6];
        if let Some(e) = i.find_child("inertia") {
            for (k, key) in ["ixx", "iyy", "izz", "ixy", "ixz", "iyz"]
                .iter()
                .enumerate()
            {
                if let Some(v) = e.attributes.get(*key) {
                    t[k] = floats(v)?.first().copied().unwrap_or(0.0);
                }
            }
        }
        // The tensor is given in the inertial frame; bring it to the link's.
        body.inertial = Some(Inertial {
            mass,
            center: pose.position,
            inertia: Inertial::rotate_tensor(t, pose.rotation),
        });
    }

    for (tag, usage) in [
        (
            "visual",
            GeomUse {
                collision: false,
                visual: true,
            },
        ),
        (
            "collision",
            GeomUse {
                collision: true,
                visual: false,
            },
        ),
    ] {
        for (k, g) in link.find_children(tag).into_iter().enumerate() {
            let Some(geometry) = g.find_child("geometry") else {
                continue;
            };
            let Some(shape) = urdf_shape(geometry, assets, model, &name)? else {
                continue;
            };
            let rgba = match g.find_child("material") {
                Some(m) => match material_rgba(m)? {
                    Some(c) => Some(c),
                    None => m
                        .attributes
                        .get("name")
                        .and_then(|n| materials.get(n))
                        .copied(),
                },
                None => None,
            };
            // A texture: the visual's own material's, or the named one's.
            let material = match g.find_child("material") {
                Some(m) => {
                    let own = format!("{name}_{tag}{k}_material");
                    if textured_material(m, &own, assets, model)? {
                        Some(own)
                    } else {
                        m.attributes
                            .get("name")
                            .filter(|n| model.material(n).is_some())
                            .cloned()
                    }
                }
                None => None,
            };
            body.geoms.push(RobotGeom {
                contact: GeomContact::default(),
                fluid: None,
                surfacevel: [0.0; 6],
                material,
                name: g
                    .attributes
                    .get("name")
                    .cloned()
                    .unwrap_or_else(|| format!("{name}_{tag}{k}")),
                shape,
                pose: origin(g)?,
                usage,
                rgba,
                friction: None,
                density: None,
                mass: None,
                fromto: None,
                exact: None,
                numbers: Default::default(),
                fit: None,
                shell_inertia: false,
                counts_for_mass: true,
                mesh: None,
                sdf: false,
                sdf_plugin: None,
            });
        }
    }
    Ok(body)
}

fn urdf_shape(
    geometry: &Element,
    assets: &dyn AssetResolver,
    model: &mut RobotModel,
    link: &str,
) -> Result<Option<GeomShape>, RobotLoadError> {
    let num = |e: &Element, a: &str| -> Result<f32, RobotLoadError> {
        let s = e.attributes.get(a).ok_or_else(|| {
            RobotLoadError::Invalid(format!("link {link:?}: <{}> has no {a}", e.name))
        })?;
        Ok(floats(s)?.first().copied().unwrap_or(0.0))
    };
    let Some(e) = geometry.children.first() else {
        return Ok(None);
    };
    Ok(Some(match e.name.as_str() {
        "box" => {
            let size = vec3(
                e.attributes
                    .get("size")
                    .map(String::as_str)
                    .unwrap_or("0 0 0"),
            )?;
            GeomShape::Box {
                half_extents: size * 0.5,
            }
        }
        "cylinder" => GeomShape::Cylinder {
            radius: num(e, "radius")?,
            half_length: num(e, "length")? * 0.5,
        },
        "capsule" => GeomShape::Capsule {
            radius: num(e, "radius")?,
            half_length: num(e, "length")? * 0.5,
        },
        "sphere" => GeomShape::Sphere {
            radius: num(e, "radius")?,
        },
        "mesh" => {
            let file = e.attributes.get("filename").cloned().unwrap_or_default();
            let scale = match e.attributes.get("scale") {
                Some(s) => vec3(s)?,
                None => Vector3::ONE,
            };
            let Some(bytes) = assets.resolve(&file) else {
                model.warn_once(format!("URDF: mesh {file:?} could not be read; left out"));
                return Ok(None);
            };
            let g = mesh_from_bytes(&file, &bytes)?;
            GeomShape::Mesh {
                geometry: Arc::new(scaled(g, scale)),
            }
        }
        other => {
            model.warn_once(format!(
                "URDF: geometry <{other}> is not supported; left out"
            ));
            return Ok(None);
        }
    }))
}

fn apply_joint(
    j: &Element,
    body: &mut RobotBody,
    model: &mut RobotModel,
) -> Result<(), RobotLoadError> {
    let name = j.attributes.get("name").cloned().unwrap_or_default();
    let ty = j
        .attributes
        .get("type")
        .map(String::as_str)
        .unwrap_or("fixed");
    // The joint frame is the child link's frame.
    body.pose = origin(j)?;
    let kind = match ty {
        "fixed" => return Ok(()),
        "revolute" | "continuous" => RobotJointKind::Hinge,
        "prismatic" => RobotJointKind::Slide,
        "floating" => RobotJointKind::Free,
        "planar" => RobotJointKind::Planar,
        other => {
            return Err(RobotLoadError::Invalid(format!(
                "joint {name:?}: unknown type {other:?}"
            )));
        }
    };
    let mut joint = RobotJoint::new(name.clone(), kind);
    if let Some(a) = j.find_child("axis").and_then(|a| a.attributes.get("xyz")) {
        let axis = vec3(a)?;
        if axis.length() > 0.0 {
            joint.axis = axis.normalize();
        }
    } else {
        joint.axis = Vector3::new(1.0, 0.0, 0.0);
    }
    if ty != "continuous"
        && let Some(l) = j.find_child("limit")
    {
        let get = |k: &str| {
            l.attributes
                .get(k)
                .and_then(|v| floats(v).ok()?.first().copied())
        };
        if let (Some(lo), Some(hi)) = (get("lower"), get("upper"))
            && lo < hi
        {
            joint.range = Some((lo, hi));
        }
    }
    if let Some(d) = j.find_child("dynamics") {
        let get = |k: &str| {
            d.attributes
                .get(k)
                .and_then(|v| floats(v).ok()?.first().copied())
        };
        joint.damping = get("damping").unwrap_or(0.0);
        joint.friction = get("friction").unwrap_or(0.0);
    }
    if j.find_child("mimic").is_some() {
        model.warn_once("URDF: <mimic> is not modelled; mimic joints move freely".into());
    }
    body.joints.push(joint);
    Ok(())
}
