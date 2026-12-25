//! The robot itself: parsing, creased normals, the explode, the looks, the
//! framing. Nothing here touches a file, a clock or a window; the desktop
//! example and the browser shell both drive it.

use std::collections::HashMap;
use std::sync::Arc;

use threers::loaders::json::{self, Value};
use threers::loaders::{gltf_add_to_scene, GltfLoader, GltfOptions};
use threers::{
    AmbientLight, BufferAttribute, BufferGeometry, Color, DirectionalLight, HemisphereLight,
    Material, Mesh, Object3D, ObjectId, ObjectKind, PerspectiveCamera, Scene, StandardMaterial,
    Vector3,
};

/// Faces meeting at more than this share no normal.
const CREASE_DEG: f32 = 40.0;
/// Seconds an explode step takes.
pub const MOVE_SECS: f32 = 0.9;
/// How far each level's groups move out, as multiples of their offset from the
/// parent group's centre. Level 1 moves the legs off the chassis; deeper levels
/// spread sub-assemblies less, so the legs stay readable.
const LEVEL_SPREAD: [f32; 4] = [0.9, 0.7, 0.55, 0.45];

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

/// One part, with its geometry baked into the file's world space, so that
/// moving it means setting a position and nothing else.
pub struct Part {
    pub name: String,
    pub material: String,
    pub geometry: Arc<BufferGeometry>,
    /// The part's bounding box, and its centre.
    pub(crate) lo: Vector3,
    pub(crate) hi: Vector3,
    pub(crate) centre: Vector3,
    /// Bounding-box volume, weighting group centres toward the big parts.
    weight: f32,
}

/// The assembly tree: `paths[part][level]` is the group index the part has at
/// `level`, and `names[level][group]` that group's name.
pub struct Hierarchy {
    pub paths: Vec<Vec<usize>>,
    pub names: Vec<Vec<String>>,
}

fn parse_json(text: Option<&str>, what: &str, notes: &mut Vec<String>) -> Option<Value> {
    match json::parse(text?) {
        Ok(v) => Some(v),
        Err(e) => {
            notes.push(format!("{what}: {e}; ignoring it"));
            None
        }
    }
}

fn load_parts(
    glb: &[u8],
    meta: Option<&str>,
    notes: &mut Vec<String>,
) -> Result<Vec<Part>, String> {
    let loaded = GltfLoader::parse_glb_with_options(glb, GltfOptions::default())
        .map_err(|e| format!("quadruped-display.glb: {e}"))?;
    let mut file = Scene::new();
    let roots = gltf_add_to_scene(&mut file, loaded);
    file.update_world();

    // Meshes by node name: `part_0000` … sort into the files' shared order.
    let mut meshes = Vec::new();
    let mut stack = roots;
    while let Some(id) = stack.pop() {
        let Some(o) = file.arena.get(id) else {
            continue;
        };
        stack.extend(o.children.iter().copied());
        if let ObjectKind::Mesh(m) = &o.kind {
            meshes.push((o.name.clone(), world_geometry(&m.geometry, &o.matrix_world)));
        }
    }
    if meshes.is_empty() {
        return Err("quadruped-display.glb has no meshes".into());
    }
    meshes.sort_by(|a, b| a.0.cmp(&b.0));

    let meta = parse_json(meta, "quadruped-display.json", notes);
    let meta_parts = meta
        .as_ref()
        .and_then(|m| m.get("parts"))
        .and_then(Value::as_array);
    if let Some(list) = meta_parts
        && list.len() != meshes.len()
    {
        notes.push(format!(
            "quadruped-display.json lists {} parts, the GLB has {}; ignoring the JSON",
            list.len(),
            meshes.len()
        ));
    }
    let meta_parts = meta_parts.filter(|l| l.len() == meshes.len());

    Ok(meshes
        .into_iter()
        .enumerate()
        .map(|(i, (node, geometry))| {
            let entry = meta_parts.map(|l| &l[i]);
            let field = |k: &str| entry.and_then(|e| e.get(k)).and_then(Value::as_str);
            let (lo, hi) = bounds(&geometry);
            let size = hi - lo;
            Part {
                name: field("name").unwrap_or(&node).to_string(),
                material: field("material").unwrap_or("").to_string(),
                geometry: Arc::new(geometry),
                lo,
                hi,
                centre: (lo + hi) * 0.5,
                weight: (size.x * size.y * size.z).max(1e-12),
            }
        })
        .collect())
}

fn load_hierarchy(text: Option<&str>, parts: usize, notes: &mut Vec<String>) -> Option<Hierarchy> {
    let h = parse_json(text, "quadruped-hierarchy.json", notes)?;
    let rows = h.get("parts")?.as_array()?;
    if rows.len() != parts {
        notes.push(format!(
            "quadruped-hierarchy.json covers {} parts, the GLB has {parts}; ignoring it",
            rows.len()
        ));
        return None;
    }
    let paths: Vec<Vec<usize>> = rows
        .iter()
        .map(|r| {
            r.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_u64())
                        .map(|v| v as usize)
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    let names: Vec<Vec<String>> = h
        .get("levels")?
        .as_array()?
        .iter()
        .map(|level| {
            level
                .get("groups")
                .and_then(Value::as_array)
                .map(|gs| {
                    gs.iter()
                        .map(|g| {
                            g.get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string()
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    let depth = names.len();
    let consistent = depth > 0
        && paths
            .iter()
            .all(|p| p.len() == depth && p.iter().zip(&names).all(|(&g, n)| g < n.len()));
    if !consistent {
        notes.push(format!(
            "quadruped-hierarchy.json is not a {depth}-level tree over the parts; ignoring it"
        ));
        return None;
    }
    Some(Hierarchy { paths, names })
}

/// Without a hierarchy: the chassis (whatever sits near the centre line) and
/// the four quadrants around it, a stand-in for the four legs.
fn quadrant_hierarchy(parts: &[Part]) -> Hierarchy {
    let (lo, hi) = parts.iter().fold(empty_box(), |(lo, hi), p| {
        (lo.min(p.centre), hi.max(p.centre))
    });
    let mid = (lo + hi) * 0.5;
    let half = (hi - lo) * 0.5;
    let paths = parts
        .iter()
        .map(|p| {
            let d = p.centre - mid;
            let inner = d.x.abs() < 0.3 * half.x && d.z.abs() < 0.3 * half.z;
            let g = if inner {
                0
            } else {
                1 + (d.x > 0.0) as usize + 2 * (d.z > 0.0) as usize
            };
            vec![g]
        })
        .collect();
    let names = vec![[
        "Chassis",
        "Rear right",
        "Front right",
        "Rear left",
        "Front left",
    ]
    .map(String::from)
    .to_vec()];
    Hierarchy { paths, names }
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

fn empty_box() -> (Vector3, Vector3) {
    (
        Vector3::new(f32::MAX, f32::MAX, f32::MAX),
        Vector3::new(f32::MIN, f32::MIN, f32::MIN),
    )
}

/// The mesh's positions in world space, with creased normals and its index.
/// The file's quantised positions sit under a per-node scale and translation,
/// so baking that in leaves every part at the identity.
fn world_geometry(g: &BufferGeometry, world: &threers::Matrix4) -> BufferGeometry {
    let positions: Vec<Vector3> = g
        .positions()
        .map(|it| it.map(|p| p.apply_matrix4(world)).collect())
        .unwrap_or_default();
    let tris: Vec<[u32; 3]> = (0..g.triangle_count()).map(|t| g.triangle(t)).collect();
    creased(&positions, &tris, CREASE_DEG.to_radians().cos())
}

/// three.js `toCreasedNormals`, re-indexed: each corner takes the
/// area-weighted average of the face normals around its position that lie
/// within the crease angle of its own face. Corners that end with the same
/// position and normal share a vertex again.
fn creased(pos: &[Vector3], tris: &[[u32; 3]], cos_crease: f32) -> BufferGeometry {
    // Weld by exact position first: CAD exports split vertices along seams.
    let mut weld: HashMap<[u32; 3], u32> = HashMap::new();
    let welded: Vec<u32> = pos
        .iter()
        .map(|p| {
            let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
            let next = weld.len() as u32;
            *weld.entry(key).or_insert(next)
        })
        .collect();

    // Area-weighted face normals (the cross product's length is twice the area).
    let face_n: Vec<Vector3> = tris
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            (b - a).cross(c - a)
        })
        .collect();
    let face_unit: Vec<Vector3> = face_n.iter().map(|n| n.normalize()).collect();

    // Faces around each welded position.
    let mut start = vec![0u32; weld.len() + 1];
    for t in tris {
        for &i in t {
            start[welded[i as usize] as usize + 1] += 1;
        }
    }
    for i in 1..start.len() {
        start[i] += start[i - 1];
    }
    let mut fill = start.clone();
    let mut around = vec![0u32; tris.len() * 3];
    for (f, t) in tris.iter().enumerate() {
        for &i in t {
            let w = welded[i as usize] as usize;
            around[fill[w] as usize] = f as u32;
            fill[w] += 1;
        }
    }

    let mut out_pos = Vec::with_capacity(pos.len() * 3);
    let mut out_nrm = Vec::with_capacity(pos.len() * 3);
    let mut index = Vec::with_capacity(tris.len() * 3);
    let mut shared: HashMap<(u32, [i16; 3]), u32> = HashMap::new();
    for (f, t) in tris.iter().enumerate() {
        let own = face_unit[f];
        for &i in t {
            let w = welded[i as usize] as usize;
            let mut n = Vector3::ZERO;
            for &g in &around[start[w] as usize..start[w + 1] as usize] {
                if face_unit[g as usize].dot(own) >= cos_crease {
                    n = n + face_n[g as usize];
                }
            }
            let n = if n.length_sq() > 0.0 {
                n.normalize()
            } else {
                own
            };
            // Normals that agree to ~1e-4 share a vertex.
            let q = [n.x, n.y, n.z].map(|c| (c * 8192.0).round() as i16);
            let v = *shared.entry((w as u32, q)).or_insert_with(|| {
                let p = pos[i as usize];
                out_pos.extend_from_slice(&[p.x, p.y, p.z]);
                out_nrm.extend_from_slice(&[n.x, n.y, n.z]);
                (out_pos.len() / 3 - 1) as u32
            });
            index.push(v);
        }
    }

    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(out_pos, 3));
    g.set_attribute("normal", BufferAttribute::new(out_nrm, 3));
    g.set_index(index);
    g
}

fn bounds(g: &BufferGeometry) -> (Vector3, Vector3) {
    g.positions()
        .into_iter()
        .flatten()
        .fold(empty_box(), |(lo, hi), p| (lo.min(p), hi.max(p)))
}

// ---------------------------------------------------------------------------
// Explode
// ---------------------------------------------------------------------------

/// Each part's offset at every explode level: `offsets[level][part]`, with
/// level 0 assembled. At level `k` a part has moved by its level-1 group's
/// spread from the assembly centre, plus its level-2 group's from the level-1
/// centre, and so on down to `k`.
fn explode_offsets(parts: &[Part], h: &Hierarchy) -> Vec<Vec<Vector3>> {
    let levels = h.names.len();
    let centre_of = |members: &mut dyn Iterator<Item = usize>| {
        let (mut sum, mut w) = (Vector3::ZERO, 0.0);
        for i in members {
            sum = sum + parts[i].centre * parts[i].weight;
            w += parts[i].weight;
        }
        if w > 0.0 {
            sum * (1.0 / w)
        } else {
            Vector3::ZERO
        }
    };
    let root = centre_of(&mut (0..parts.len()));
    // centres[level][group]
    let centres: Vec<Vec<Vector3>> = (0..levels)
        .map(|l| {
            (0..h.names[l].len())
                .map(|g| centre_of(&mut (0..parts.len()).filter(|&i| h.paths[i][l] == g)))
                .collect()
        })
        .collect();

    let mut out = vec![vec![Vector3::ZERO; parts.len()]];
    for l in 0..levels {
        let spread = LEVEL_SPREAD[l.min(LEVEL_SPREAD.len() - 1)];
        let prev = out[l].clone();
        let next = (0..parts.len())
            .map(|i| {
                let c = centres[l][h.paths[i][l]];
                let parent = if l == 0 {
                    root
                } else {
                    centres[l - 1][h.paths[i][l - 1]]
                };
                prev[i] + (c - parent) * spread
            })
            .collect();
        out.push(next);
    }
    out
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The explode level as it eases toward the one asked for.
pub struct Explode {
    pub target: usize,
    pub level: f32,
}

impl Explode {
    pub fn new() -> Self {
        Explode {
            target: 0,
            level: 0.0,
        }
    }

    /// One more level, wrapping back to assembled after the last.
    pub fn step(&mut self, levels: usize) -> usize {
        self.target = (self.target + 1) % (levels + 1);
        self.target
    }

    /// Advance by `dt` seconds. A step out takes [`MOVE_SECS`]; wrapping back
    /// to assembled collapses every level in the same time.
    pub fn advance(&mut self, dt: f32, levels: usize) {
        let goal = self.target as f32;
        let rate = if goal < self.level {
            levels as f32
        } else {
            1.0
        };
        let step = dt / MOVE_SECS * rate;
        self.level = if goal > self.level {
            (self.level + step).min(goal)
        } else {
            (self.level - step).max(goal)
        };
    }
}

// ---------------------------------------------------------------------------
// Look
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Colouring {
    Material,
    Part,
    Group,
}

impl Colouring {
    pub fn next(self) -> Self {
        match self {
            Colouring::Material => Colouring::Part,
            Colouring::Part => Colouring::Group,
            Colouring::Group => Colouring::Material,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Colouring::Material => "material",
            Colouring::Part => "part",
            Colouring::Group => "group",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Colouring::Material, Colouring::Part, Colouring::Group]
            .into_iter()
            .find(|c| c.name() == name)
    }
}

/// The look of each material kind. Without an environment to reflect, a
/// fully metallic surface is black between highlights, so `env_lit: false`
/// makes steel and alloy mostly diffuse grey instead.
fn material_for(kind: &str, env_lit: bool) -> StandardMaterial {
    let metal = |m: f32| if env_lit { m } else { m * 0.3 };
    match kind {
        "steel" => StandardMaterial::new(Color::new(0.62, 0.63, 0.65))
            .with_metalness(metal(1.0))
            .with_roughness(0.32),
        "alloy" => StandardMaterial::new(Color::new(0.55, 0.60, 0.68))
            .with_metalness(metal(0.9))
            .with_roughness(0.38),
        "black" => StandardMaterial::new(Color::new(0.025, 0.025, 0.03))
            .with_metalness(0.0)
            .with_roughness(0.55),
        "rubber" => StandardMaterial::new(Color::new(0.02, 0.02, 0.02))
            .with_metalness(0.0)
            .with_roughness(0.9),
        "glass" => StandardMaterial::new(Color::new(0.02, 0.05, 0.05))
            .with_metalness(0.0)
            .with_roughness(0.05)
            .with_emissive(Color::new(0.1, 0.6, 0.35), 0.6),
        // Printed body parts.
        _ => StandardMaterial::new(Color::new(0.72, 0.16, 0.025))
            .with_metalness(0.0)
            .with_roughness(0.48),
    }
}

/// A saturated colour at hue `h` (turns), linear.
fn hue(h: f32) -> Color {
    let f = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        let v = 1.0 - (k.min(4.0 - k).clamp(0.0, 1.0));
        (0.92 - 0.72 * v).powf(2.2)
    };
    Color::new(f(5.0), f(3.0), f(1.0))
}

/// The golden-ratio sequence: neighbours in index order land far apart in hue.
fn spread_hue(i: usize) -> f32 {
    (i as f32 * 0.618_034).fract()
}

fn materials(parts: &[Part], h: &Hierarchy, mode: Colouring, env_lit: bool) -> Vec<Arc<Material>> {
    let mut by_kind: HashMap<&str, Arc<Material>> = HashMap::new();
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| match mode {
            Colouring::Material => by_kind
                .entry(p.material.as_str())
                .or_insert_with(|| Arc::new(material_for(&p.material, env_lit).into()))
                .clone(),
            Colouring::Part => Arc::new(
                StandardMaterial::new(hue(spread_hue(i)))
                    .with_roughness(0.5)
                    .into(),
            ),
            Colouring::Group => {
                // Hue from the level-1 group, lightness nudged by the level-2 one.
                let g1 = h.paths[i][0];
                let mut c = hue(g1 as f32 / h.names[0].len() as f32);
                if let Some(&g2) = h.paths[i].get(1) {
                    let k = 0.75 + 0.5 * spread_hue(g2);
                    c = Color::new(c.r * k, c.g * k, c.b * k);
                }
                Arc::new(StandardMaterial::new(c).with_roughness(0.5).into())
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Robot
// ---------------------------------------------------------------------------

pub struct Robot {
    pub parts: Vec<Part>,
    pub hierarchy: Hierarchy,
    offsets: Vec<Vec<Vector3>>,
    ids: Vec<ObjectId>,
    /// The assembled robot's bounding radius, for orbit limits.
    pub radius: f32,
    /// What was wrong with the optional files, for the shell to report.
    pub notes: Vec<String>,
    /// Whether the scene has the room environment ([`lit_scene`]); the
    /// metals are tuned to it.
    pub env_lit: bool,
}

impl Robot {
    /// The robot from the GLB's bytes and the two optional JSON files' text.
    pub fn parse(glb: &[u8], meta: Option<&str>, hierarchy: Option<&str>) -> Result<Self, String> {
        let mut notes = Vec::new();
        let parts = load_parts(glb, meta, &mut notes)?;
        let hierarchy = load_hierarchy(hierarchy, parts.len(), &mut notes).unwrap_or_else(|| {
            notes.push("no usable quadruped-hierarchy.json; grouping parts by quadrant".into());
            quadrant_hierarchy(&parts)
        });
        let offsets = explode_offsets(&parts, &hierarchy);
        let mut robot = Robot {
            parts,
            hierarchy,
            offsets,
            ids: Vec::new(),
            radius: 0.0,
            notes,
            env_lit: true,
        };
        robot.radius = robot.bounds_at(0).1;
        Ok(robot)
    }

    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.geometry.triangle_count()).sum()
    }

    /// One line per level-1 group: its name and part count.
    pub fn summary(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "quadruped: {} parts · {} triangles · {} hierarchy levels",
            self.parts.len(),
            self.triangles(),
            self.levels()
        )];
        for (g, name) in self.hierarchy.names[0].iter().enumerate() {
            let n = self.hierarchy.paths.iter().filter(|p| p[0] == g).count();
            lines.push(format!("  {name}: {n} parts"));
        }
        lines
    }

    /// What level `level` of the explode shows, for a status line.
    pub fn level_label(&self, level: usize) -> String {
        match level {
            0 => "assembled".into(),
            l => format!(
                "level {l} of {}: {} groups",
                self.levels(),
                self.hierarchy.names[l - 1].len()
            ),
        }
    }

    /// Centre and bounding radius of the robot exploded to `level`.
    pub fn bounds_at(&self, level: usize) -> (Vector3, f32) {
        let off = &self.offsets[level.min(self.levels())];
        let (lo, hi) = self
            .parts
            .iter()
            .zip(off)
            .fold(empty_box(), |(lo, hi), (p, &d)| {
                (lo.min(p.lo + d), hi.max(p.hi + d))
            });
        ((lo + hi) * 0.5, (hi - lo).length() * 0.5)
    }

    pub fn levels(&self) -> usize {
        self.offsets.len() - 1
    }

    pub fn add_to(&mut self, scene: &mut Scene, mode: Colouring) {
        let mats = materials(&self.parts, &self.hierarchy, mode, self.env_lit);
        self.ids = self
            .parts
            .iter()
            .zip(mats)
            .map(|(p, m)| {
                let mut o = Object3D::mesh(Mesh::from_arc(p.geometry.clone(), m));
                o.name = p.name.clone();
                scene.add(o)
            })
            .collect();
    }

    pub fn recolour(&self, scene: &mut Scene, mode: Colouring) {
        let mats = materials(&self.parts, &self.hierarchy, mode, self.env_lit);
        for (&id, m) in self.ids.iter().zip(mats) {
            if let Some(o) = scene.get_mut(id)
                && let ObjectKind::Mesh(mesh) = &mut o.kind
            {
                mesh.material = m;
            }
        }
    }

    /// Place every part as the simulation has it: each pose is a rotation
    /// and translation of the part's rest position ([`crate::sim::Sim::part_poses`]).
    pub fn pose(&self, scene: &mut Scene, poses: &[(threers::Quaternion, Vector3)]) {
        for (&id, &(q, t)) in self.ids.iter().zip(poses) {
            if let Some(o) = scene.get_mut(id) {
                o.quaternion = q;
                o.position = t;
            }
        }
    }

    /// Place every part at a fractional explode level: 1.5 is halfway from
    /// level 1 to level 2.
    pub fn place(&self, scene: &mut Scene, level: f32) {
        let top = self.levels() as f32;
        let level = level.clamp(0.0, top);
        let k = (level.floor() as usize).min(self.levels().saturating_sub(1));
        let t = smoothstep(level - k as f32);
        for (i, &id) in self.ids.iter().enumerate() {
            let a = self.offsets[k][i];
            let b = self.offsets[(k + 1).min(self.levels())][i];
            if let Some(o) = scene.get_mut(id) {
                o.position = a + (b - a) * t;
                o.quaternion = threers::Quaternion::IDENTITY;
            }
        }
    }
}

/// The stage: dark backdrop, a key and a fill light, and either the room
/// environment (image-based light, which the metals reflect) or, without it, a
/// sky/ground hemisphere light in its place.
///
/// The browser page goes without: Safari's Metal compiler took minutes over
/// the environment-sampling variant of the standard shader on first load,
/// holding the page at "building the parts" all that time.
pub fn lit_scene(environment: bool) -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::new(0.045, 0.05, 0.06);
    if environment {
        scene.environment = Some(threers::extras::RoomEnvironment::pmrem(128));
        scene.environment_intensity = 0.7;
        scene.add_light(AmbientLight::new(Color::WHITE, 0.15));
    } else {
        scene.add_light(HemisphereLight::new(
            Color::new(0.75, 0.8, 0.9),
            Color::new(0.25, 0.22, 0.2),
            1.1,
        ));
    }
    scene.add_light(
        DirectionalLight::new(Color::WHITE, 2.2)
            .with_direction(Vector3::new(-0.45, -0.8, -0.4).normalize()),
    );
    scene.add_light(
        DirectionalLight::new(Color::new(0.75, 0.82, 1.0), 0.7)
            .with_direction(Vector3::new(0.6, -0.2, 0.7).normalize()),
    );
    scene
}

const FOV: f32 = 35.0;

/// Where the camera looks and how far back it stands so that the robot
/// exploded `level` levels has its bounding sphere just inside the narrower
/// side of the frame.
fn framing(robot: &Robot, aspect: f32, level: usize) -> (Vector3, f32) {
    let (centre, radius) = robot.bounds_at(level);
    let half_v = (FOV * 0.5).to_radians();
    let half = half_v.min((half_v.tan() * aspect).atan());
    // A bounding sphere overstates a long, flat robot; 0.8 of it fills the frame.
    (centre, 0.8 * radius / half.sin())
}

/// A three-quarter view from the front left and a little above, framing the
/// robot exploded `level` levels.
pub fn camera_for(robot: &Robot, aspect: f32, level: usize) -> PerspectiveCamera {
    let (centre, dist) = framing(robot, aspect, level);
    let mut cam = PerspectiveCamera::new(FOV, aspect, dist * 0.02, dist * 10.0);
    let dir = Vector3::new(-0.8, 0.55, 0.9).normalize();
    cam.position = centre + dir * dist;
    cam.look_at(centre);
    cam
}

/// The camera easing out (or in) to frame each explode level as it is asked
/// for, from wherever the viewer has orbited to: only the distance and the
/// point looked at change. Any drag or zoom hands the camera back.
pub struct Framing {
    goal: Option<(Vector3, f32)>,
}

impl Framing {
    pub fn new() -> Self {
        Framing { goal: None }
    }

    pub fn aim(&mut self, robot: &Robot, aspect: f32, level: usize) {
        self.goal = Some(framing(robot, aspect, level));
    }

    pub fn cancel(&mut self) {
        self.goal = None;
    }

    /// Move `camera` a `dt` step toward the goal, and tell `controls`.
    pub fn advance(
        &mut self,
        dt: f32,
        camera: &mut PerspectiveCamera,
        controls: &mut threers::OrbitControls,
    ) {
        let Some((centre, dist)) = self.goal else {
            return;
        };
        let offset = camera.position - camera.target;
        let now = offset.length();
        let k = 1.0 - (-dt * 4.0).exp();
        let target = camera.target + (centre - camera.target) * k;
        let d = now + (dist - now) * k;
        camera.target = target;
        camera.position = target + offset.normalize() * d;
        camera.near = d * 0.02;
        camera.far = d * 10.0;
        controls.reseed_from_camera(camera);
        if (d - dist).abs() < dist * 1e-3 && (target - centre).length() < dist * 1e-3 {
            self.goal = None;
        }
    }
}

/// The floor the simulation walks on, at CAD height `y`: a dark slab with a
/// 5 cm grid, so the robot's progress reads. Returns the group, which starts
/// hidden (the explode view has no floor).
pub fn add_floor(scene: &mut Scene, y: f32) -> ObjectId {
    let mut group = Object3D::group();
    group.position = Vector3::new(0.0, y, 0.0);
    group.name = "floor".into();
    group.visible = false;
    let group = scene.add(group);

    let mut slab = Object3D::mesh(Mesh::new(
        threers::PlaneGeometry::new(4.0, 4.0),
        StandardMaterial::new(Color::new(0.06, 0.065, 0.075))
            .with_roughness(0.9)
            .into(),
    ));
    // The plane is XY; lay it flat, facing up, just under the grid.
    slab.quaternion = threers::Quaternion::from_axis_angle(
        Vector3::new(1.0, 0.0, 0.0),
        -std::f32::consts::FRAC_PI_2,
    );
    slab.position = Vector3::new(0.0, -0.0005, 0.0);
    let grid = threers::GridHelper::new(
        4.0,
        80,
        Color::new(0.16, 0.17, 0.2),
        Color::new(0.1, 0.11, 0.13),
    );
    for child in [slab, grid] {
        let id = scene.add(child);
        scene.arena.add_child(group, id);
    }
    group
}

/// Keep the camera's view of a moving point: shift the camera and what it
/// looks at by the point's motion, keeping the viewer's orbit and distance.
pub fn follow(
    camera: &mut PerspectiveCamera,
    controls: &mut threers::OrbitControls,
    point: Vector3,
) {
    let delta = point - camera.target;
    camera.target = point;
    camera.position = camera.position + delta;
    controls.reseed_from_camera(camera);
}
