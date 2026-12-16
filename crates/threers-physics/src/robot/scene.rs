//! What a robot looks like beyond its shapes: materials with their
//! textures, laid on as MuJoCo lays them; its lights; the sky behind it; the
//! headlight that rides with the viewer; and its cameras, which follow the
//! model as MuJoCo's `mode`s say.

use super::SpawnedRobot;
use crate::world::World;
use std::collections::HashMap;
use std::sync::Arc;
use threers::cameras::{OrthographicCamera, PerspectiveCamera};
use threers::core::{BufferAttribute, BufferGeometry, Mesh, Object3D, ObjectArena, ObjectId};
use threers::lights::{AmbientLight, DirectionalLight, Light, PointLight, SpotLight};
use threers::loaders::robot::{
    CamLightMode, GeomShape, LightKind, Pose, RobotCamera, RobotGeom, RobotLight, RobotMaterial,
    RobotModel, RobotTexture, TextureKind,
};
use threers::materials::{BasicMaterial, Material, StandardMaterial};
use threers::math::{Color, Quaternion, Vector3};
use threers::textures::{Texture, TextureFormat, TextureWrap};

/// A camera as spawned: its model description, and — for the tracking
/// modes — where it stood and how it was turned at the model's pose.
#[derive(Debug, Clone)]
pub(super) struct CameraRig {
    pub(super) spec: RobotCamera,
    offset0: Vector3,
    rotation0: Quaternion,
}

/// A light that moves other than with its body, and the node it lights from.
#[derive(Debug, Clone)]
pub(super) struct LightRig {
    spec: RobotLight,
    node: ObjectId,
    offset0: Vector3,
    direction0: Vector3,
}

/// Textures turned into this renderer's, made once each.
#[derive(Default)]
pub(super) struct Looks {
    flat: HashMap<String, Arc<Texture>>,
    atlases: HashMap<String, Arc<Texture>>,
}

fn rgba_texture(width: u32, height: u32, rgba: Vec<u8>, wrap: TextureWrap) -> Texture {
    let mut t = Texture::new(width, height, TextureFormat::Rgba8UnormSrgb, rgba);
    t.wrap_s = wrap;
    t.wrap_t = wrap;
    t
}

impl Looks {
    /// A 2D texture, repeating.
    fn flat(&mut self, t: &RobotTexture) -> Arc<Texture> {
        self.flat
            .entry(t.name.clone())
            .or_insert_with(|| {
                Arc::new(rgba_texture(
                    t.width,
                    t.height,
                    t.faces[0].clone(),
                    TextureWrap::Repeat,
                ))
            })
            .clone()
    }

    /// A cube texture's six faces side by side, three across and two down:
    /// right, left, up on top; down, front, back below.
    fn atlas(&mut self, t: &RobotTexture) -> Arc<Texture> {
        self.atlases
            .entry(t.name.clone())
            .or_insert_with(|| {
                let (w, h) = (t.width as usize, t.height as usize);
                let mut rgba = vec![0u8; 6 * w * h * 4];
                for (f, face) in t.faces.iter().enumerate().take(6) {
                    let (cx, cy) = (f % 3, f / 3);
                    for r in 0..h {
                        let to = ((cy * h + r) * 3 * w + cx * w) * 4;
                        rgba[to..to + w * 4].copy_from_slice(&face[r * w * 4..(r + 1) * w * 4]);
                    }
                }
                Arc::new(rgba_texture(
                    3 * t.width,
                    2 * t.height,
                    rgba,
                    TextureWrap::ClampToEdge,
                ))
            })
            .clone()
    }
}

/// The half-sizes MuJoCo scales its unit primitives by, in the geom's frame
/// — what a 2D texture's repeat is measured against.
fn unit_scale(shape: &GeomShape) -> Vector3 {
    match shape {
        GeomShape::Sphere { radius } => Vector3::new(*radius, *radius, *radius),
        GeomShape::Capsule {
            radius,
            half_length,
        }
        | GeomShape::Cylinder {
            radius,
            half_length,
        } => Vector3::new(*radius, *radius, *half_length),
        GeomShape::Box { half_extents } => *half_extents,
        GeomShape::Ellipsoid { radii } => *radii,
        GeomShape::Plane { half_size: (x, y) } => Vector3::new(
            if *x > 0.0 { *x } else { PLANE_HALF },
            if *y > 0.0 { *y } else { PLANE_HALF },
            1.0,
        ),
        GeomShape::Mesh { .. } => Vector3::ONE,
        GeomShape::HeightField { field } => {
            Vector3::new(field.size[0], field.size[1], field.size[2])
        }
    }
}

/// Half the side an infinite plane is drawn with.
pub(super) const PLANE_HALF: f32 = 20.0;

/// GL's cube-map face for direction `d`, and where on it `p` falls, `(s,
/// t)` in 0..1 with `t` down the image.
fn cube_face(d: Vector3) -> usize {
    let (ax, ay, az) = (d.x.abs(), d.y.abs(), d.z.abs());
    if ax >= ay && ax >= az {
        if d.x >= 0.0 {
            0
        } else {
            1
        }
    } else if ay >= az {
        if d.y >= 0.0 {
            2
        } else {
            3
        }
    } else if d.z >= 0.0 {
        4
    } else {
        5
    }
}

fn cube_coords(face: usize, p: Vector3) -> (f32, f32) {
    let (sc, tc, ma) = match face {
        0 => (-p.z, -p.y, p.x),
        1 => (p.z, -p.y, -p.x),
        2 => (p.x, p.z, p.y),
        3 => (p.x, -p.z, -p.y),
        4 => (p.x, -p.y, p.z),
        _ => (-p.x, -p.y, -p.z),
    };
    let ma = ma.max(1e-6);
    (
        ((sc / ma + 1.0) / 2.0).clamp(0.0, 1.0),
        ((tc / ma + 1.0) / 2.0).clamp(0.0, 1.0),
    )
}

/// `geometry` with texture coordinates as MuJoCo's renderer makes them, in
/// the geom's frame (`to_geom` takes a vertex there): for a 2D texture, its
/// planar projection — `texrepeat` across the primitive, or per two metres
/// with `texuniform`; for a cube, each triangle on the face its centre
/// points to, in an atlas of the six.
fn textured(
    geometry: &BufferGeometry,
    to_geom: &dyn Fn(Vector3) -> Vector3,
    g: &RobotGeom,
    mat: &RobotMaterial,
    kind: TextureKind,
    face_size: (u32, u32),
) -> BufferGeometry {
    let unit = unit_scale(&g.shape);
    let scale = |p: Vector3| {
        if mat.texuniform {
            p
        } else {
            Vector3::new(p.x / unit.x, p.y / unit.y, p.z / unit.z)
        }
    };
    if kind == TextureKind::TwoD {
        // Meshes keep their own coordinates.
        if matches!(g.shape, GeomShape::Mesh { .. }) && geometry.get_attribute("uv").is_some() {
            return geometry.clone();
        }
        let mut out = geometry.clone();
        let uv: Vec<f32> = geometry
            .positions()
            .into_iter()
            .flatten()
            .flat_map(|v| {
                let p = scale(to_geom(v));
                let s = 0.5 * mat.texrepeat[0] * p.x - 0.5;
                let t = -0.5 * mat.texrepeat[1] * p.y - 0.5;
                [s, 1.0 - t]
            })
            .collect();
        out.set_attribute("uv", BufferAttribute::new(uv, 2));
        return out;
    }
    let mut out = geometry.to_non_indexed();
    let points: Vec<Vector3> = out
        .positions()
        .into_iter()
        .flatten()
        .map(|v| scale(to_geom(v)))
        .collect();
    let (w, h) = (face_size.0.max(1) as f32, face_size.1.max(1) as f32);
    let mut uv = Vec::with_capacity(points.len() * 2);
    for tri in points.chunks(3) {
        let centre = tri.iter().fold(Vector3::ZERO, |a, &p| a + p) * (1.0 / tri.len() as f32);
        let face = cube_face(centre);
        let (col, row) = ((face % 3) as f32, (face / 3) as f32);
        for &p in tri {
            let (s, t) = cube_coords(face, p);
            // Half a texel in from the cell's edges, so it never reads its
            // neighbour's.
            let (s, t) = ((0.5 + s * (w - 1.0)) / w, (0.5 + t * (h - 1.0)) / h);
            uv.extend([(col + s) / 3.0, 1.0 - (row + t) / 2.0]);
        }
    }
    out.set_attribute("uv", BufferAttribute::new(uv, 2));
    out
}

/// A geom's material: its colour, and its model material's texture and
/// shine. `geometry` comes back with the coordinates the texture needs.
pub(super) fn dress(
    g: &RobotGeom,
    geometry: Arc<BufferGeometry>,
    to_geom: &dyn Fn(Vector3) -> Vector3,
    model: &RobotModel,
    looks: &mut Looks,
) -> (Arc<BufferGeometry>, Material) {
    let mat = g.material.as_deref().and_then(|m| model.material(m));
    let rgba = g
        .rgba
        .or(mat.map(|m| m.rgba))
        .unwrap_or([0.5, 0.5, 0.5, 1.0]);
    let color = Color {
        r: rgba[0],
        g: rgba[1],
        b: rgba[2],
    };
    let mut m = StandardMaterial::new(color);
    if rgba[3] < 1.0 {
        m.opacity = rgba[3];
        m.transparent = Some(true);
    }
    let mut geometry = geometry;
    if let Some(mat) = mat {
        m.emissive = Color {
            r: color.r * mat.emission,
            g: color.g * mat.emission,
            b: color.b * mat.emission,
        };
        // MuJoCo's Phong shininess as a roughness, unless it gives one.
        m.roughness = mat
            .roughness
            .unwrap_or(1.0 - mat.shininess.clamp(0.0, 1.0) * 0.9);
        m.metalness = mat.metallic.unwrap_or(0.0);
        if let Some(t) = mat.texture.as_deref().and_then(|t| model.texture(t)) {
            let kind = if t.kind == TextureKind::TwoD {
                TextureKind::TwoD
            } else {
                TextureKind::Cube
            };
            let map = if kind == TextureKind::TwoD {
                let mut tex = (*looks.flat(t)).clone();
                if matches!(g.shape, GeomShape::Mesh { .. }) {
                    tex.repeat.x = mat.texrepeat[0];
                    tex.repeat.y = mat.texrepeat[1];
                }
                Arc::new(tex)
            } else {
                looks.atlas(t)
            };
            geometry = Arc::new(textured(
                &geometry,
                to_geom,
                g,
                mat,
                kind,
                (t.width, t.height),
            ));
            m.map = Some(map);
        }
    }
    (geometry, Material::Standard(m))
}

/// The rotation whose columns are `x`, `y`, `z` (orthonormal, right-handed).
pub(super) fn from_axes(x: Vector3, y: Vector3, z: Vector3) -> Quaternion {
    let (m00, m11, m22) = (x.x, y.y, z.z);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = 0.5 / (trace + 1.0).sqrt();
        Quaternion {
            w: 0.25 / s,
            x: (y.z - z.y) * s,
            y: (z.x - x.z) * s,
            z: (x.y - y.x) * s,
        }
    } else if m00 > m11 && m00 > m22 {
        let s = 2.0 * (1.0 + m00 - m11 - m22).sqrt();
        Quaternion {
            w: (y.z - z.y) / s,
            x: 0.25 * s,
            y: (y.x + x.y) / s,
            z: (z.x + x.z) / s,
        }
    } else if m11 > m22 {
        let s = 2.0 * (1.0 + m11 - m00 - m22).sqrt();
        Quaternion {
            w: (z.x - x.z) / s,
            x: (y.x + x.y) / s,
            y: 0.25 * s,
            z: (z.y + y.z) / s,
        }
    } else {
        let s = 2.0 * (1.0 + m22 - m00 - m11).sqrt();
        Quaternion {
            w: (x.y - y.x) / s,
            x: (z.x + x.z) / s,
            y: (z.y + y.z) / s,
            z: 0.25 * s,
        }
    };
    q.normalize()
}

/// The sky: six inward faces `distance` out, each a face of the cube
/// texture placed where GL's cube map would show it. The model's skybox
/// lookup — MuJoCo turns it a quarter about X so its up face is the model's
/// +Z — lands on this world's axes exactly, as this world is the model's
/// turned the same way.
fn skybox(t: &RobotTexture, distance: f32, arena: &mut ObjectArena, parent: ObjectId) -> ObjectId {
    let mut group = Object3D::group();
    group.name = "skybox".into();
    let group = arena.insert(group);
    arena.add_child(parent, group);
    // Each face's centre direction, and the directions its image's +s and
    // −t (its right and up) run.
    let faces: [(Vector3, Vector3, Vector3); 6] = [
        (
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        ),
        (
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
        (
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ),
    ];
    for (f, (centre, right, up)) in faces.into_iter().enumerate() {
        let Some(pixels) = t.faces.get(f) else {
            continue;
        };
        let geometry = threers::geometries::PlaneGeometry::new(2.0 * distance, 2.0 * distance);
        let mut m = BasicMaterial::new(Color::WHITE);
        m.map = Some(Arc::new(rgba_texture(
            t.width,
            t.height,
            pixels.clone(),
            TextureWrap::ClampToEdge,
        )));
        // Seen from inside, its back: the plane's normal points out.
        m.side = 2;
        let mut face = Object3D::mesh(Mesh::new(geometry, Material::Basic(m)));
        face.name = format!("skybox_face{f}");
        face.position = centre * distance;
        face.quaternion = from_axes(right, up, right.cross(up));
        face.cast_shadow = false;
        face.receive_shadow = false;
        // Behind everything else.
        face.render_order = i32::MIN;
        let id = arena.insert(face);
        arena.add_child(group, id);
    }
    group
}

/// A light's colour and strength from MuJoCo's fixed-function `diffuse`
/// (or its physical intensity, when given): the brightest channel is the
/// strength, times π, as three.js's physical lights need for the same
/// brightness a legacy GL light gives.
fn colour_and_strength(rgb: [f32; 3]) -> (Color, f32) {
    let peak = rgb.iter().copied().fold(0.0f32, f32::max);
    if peak <= 0.0 {
        return (Color::WHITE, 0.0);
    }
    (
        Color {
            r: rgb[0] / peak,
            g: rgb[1] / peak,
            b: rgb[2] / peak,
        },
        std::f32::consts::PI * peak,
    )
}

/// A model light as this renderer's, shining along `direction` in its
/// node's frame.
fn light(spec: &RobotLight, direction: Vector3) -> Light {
    let (color, mut intensity) = colour_and_strength(spec.diffuse);
    let physical = spec.intensity > 0.0;
    if physical {
        intensity = spec.intensity;
    }
    // MuJoCo's attenuation 1 0 0 is no falloff with distance.
    let [a0, a1, a2] = spec.attenuation;
    let falls = physical || a1 > 0.0 || a2 > 0.0;
    let (decay, distance) = if falls {
        (2.0, if physical { spec.range } else { 0.0 })
    } else {
        (0.0, 0.0)
    };
    if falls && !physical {
        intensity /= (a0 + a1 + a2).max(1e-6);
    }
    match spec.kind {
        LightKind::Directional => {
            let mut l = DirectionalLight::new(color, intensity);
            l.direction = direction;
            l.cast_shadow = spec.cast_shadow;
            l.into()
        }
        LightKind::Point => {
            let mut l = PointLight::new(color, intensity);
            l.decay = decay;
            l.distance = distance;
            l.cast_shadow = spec.cast_shadow;
            l.into()
        }
        LightKind::Spot => {
            let mut l = SpotLight::new(color, intensity);
            l.direction = direction;
            l.decay = decay;
            l.distance = distance;
            l.angle = spec
                .cutoff
                .to_radians()
                .clamp(1e-3, std::f32::consts::FRAC_PI_2);
            // GL's cosᵉ falloff: soft from where it is down to half.
            let half = 0.5f32.powf(1.0 / spec.exponent.max(1e-3)).acos();
            l.penumbra = (1.0 - half / l.angle).clamp(0.0, 1.0);
            l.cast_shadow = spec.cast_shadow;
            l.into()
        }
    }
}

impl SpawnedRobot {
    /// Model body `body`'s frame in the world.
    fn body_frame(&self, world: &World, body: usize) -> Option<Pose> {
        let (id, local) = self.frames.model_body(body)?;
        let b = world.body(id)?;
        Some(Pose::new(b.translation(), b.rotation()).compose(&local))
    }

    /// The centre of mass of model body `body`'s subtree, in the world.
    fn subtree_com_of(&self, world: &World, body: usize) -> Option<Vector3> {
        self.frames.subtree_com(world, self.body_names.get(body)?)
    }

    /// The model's up (its +Z) in the world.
    fn up(&self) -> Vector3 {
        self.frames
            .base()
            .transform_vector(Vector3::new(0.0, 0.0, 1.0))
    }

    /// Add the lights, skybox and headlight to the scene, and get the
    /// cameras ready, once the bodies stand at the model's pose.
    pub(super) fn dress_scene(
        &mut self,
        model: &RobotModel,
        world: &World,
        scene: Option<(&mut ObjectArena, ObjectId)>,
    ) {
        self.body_names = model.bodies.iter().map(|b| b.name.clone()).collect();
        for c in &model.cameras {
            let Some(frame) = self.body_frame(world, c.body) else {
                continue;
            };
            let at = frame.compose(&c.pose);
            let anchor = match c.mode {
                CamLightMode::TrackCom => {
                    self.subtree_com_of(world, c.body).unwrap_or(frame.position)
                }
                _ => frame.position,
            };
            self.cameras.push(CameraRig {
                spec: c.clone(),
                offset0: at.position - anchor,
                rotation0: at.rotation,
            });
        }
        let Some((arena, parent)) = scene else { return };
        let mut ambient = [0.0f32; 3];
        for l in &model.lights {
            if l.active {
                for k in 0..3 {
                    ambient[k] += l.ambient[k];
                }
            }
            let Some(frame) = self.body_frame(world, l.body) else {
                continue;
            };
            let mut node = match l.mode {
                CamLightMode::Fixed => {
                    // On its body's node, which follows the body.
                    let Some(c) = self.frames.carrier_of(l.body) else {
                        continue;
                    };
                    let Some(&body_node) = self.nodes.get(&model.bodies[c].name) else {
                        continue;
                    };
                    let Some((_, local)) = self.frames.model_body(l.body) else {
                        continue;
                    };
                    let mut n =
                        Object3D::light(light(l, l.direction.apply_quaternion(local.rotation)));
                    n.position = local.transform_point(l.position);
                    let id = arena.insert(n);
                    arena.add_child(body_node, id);
                    self.light_nodes.insert(l.name.clone(), id);
                    if !l.active
                        && let Some(n) = arena.get_mut(id)
                    {
                        n.visible = false;
                    }
                    continue;
                }
                _ => Object3D::light(light(l, l.direction.apply_quaternion(frame.rotation))),
            };
            let position = frame.transform_point(l.position);
            node.position = position;
            node.name = l.name.clone();
            node.visible = l.active;
            let id = arena.insert(node);
            arena.add_child(parent, id);
            self.light_nodes.insert(l.name.clone(), id);
            let anchor = match l.mode {
                CamLightMode::TrackCom => {
                    self.subtree_com_of(world, l.body).unwrap_or(frame.position)
                }
                _ => frame.position,
            };
            self.tracked_lights.push(LightRig {
                spec: l.clone(),
                node: id,
                offset0: position - anchor,
                direction0: l.direction.apply_quaternion(frame.rotation),
            });
        }
        for (name, &id) in &self.light_nodes {
            if let Some(n) = arena.get_mut(id) {
                n.name = name.clone();
            }
        }
        let h = model.headlight;
        if h.active {
            for k in 0..3 {
                ambient[k] += h.ambient[k];
            }
            let (color, intensity) = colour_and_strength(h.diffuse);
            let mut l = DirectionalLight::new(color, intensity);
            l.direction = Vector3::new(0.0, 0.0, -1.0);
            let mut node = Object3D::light(l);
            node.name = "headlight".into();
            let id = arena.insert(node);
            arena.add_child(parent, id);
            self.headlight = Some(id);
        }
        let (color, intensity) = colour_and_strength(ambient);
        if intensity > 0.0 {
            let mut node = Object3D::light(AmbientLight::new(color, intensity));
            node.name = "ambient".into();
            let id = arena.insert(node);
            arena.add_child(parent, id);
        }
        if let Some(t) = model.skybox.as_deref().and_then(|s| model.texture(s))
            && t.faces.len() == 6
        {
            self.skybox = Some(skybox(t, SKY_DISTANCE, arena, parent));
        }
    }

    /// Move the lights that track bodies or look at them, as MuJoCo's
    /// `mode`s say. Lights fixed to a body move with its node already.
    pub fn sync_scene(&self, world: &World, arena: &mut ObjectArena) {
        self.sync_flexes(world, arena);
        for rig in &self.tracked_lights {
            let Some(frame) = self.body_frame(world, rig.spec.body) else {
                continue;
            };
            let (position, direction) = match &rig.spec.mode {
                CamLightMode::Track => (frame.position + rig.offset0, rig.direction0),
                CamLightMode::TrackCom => {
                    let com = self
                        .subtree_com_of(world, rig.spec.body)
                        .unwrap_or(frame.position);
                    (com + rig.offset0, rig.direction0)
                }
                CamLightMode::TargetBody(t) | CamLightMode::TargetBodyCom(t) => {
                    let position = frame.transform_point(rig.spec.position);
                    let target = self.frames.body_index(t).and_then(|k| match rig.spec.mode {
                        CamLightMode::TargetBody(_) => {
                            self.body_frame(world, k).map(|f| f.position)
                        }
                        _ => self.subtree_com_of(world, k),
                    });
                    let direction = match target {
                        Some(p) if (p - position).length() > 0.0 => (p - position).normalize(),
                        _ => rig.spec.direction.apply_quaternion(frame.rotation),
                    };
                    (position, direction)
                }
                CamLightMode::Fixed => continue,
            };
            let Some(node) = arena.get_mut(rig.node) else {
                continue;
            };
            node.position = position;
            if let threers::core::ObjectKind::Light(l) = &mut node.kind {
                match l {
                    Light::Directional(d) => d.direction = direction,
                    Light::Spot(s) => s.direction = direction,
                    _ => {}
                }
            }
        }
    }

    /// Put the headlight with the viewer, shining where it looks, and centre
    /// the sky on it (so it shows no parallax), as MuJoCo does each frame.
    pub fn follow_viewer(&self, arena: &mut ObjectArena, camera: &PerspectiveCamera) {
        if let Some(n) = self.skybox.and_then(|id| arena.get_mut(id)) {
            n.position = camera.position;
        }
        if let Some(n) = self.headlight.and_then(|id| arena.get_mut(id)) {
            n.position = camera.position;
            let along = camera.target - camera.position;
            if let threers::core::ObjectKind::Light(Light::Directional(d)) = &mut n.kind
                && along.length() > 0.0
            {
                d.direction = along.normalize();
            }
        }
    }

    /// The model's cameras, by name, in file order.
    pub fn camera_names(&self) -> impl Iterator<Item = &str> {
        self.cameras.iter().map(|c| c.spec.name.as_str())
    }

    pub(super) fn has_camera(&self, name: &str) -> bool {
        self.cameras.iter().any(|c| c.spec.name == name)
    }

    /// A model camera's pose in the world, following its `mode` as MuJoCo's
    /// `mj_camlight` does: it looks along its −Z with +Y up.
    pub fn camera_pose(&self, world: &World, name: &str) -> Option<Pose> {
        let rig = self.cameras.iter().find(|c| c.spec.name == name)?;
        let frame = self.body_frame(world, rig.spec.body)?;
        let fixed = frame.compose(&rig.spec.pose);
        Some(match &rig.spec.mode {
            CamLightMode::Fixed => fixed,
            CamLightMode::Track => Pose::new(frame.position + rig.offset0, rig.rotation0),
            CamLightMode::TrackCom => {
                let com = self
                    .subtree_com_of(world, rig.spec.body)
                    .unwrap_or(frame.position);
                Pose::new(com + rig.offset0, rig.rotation0)
            }
            CamLightMode::TargetBody(t) | CamLightMode::TargetBodyCom(t) => {
                let Some(k) = self.frames.body_index(t) else {
                    return Some(fixed);
                };
                let target = match rig.spec.mode {
                    CamLightMode::TargetBody(_) => self.body_frame(world, k)?.position,
                    _ => self.subtree_com_of(world, k)?,
                };
                // z away from the target; x level with the model's up.
                let z = fixed.position - target;
                if z.length() <= 0.0 {
                    return Some(fixed);
                }
                let z = z.normalize();
                let x = self.up().cross(z);
                if x.length() <= 1e-6 {
                    return Some(fixed);
                }
                let x = x.normalize();
                let y = z.cross(x).normalize();
                Pose::new(fixed.position, from_axes(x, y, z))
            }
        })
    }

    /// A model camera as a perspective camera, posed now: its field of view
    /// from `fovy` (or its lens), its aspect from its resolution. `None` for
    /// an orthographic one.
    pub fn perspective_camera(&self, world: &World, name: &str) -> Option<PerspectiveCamera> {
        let rig = self.cameras.iter().find(|c| c.spec.name == name)?;
        if rig.spec.orthographic {
            return None;
        }
        let pose = self.camera_pose(world, name)?;
        let [w, h] = rig.spec.resolution;
        let mut cam = PerspectiveCamera::new(
            rig.spec.fovy_degrees(),
            w as f32 / h.max(1) as f32,
            0.01,
            1000.0,
        );
        place(&mut cam.position, &mut cam.target, &mut cam.up, &pose);
        Some(cam)
    }

    /// A model camera with `projection="orthographic"`, posed now: `fovy`
    /// is the height it sees.
    pub fn orthographic_camera(&self, world: &World, name: &str) -> Option<OrthographicCamera> {
        let rig = self.cameras.iter().find(|c| c.spec.name == name)?;
        if !rig.spec.orthographic {
            return None;
        }
        let pose = self.camera_pose(world, name)?;
        let [w, h] = rig.spec.resolution;
        let top = rig.spec.fovy / 2.0;
        let right = top * w as f32 / h.max(1) as f32;
        let mut cam = OrthographicCamera::new(-right, right, top, -top, 0.01, 1000.0);
        place(&mut cam.position, &mut cam.target, &mut cam.up, &pose);
        Some(cam)
    }

    /// Where a world point appears in a model camera's image, in pixels from
    /// its top-left corner — MuJoCo's `camprojection`.
    pub(super) fn camera_projection(
        &self,
        world: &World,
        name: &str,
        point: Vector3,
    ) -> Option<[f32; 2]> {
        let rig = self.cameras.iter().find(|c| c.spec.name == name)?;
        let pose = self.camera_pose(world, name)?;
        let p = (point - pose.position).apply_quaternion(pose.rotation.conjugate());
        let z = if p.z.abs() < 1e-15 {
            if p.z < 0.0 {
                -1e-15
            } else {
                1e-15
            }
        } else {
            p.z
        };
        let (fx, fy) = rig.spec.focal_pixels();
        let [w, h] = rig.spec.resolution;
        Some([
            -fx * (p.x / z) + 0.5 * w as f32,
            fy * (p.y / z) + 0.5 * h as f32,
        ])
    }
}

/// How far out the sky is drawn: inside the cameras' far plane.
const SKY_DISTANCE: f32 = 500.0;

fn place(position: &mut Vector3, target: &mut Vector3, up: &mut Vector3, pose: &Pose) {
    *position = pose.position;
    *target = pose.position + Vector3::new(0.0, 0.0, -1.0).apply_quaternion(pose.rotation);
    *up = Vector3::new(0.0, 1.0, 0.0).apply_quaternion(pose.rotation);
}

#[cfg(test)]
mod tests {
    use super::super::{spawn_robot, RobotOptions};
    use super::*;
    use threers::core::ObjectKind;
    use threers::loaders::robot::{parse_mjcf, NoAssets};
    use threers::Scene;

    fn build(doc: &str) -> (World, Scene, SpawnedRobot) {
        let model = parse_mjcf(doc, &NoAssets).unwrap();
        let mut world = World::new();
        world.gravity = Vector3::ZERO;
        let mut scene = Scene::new();
        let root = scene.root;
        let robot = spawn_robot(
            &model,
            &mut world,
            Some((&mut scene.arena, root)),
            &RobotOptions::default(),
        );
        assert!(
            !robot.warnings.iter().any(|w| w.contains("left out")),
            "{:?}",
            robot.warnings
        );
        (world, scene, robot)
    }

    fn light_of(scene: &Scene, id: ObjectId) -> Light {
        match &scene.arena.get(id).unwrap().kind {
            ObjectKind::Light(l) => l.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// MuJoCo's `camprojection`, worked by hand: a camera 2 m above the
    /// origin looking down, 100 × 80 pixels with a 90° field, so 40 pixels
    /// per unit of slope; a site at (0.5, 0.25) is 10 right and 5 up of
    /// centre — up is fewer pixels.
    #[test]
    fn camera_projection_by_hand() {
        let (world, _, mut robot) = build(
            r#"<mujoco><worldbody><camera name="cam" pos="0 0 2" fovy="90" resolution="100 80"/>
              <site name="s" pos=".5 .25 0"/></worldbody>
              <sensor><camprojection name="px" site="s" camera="cam"/></sensor></mujoco>"#,
        );
        robot.update_sensors(&world);
        let px = robot.sensor("px").unwrap();
        assert!(
            (px[0] - 60.0).abs() < 1e-3 && (px[1] - 35.0).abs() < 1e-3,
            "{px:?}"
        );
        let cam = robot.perspective_camera(&world, "cam").unwrap();
        assert!((cam.fov_degrees() - 90.0).abs() < 1e-4 && (cam.aspect - 1.25).abs() < 1e-6);
        // Down the model's −Z is down this world's −Y.
        assert!((cam.target - cam.position - Vector3::new(0.0, -1.0, 0.0)).length() < 1e-5);
    }

    /// A `targetbody` camera keeps its place and turns to keep its target
    /// in the middle of its image, level with the model's up.
    #[test]
    fn a_target_camera_follows_its_target() {
        let (mut world, _, mut robot) = build(
            r#"<mujoco><worldbody><camera name="watch" pos="0 -3 1" mode="targetbody" target="ball" resolution="64 48"/>
              <body name="ball" pos="0 0 1"><freejoint/><geom size=".1"/><site name="c"/></body></worldbody>
              <sensor><camprojection name="px" site="c" camera="watch"/></sensor></mujoco>"#,
        );
        let ball = robot.bodies["ball"];
        world.body_mut(ball).unwrap().linear_velocity = Vector3::new(1.0, 0.5, 0.0);
        for _ in 0..30 {
            robot.step_fixed(&mut world);
        }
        let px = robot.sensor("px").unwrap();
        assert!(
            (px[0] - 32.0).abs() < 1e-2 && (px[1] - 24.0).abs() < 1e-2,
            "{px:?}"
        );
        let pose = robot.camera_pose(&world, "watch").unwrap();
        let x = Vector3::new(1.0, 0.0, 0.0).apply_quaternion(pose.rotation);
        assert!(
            x.dot(Vector3::new(0.0, 1.0, 0.0)).abs() < 1e-5,
            "level: {x:?}"
        );
        let y = Vector3::new(0.0, 1.0, 0.0).apply_quaternion(pose.rotation);
        assert!(y.y > 0.9, "upright: {y:?}");
        assert!(
            (pose.position - Vector3::new(0.0, 1.0, 3.0)).length() < 1e-5,
            "it stays put"
        );
    }

    /// `track`: the camera keeps its offset from its body and its
    /// orientation as the body spins; `fixed` turns with it.
    #[test]
    fn tracking_and_fixed_cameras() {
        let (mut world, _, robot) = build(
            r#"<mujoco><worldbody><body name="b" pos="0 0 1"><freejoint/><geom size=".1"/>
              <camera name="chase" pos="0 -2 0" mode="track"/><camera name="onboard" pos="0 -2 0"/></body></worldbody></mujoco>"#,
        );
        let b = robot.bodies["b"];
        let (chase0, onboard0) = (
            robot.camera_pose(&world, "chase").unwrap(),
            robot.camera_pose(&world, "onboard").unwrap(),
        );
        {
            let body = world.body_mut(b).unwrap();
            body.linear_velocity = Vector3::new(1.0, 0.0, 0.0);
            body.angular_velocity = Vector3::new(0.0, 2.0, 0.0);
        }
        for _ in 0..30 {
            world.step_fixed();
        }
        let at = world.body(b).unwrap().translation();
        let chase = robot.camera_pose(&world, "chase").unwrap();
        assert!(
            (chase.position - (at + (chase0.position - Vector3::new(0.0, 1.0, 0.0)))).length()
                < 1e-4
        );
        assert!(
            chase.rotation.dot(chase0.rotation).abs() > 1.0 - 1e-6,
            "orientation held"
        );
        let onboard = robot.camera_pose(&world, "onboard").unwrap();
        assert!(
            onboard.rotation.dot(onboard0.rotation).abs() < 0.99,
            "turned with the body"
        );
    }

    /// A light on a body is a node under the body's, shining along its `dir`
    /// as the body turns it; a `targetbody` light turns to its target as
    /// `sync_scene` runs; strengths are MuJoCo's diffuse times π.
    #[test]
    fn lights() {
        let (mut world, mut scene, robot) = build(
            r#"<mujoco><worldbody><light name="aim" pos="2 0 1" mode="targetbody" target="b" diffuse=".5 .25 0"/>
              <light name="off" active="false" directional="true"/>
              <body name="b" pos="0 0 1"><freejoint/><geom size=".1"/><light name="lamp" cutoff="30" attenuation="1 0 1"/></body></worldbody></mujoco>"#,
        );
        let lamp = robot.light_nodes["lamp"];
        let node = scene.arena.get(lamp).unwrap();
        assert_eq!(node.parent, Some(robot.nodes["b"]));
        let Light::Spot(s) = light_of(&scene, lamp) else {
            panic!()
        };
        let world_dir = s
            .direction
            .apply_quaternion(scene.arena.get(robot.nodes["b"]).unwrap().quaternion);
        assert!(
            (world_dir - Vector3::new(0.0, -1.0, 0.0)).length() < 1e-5,
            "down: {world_dir:?}"
        );
        assert!((s.angle - 30f32.to_radians()).abs() < 1e-6 && s.decay == 2.0);
        assert!(
            (s.intensity - 0.7 * std::f32::consts::PI / 2.0).abs() < 1e-5,
            "{}",
            s.intensity
        );
        assert!(!scene.arena.get(robot.light_nodes["off"]).unwrap().visible);

        let b = robot.bodies["b"];
        world.body_mut(b).unwrap().linear_velocity = Vector3::new(0.0, 0.0, 3.0);
        for _ in 0..30 {
            world.step_fixed();
        }
        robot.sync_scene(&world, &mut scene.arena);
        let Light::Spot(aim) = light_of(&scene, robot.light_nodes["aim"]) else {
            panic!()
        };
        let from = scene.arena.get(robot.light_nodes["aim"]).unwrap().position;
        let want = (world.body(b).unwrap().translation() - from).normalize();
        assert!(
            (aim.direction - want).length() < 1e-5,
            "{:?} {want:?}",
            aim.direction
        );
        assert_eq!(aim.decay, 0.0, "MuJoCo's default attenuation: none");
        assert!((aim.intensity - 0.5 * std::f32::consts::PI).abs() < 1e-5);
        assert!(
            (aim.color.g - 0.5).abs() < 1e-6,
            "colour relative to the brightest"
        );

        // The headlight and the ambient light are there by default.
        let head = robot.headlight.unwrap();
        let cam = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
        robot.follow_viewer(&mut scene.arena, &cam);
        let Light::Directional(d) = light_of(&scene, head) else {
            panic!()
        };
        assert!((d.direction - (cam.target - cam.position).normalize()).length() < 1e-5);
    }

    fn uvs(scene: &Scene, id: ObjectId) -> (Vec<Vector3>, Vec<[f32; 2]>) {
        let child = scene.arena.get(id).unwrap().children[0];
        let ObjectKind::Mesh(m) = &scene.arena.get(child).unwrap().kind else {
            panic!()
        };
        let p: Vec<Vector3> = m.geometry.positions().unwrap().collect();
        let uv = m
            .geometry
            .get_attribute("uv")
            .unwrap()
            .array
            .chunks(2)
            .map(|c| [c[0], c[1]])
            .collect();
        (p, uv)
    }

    /// A 2D texture's coordinates on a plane are MuJoCo's projection: with
    /// `texuniform`, `texrepeat / 2` per metre; a cube texture puts each face
    /// of a box on its own cell of the atlas.
    #[test]
    fn texture_coordinates() {
        let (_, scene, robot) = build(
            r#"<mujoco><asset>
                <texture name="grid" type="2d" builtin="checker" width="4" height="4"/>
                <texture name="dice" builtin="flat" mark="cross" width="8" height="48"/>
                <material name="floor" texture="grid" texrepeat="2 2" texuniform="true" shininess=".9"/>
                <material name="cube" texture="dice"/></asset>
              <worldbody><body name="ground"><geom type="plane" size="3 3 .1" material="floor"/></body>
                <body name="box" pos="0 0 1"><freejoint/><geom type="box" size=".1 .2 .3" material="cube"/></body></worldbody></mujoco>"#,
        );
        let (p, uv) = uvs(&scene, robot.nodes["ground"]);
        for (p, uv) in p.iter().zip(&uv) {
            assert!((uv[0] - (p.x - 0.5)).abs() < 1e-5, "{p:?} {uv:?}");
            assert!((uv[1] - (1.0 + p.y + 0.5)).abs() < 1e-5, "{p:?} {uv:?}");
        }
        let child = scene.arena.get(robot.nodes["ground"]).unwrap().children[0];
        let ObjectKind::Mesh(m) = &scene.arena.get(child).unwrap().kind else {
            panic!()
        };
        let Material::Standard(sm) = &*m.material else {
            panic!()
        };
        assert!(sm.map.is_some() && (sm.roughness - 0.19).abs() < 1e-5);
        assert_eq!(
            (sm.color.r, sm.color.g, sm.color.b),
            (1.0, 1.0, 1.0),
            "MuJoCo's white"
        );

        let (p, uv) = uvs(&scene, robot.nodes["box"]);
        let mut right = 0;
        for tri in p.chunks(3).zip(uv.chunks(3)) {
            if tri.0.iter().all(|v| (v.x - 0.1).abs() < 1e-6) {
                right += 1;
                for uv in tri.1 {
                    assert!(
                        uv[0] > 0.0 && uv[0] < 1.0 / 3.0 && uv[1] > 0.5 && uv[1] < 1.0,
                        "{uv:?}"
                    );
                }
            }
            if tri.0.iter().all(|v| (v.z - 0.3).abs() < 1e-6) {
                // Front, +Z: the middle cell below.
                for uv in tri.1 {
                    assert!(
                        uv[0] > 1.0 / 3.0 && uv[0] < 2.0 / 3.0 && uv[1] < 0.5,
                        "{uv:?}"
                    );
                }
            }
            if tri.0.iter().all(|v| (v.z + 0.3).abs() < 1e-6) {
                // Back, −Z: the last cell, bottom right.
                for uv in tri.1 {
                    assert!(uv[0] > 2.0 / 3.0 && uv[1] < 0.5, "{uv:?}");
                }
            }
        }
        assert_eq!(right, 2, "the +X face's two triangles");
    }

    /// The sky: six faces around the origin, its up face overhead.
    #[test]
    fn skybox_faces() {
        let (_, scene, robot) = build(
            r#"<mujoco><asset><texture type="skybox" builtin="gradient" width="8" height="48" rgb1="1 1 1" rgb2="0 0 0"/></asset>
              <worldbody><geom size=".1"/></worldbody></mujoco>"#,
        );
        let sky = scene.arena.get(robot.skybox.unwrap()).unwrap();
        assert_eq!(sky.children.len(), 6);
        let up = scene.arena.get(sky.children[2]).unwrap();
        assert!((up.position - Vector3::new(0.0, SKY_DISTANCE, 0.0)).length() < 1e-3);
        // Its image's right runs along +X: the GL cube map's +Y face.
        assert!(
            (Vector3::new(1.0, 0.0, 0.0).apply_quaternion(up.quaternion)
                - Vector3::new(1.0, 0.0, 0.0))
            .length()
                < 1e-5
        );
    }

    #[test]
    fn cube_faces_as_gl_picks_them() {
        assert_eq!(cube_face(Vector3::new(0.9, 0.1, -0.2)), 0);
        assert_eq!(cube_face(Vector3::new(0.1, -0.9, 0.2)), 3);
        assert_eq!(cube_face(Vector3::new(0.1, 0.2, -0.9)), 5);
        // +X face: s runs toward −Z, t toward −Y.
        assert_eq!(cube_coords(0, Vector3::new(1.0, 1.0, 1.0)), (0.0, 0.0));
        let q = from_axes(
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        assert!(
            (Vector3::new(1.0, 0.0, 0.0).apply_quaternion(q) - Vector3::new(0.0, 0.0, -1.0))
                .length()
                < 1e-6
        );
    }
}
