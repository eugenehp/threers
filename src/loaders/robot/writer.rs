//! A [`RobotModel`] written back out as MJCF — MuJoCo's `mj_saveXML` for
//! what this model holds. Meshes go inline as vertex and face data; texture
//! pixels and height fields, which MJCF cannot hold inline, are returned as
//! files (PNG, and MuJoCo's binary height-field format) for the XML to name.

use super::*;
use std::fmt::Write as _;

/// MJCF and the files it names.
#[derive(Debug, Clone, PartialEq)]
pub struct MjcfExport {
    pub xml: String,
    /// Relative file name and bytes, for each texture and height field.
    pub files: Vec<(String, Vec<u8>)>,
}

/// One element under construction.
struct Tag {
    name: &'static str,
    attrs: Vec<(String, String)>,
    children: Vec<Tag>,
}

impl Tag {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            attrs: Vec::new(),
            children: Vec::new(),
        }
    }
    fn attr(mut self, k: &str, v: impl ToString) -> Self {
        self.attrs.push((k.into(), v.to_string()));
        self
    }
    fn opt(self, k: &str, v: Option<impl ToString>) -> Self {
        match v {
            Some(v) => self.attr(k, v),
            None => self,
        }
    }
    fn child(mut self, c: Tag) -> Self {
        self.children.push(c);
        self
    }
    fn write(&self, out: &mut String, depth: usize) {
        let pad = "  ".repeat(depth);
        let _ = write!(out, "{pad}<{}", self.name);
        for (k, v) in &self.attrs {
            let v = v
                .replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            let _ = write!(out, " {k}=\"{v}\"");
        }
        if self.children.is_empty() {
            out.push_str("/>\n");
        } else {
            out.push_str(">\n");
            for c in &self.children {
                c.write(out, depth + 1);
            }
            let _ = writeln!(out, "{pad}</{}>", self.name);
        }
    }
}

fn nums(v: &[f32]) -> String {
    v.iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}
fn vec3s(v: Vector3) -> String {
    nums(&[v.x, v.y, v.z])
}
fn quat(q: Quaternion) -> String {
    nums(&[q.w, q.x, q.y, q.z])
}
/// Linear-light RGBA back to the file's sRGB.
fn srgba(c: [f32; 4]) -> String {
    let e = crate::math::srgb::linear_to_srgb_f32;
    nums(&[e(c[0]), e(c[1]), e(c[2]), c[3]])
}
fn placed(t: Tag, p: &Pose) -> Tag {
    let t = if p.position == Vector3::ZERO {
        t
    } else {
        t.attr("pos", vec3s(p.position))
    };
    if p.rotation == Quaternion::identity() {
        t
    } else {
        t.attr("quat", quat(p.rotation))
    }
}

fn contact(t: Tag, c: &GeomContact) -> Tag {
    let d = GeomContact::default();
    let mut t = t;
    if c.contype != d.contype {
        t = t.attr("contype", c.contype);
    }
    if c.conaffinity != d.conaffinity {
        t = t.attr("conaffinity", c.conaffinity);
    }
    if c.condim != d.condim {
        t = t.attr("condim", c.condim);
    }
    if c.friction != d.friction {
        t = t.attr("friction", nums(&c.friction));
    }
    if c.margin != 0.0 || c.gap != 0.0 {
        t = t.attr("margin", c.margin).attr("gap", c.gap);
    }
    if c.priority != 0 {
        t = t.attr("priority", c.priority);
    }
    if c.solmix != d.solmix {
        t = t.attr("solmix", c.solmix);
    }
    if c.solref != d.solref {
        t = t.attr("solref", nums(&c.solref));
    }
    if c.solimp != d.solimp {
        t = t.attr("solimp", nums(&c.solimp));
    }
    t
}

fn object(o: &SensorObject) -> (&'static str, &str) {
    match o {
        SensorObject::Body(n) => ("body", n),
        SensorObject::XBody(n) => ("xbody", n),
        SensorObject::Geom(n) => ("geom", n),
        SensorObject::Site(n) => ("site", n),
        SensorObject::Camera(n) => ("camera", n),
    }
}

fn geom_set(t: Tag, n: u8, s: &GeomSet) -> Tag {
    match s {
        GeomSet::Geom(g) => t.attr(&format!("geom{n}"), g),
        GeomSet::Body(b) => t.attr(&format!("body{n}"), b),
    }
}

fn delay(t: Tag, d: &Delay) -> Tag {
    if d.seconds <= 0.0 {
        return t;
    }
    let interp = match d.interp {
        Interp::Hold => "zoh",
        Interp::Linear => "linear",
        Interp::Cubic => "cubic",
    };
    t.attr("delay", d.seconds)
        .attr("nsample", d.samples)
        .attr("interp", interp)
}

/// Write `model` as MJCF.
pub fn write_mjcf(model: &RobotModel) -> MjcfExport {
    let mut files = Vec::new();
    let mut root = Tag::new("mujoco").attr("model", &model.name);
    root = root.child(
        Tag::new("compiler")
            .attr("angle", "radian")
            .attr("autolimits", "true"),
    );

    // <option> and its flags.
    let o = &model.options;
    let integrator = match o.integrator {
        Integrator::Euler => "Euler",
        Integrator::RK4 => "RK4",
        Integrator::Implicit => "implicit",
        Integrator::ImplicitFast => "implicitfast",
    };
    let mut option = Tag::new("option")
        .attr("timestep", o.timestep)
        .attr("integrator", integrator)
        .attr(
            "cone",
            if o.elliptic_cones {
                "elliptic"
            } else {
                "pyramidal"
            },
        )
        .attr("impratio", o.impratio)
        .attr("density", o.density)
        .attr("viscosity", o.viscosity)
        .attr("wind", vec3s(o.wind))
        .opt("gravity", model.gravity.map(vec3s))
        .opt("magnetic", model.magnetic.map(vec3s));
    if !o.flags.is_empty() {
        let mut flag = Tag::new("flag");
        for (n, on) in &o.flags {
            flag = flag.attr(n, if *on { "enable" } else { "disable" });
        }
        option = option.child(flag);
    }
    root = root.child(option);
    let h = &model.headlight;
    root = root.child(
        Tag::new("visual").child(
            Tag::new("headlight")
                .attr("ambient", nums(&h.ambient))
                .attr("diffuse", nums(&h.diffuse))
                .attr("specular", nums(&h.specular))
                .attr("active", if h.active { 1 } else { 0 }),
        ),
    );

    // Assets: textures as files, materials, meshes inline, height fields
    // as files.
    let mut asset = Tag::new("asset");
    for t in &model.textures {
        let ty = match t.kind {
            TextureKind::TwoD => "2d",
            TextureKind::Cube => "cube",
            TextureKind::Skybox => "skybox",
        };
        let png = |f: &Vec<u8>| crate::utils::png::encode_png(t.width, t.height, f);
        let mut tag = Tag::new("texture").attr("name", &t.name).attr("type", ty);
        if t.faces.len() == 1 {
            let file = format!("{}.png", t.name);
            files.push((file.clone(), png(&t.faces[0])));
            tag = tag.attr("file", file);
        } else {
            for (k, side) in ["right", "left", "up", "down", "front", "back"]
                .iter()
                .enumerate()
            {
                if let Some(face) = t.faces.get(k) {
                    let file = format!("{}_{side}.png", t.name);
                    files.push((file.clone(), png(face)));
                    tag = tag.attr(&format!("file{side}"), file);
                }
            }
        }
        asset = asset.child(tag);
    }
    for m in &model.materials {
        let d = RobotMaterial::default();
        let mut tag = Tag::new("material")
            .attr("name", &m.name)
            .attr("rgba", srgba(m.rgba))
            .opt("texture", m.texture.as_ref());
        if m.texrepeat != d.texrepeat {
            tag = tag.attr("texrepeat", nums(&m.texrepeat));
        }
        if m.texuniform {
            tag = tag.attr("texuniform", "true");
        }
        tag = tag
            .attr("emission", m.emission)
            .attr("specular", m.specular)
            .attr("shininess", m.shininess)
            .attr("reflectance", m.reflectance)
            .opt("metallic", m.metallic)
            .opt("roughness", m.roughness);
        asset = asset.child(tag);
    }
    // Meshes and height fields, named as their geoms use them.
    let mut meshes: Vec<(*const BufferGeometry, String)> = Vec::new();
    let mut fields: Vec<String> = Vec::new();
    for b in &model.bodies {
        for g in &b.geoms {
            match &g.shape {
                GeomShape::Mesh { geometry } => {
                    let key = Arc::as_ptr(geometry);
                    if meshes.iter().any(|(k, _)| *k == key) {
                        continue;
                    }
                    let name = format!("mesh{}", meshes.len());
                    let positions: Vec<f32> = geometry
                        .positions()
                        .into_iter()
                        .flatten()
                        .flat_map(|p| [p.x, p.y, p.z])
                        .collect();
                    let face: Vec<f32> = match &geometry.index {
                        Some(ix) => ix.iter().map(|&i| i as f32).collect(),
                        None => (0..positions.len() / 3).map(|i| i as f32).collect(),
                    };
                    asset = asset.child(
                        Tag::new("mesh")
                            .attr("name", &name)
                            .attr("vertex", nums(&positions))
                            .attr("face", nums(&face)),
                    );
                    meshes.push((key, name));
                }
                GeomShape::HeightField { field } => {
                    if fields.contains(&field.name) {
                        continue;
                    }
                    let file = format!("{}.bin", field.name);
                    let mut bytes = Vec::with_capacity(8 + 4 * field.elevation.len());
                    bytes.extend((field.nrow as i32).to_le_bytes());
                    bytes.extend((field.ncol as i32).to_le_bytes());
                    for v in &field.elevation {
                        bytes.extend(v.to_le_bytes());
                    }
                    files.push((file.clone(), bytes));
                    asset = asset.child(
                        Tag::new("hfield")
                            .attr("name", &field.name)
                            .attr("file", file)
                            .attr("size", nums(&field.size)),
                    );
                    fields.push(field.name.clone());
                }
                _ => {}
            }
        }
    }
    root = root.child(asset);

    // The tree.
    let mesh_name = |g: &Arc<BufferGeometry>| {
        meshes
            .iter()
            .find(|(k, _)| *k == Arc::as_ptr(g))
            .map(|m| m.1.clone())
            .unwrap_or_default()
    };
    let geom = |g: &RobotGeom| {
        let mut t = Tag::new("geom").attr("name", &g.name);
        t = match &g.shape {
            GeomShape::Sphere { radius } => t.attr("type", "sphere").attr("size", radius),
            GeomShape::Capsule {
                radius,
                half_length,
            } => t
                .attr("type", "capsule")
                .attr("size", nums(&[*radius, *half_length])),
            GeomShape::Cylinder {
                radius,
                half_length,
            } => t
                .attr("type", "cylinder")
                .attr("size", nums(&[*radius, *half_length])),
            GeomShape::Box { half_extents } => {
                t.attr("type", "box").attr("size", vec3s(*half_extents))
            }
            GeomShape::Ellipsoid { radii } => {
                t.attr("type", "ellipsoid").attr("size", vec3s(*radii))
            }
            GeomShape::Plane { half_size } => t
                .attr("type", "plane")
                .attr("size", nums(&[half_size.0, half_size.1, 0.1])),
            GeomShape::Mesh { geometry } => {
                t.attr("type", "mesh").attr("mesh", mesh_name(geometry))
            }
            GeomShape::HeightField { field } => {
                t.attr("type", "hfield").attr("hfield", &field.name)
            }
        };
        t = placed(t, &g.pose)
            .opt("material", g.material.as_ref())
            .opt("rgba", g.rgba.map(srgba));
        let mut c = g.contact;
        if !g.usage.collision {
            c.contype = 0;
            c.conaffinity = 0;
        }
        t = contact(t, &c);
        if !g.usage.visual {
            t = t.attr("group", 3);
        }
        if let Some(f) = g.fluid {
            t = t
                .attr("fluidshape", "ellipsoid")
                .attr("fluidcoef", nums(&f));
        }
        match (g.mass, g.density) {
            (Some(m), _) => t.attr("mass", m),
            (None, Some(d)) => t.attr("density", d),
            _ => t,
        }
    };
    let camlight_mode = |t: Tag, mode: &CamLightMode| match mode {
        CamLightMode::Fixed => t,
        CamLightMode::Track => t.attr("mode", "track"),
        CamLightMode::TrackCom => t.attr("mode", "trackcom"),
        CamLightMode::TargetBody(b) => t.attr("mode", "targetbody").attr("target", b),
        CamLightMode::TargetBodyCom(b) => t.attr("mode", "targetbodycom").attr("target", b),
    };
    let fill = |i: usize, t: Tag| -> Tag {
        let b = &model.bodies[i];
        let mut t = t;
        for j in &b.joints {
            let jt = match j.kind {
                RobotJointKind::Free => {
                    t = t.child(Tag::new("freejoint").attr("name", &j.name));
                    continue;
                }
                RobotJointKind::Ball => "ball",
                RobotJointKind::Hinge => "hinge",
                RobotJointKind::Slide => "slide",
                RobotJointKind::Planar => continue,
            };
            let mut jt = Tag::new("joint").attr("name", &j.name).attr("type", jt);
            if j.position != Vector3::ZERO {
                jt = jt.attr("pos", vec3s(j.position));
            }
            jt = jt.attr("axis", vec3s(j.axis));
            if let Some((lo, hi)) = j.range {
                jt = jt.attr("range", nums(&[lo, hi]));
            }
            for (k, v) in [
                ("ref", j.reference),
                ("damping", j.damping),
                ("stiffness", j.stiffness),
                ("springref", j.spring_reference),
                ("frictionloss", j.friction),
            ] {
                if v != 0.0 {
                    jt = jt.attr(k, v);
                }
            }
            t = t.child(jt);
        }
        if let Some(m) = b.inertial {
            t = t.child(
                Tag::new("inertial")
                    .attr("pos", vec3s(m.center))
                    .attr("mass", m.mass)
                    .attr("fullinertia", nums(&m.inertia)),
            );
        }
        for g in &b.geoms {
            t = t.child(geom(g));
        }
        for s in model.sites.iter().filter(|s| s.body == i) {
            let st = match s.zone {
                SiteZone::Sphere { radius } => {
                    Tag::new("site").attr("type", "sphere").attr("size", radius)
                }
                SiteZone::Capsule {
                    radius,
                    half_length,
                } => Tag::new("site")
                    .attr("type", "capsule")
                    .attr("size", nums(&[radius, half_length])),
                SiteZone::Cylinder {
                    radius,
                    half_length,
                } => Tag::new("site")
                    .attr("type", "cylinder")
                    .attr("size", nums(&[radius, half_length])),
                SiteZone::Box { half_extents } => Tag::new("site")
                    .attr("type", "box")
                    .attr("size", vec3s(half_extents)),
                SiteZone::Ellipsoid { radii } => Tag::new("site")
                    .attr("type", "ellipsoid")
                    .attr("size", vec3s(radii)),
            };
            t = t.child(placed(st.attr("name", &s.name), &s.pose));
        }
        for c in model.cameras.iter().filter(|c| c.body == i) {
            let mut ct = placed(Tag::new("camera").attr("name", &c.name), &c.pose)
                .attr("fovy", c.fovy)
                .attr(
                    "resolution",
                    format!("{} {}", c.resolution[0], c.resolution[1]),
                );
            if c.orthographic {
                ct = ct.attr("projection", "orthographic");
            }
            if let Some(k) = c.intrinsics {
                ct = ct
                    .attr("sensorsize", nums(&k.sensor_size))
                    .attr("focal", nums(&k.focal))
                    .attr("principal", nums(&k.principal));
            }
            t = t.child(camlight_mode(ct, &c.mode));
        }
        for l in model.lights.iter().filter(|l| l.body == i) {
            let kind = match l.kind {
                LightKind::Spot => "spot",
                LightKind::Directional => "directional",
                LightKind::Point => "point",
            };
            let lt = Tag::new("light")
                .attr("name", &l.name)
                .attr("type", kind)
                .attr("pos", vec3s(l.position))
                .attr("dir", vec3s(l.direction))
                .attr("castshadow", l.cast_shadow)
                .attr("active", l.active)
                .attr("attenuation", nums(&l.attenuation))
                .attr("cutoff", l.cutoff)
                .attr("exponent", l.exponent)
                .attr("ambient", nums(&l.ambient))
                .attr("diffuse", nums(&l.diffuse))
                .attr("specular", nums(&l.specular))
                .attr("intensity", l.intensity)
                .attr("range", l.range);
            t = t.child(camlight_mode(lt, &l.mode));
        }
        t
    };
    let flex_tag = |f: &super::RobotFlex| -> Tag {
        let points: Vec<f32> = f.points.iter().flat_map(|p| [p.x, p.y, p.z]).collect();
        let elements: Vec<f32> = f.elements.iter().flatten().map(|&k| k as f32).collect();
        let mut ft = Tag::new("flexcomp")
            .attr("name", &f.name)
            .attr("type", "direct")
            .attr("dim", f.dim)
            .attr("point", nums(&points))
            .attr("element", nums(&elements))
            .attr("mass", f.mass)
            .attr("radius", f.radius)
            .opt("rgba", f.rgba.map(srgba))
            .opt("material", f.material.as_ref());
        if !f.pinned.is_empty() {
            ft = ft.child(
                Tag::new("pin").attr(
                    "id",
                    f.pinned
                        .iter()
                        .map(|k| k.to_string())
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
            );
        }
        if f.edge_equality || f.edge_stiffness != 0.0 || f.edge_damping != 0.0 {
            ft = ft.child(
                Tag::new("edge")
                    .attr("equality", f.edge_equality)
                    .attr("stiffness", f.edge_stiffness)
                    .attr("damping", f.edge_damping),
            );
        }
        if f.young > 0.0 {
            let mode = ["none", "bend", "stretch", "both"][f.elastic2d.min(3) as usize];
            ft = ft.child(
                Tag::new("elasticity")
                    .attr("young", f.young)
                    .attr("poisson", f.poisson)
                    .attr("thickness", f.thickness)
                    .attr("damping", f.damping)
                    .attr("elastic2d", mode),
            );
        }
        let c = f.contact;
        ft = ft.child({
            let mut ct = contact(Tag::new("contact"), &c)
                .attr("contype", c.contype)
                .attr("conaffinity", c.conaffinity);
            if let Some(ex) = &f.exact {
                let mode = ["none", "narrow", "bvh", "sap", "auto"][ex.selfcollide.min(4) as usize];
                ct = ct
                    .attr("selfcollide", mode)
                    .attr("internal", ex.internal)
                    .attr("activelayers", ex.activelayers)
                    .attr("passive", ex.passive);
            }
            ct
        });
        ft
    };
    // Bodies, children within their parents. The MJCF world body's own
    // contents go straight in <worldbody>.
    // A body's flexcomps go among its child bodies where they stood.
    type Flexes<'a> = &'a dyn Fn(&super::RobotFlex) -> Tag;
    fn nest(
        model: &RobotModel,
        mut t: Tag,
        owner: usize,
        kids: &[usize],
        fill: &dyn Fn(usize, Tag) -> Tag,
        flex_tag: Flexes,
    ) -> Tag {
        let at = |f: &super::RobotFlex| f.exact.as_ref().map_or(0, |x| x.bodies_before);
        for slot in 0..=kids.len() {
            let raw = |f: &&super::RobotFlex| f.exact.as_ref().is_some_and(|x| !x.raw_bodies.is_empty());
            for f in model.flexes.iter().filter(|f| f.body == owner && !raw(f)) {
                if at(f).min(kids.len()) == slot {
                    t = t.child(flex_tag(f));
                }
            }
            if let Some(&c) = kids.get(slot) {
                t = t.child(body_tag(model, c, fill, flex_tag));
            }
        }
        t
    }
    fn body_tag(
        model: &RobotModel,
        i: usize,
        fill: &dyn Fn(usize, Tag) -> Tag,
        flex_tag: Flexes,
    ) -> Tag {
        let b = &model.bodies[i];
        let mut t = placed(Tag::new("body").attr("name", &b.name), &b.pose);
        if b.mocap {
            t = t.attr("mocap", "true");
        }
        if b.gravcomp != 0.0 {
            t = t.attr("gravcomp", b.gravcomp);
        }
        t = fill(i, t);
        let kids: Vec<usize> = (0..model.bodies.len())
            .filter(|&c| model.bodies[c].parent == Some(i))
            .collect();
        nest(model, t, i, &kids, fill, flex_tag)
    }
    let mut world = Tag::new("worldbody");
    let tops: Vec<usize> = (0..model.bodies.len())
        .filter(|&i| model.bodies[i].parent.is_none())
        .collect();
    let is_world = |i: usize| {
        let b = &model.bodies[i];
        b.name == "world" && b.joints.is_empty() && b.pose == Pose::IDENTITY
    };
    if let Some(&w) = tops.iter().find(|&&i| is_world(i)) {
        // The world's children: the top-level bodies and any it parents.
        world = fill(w, world);
        let kids: Vec<usize> = (0..model.bodies.len())
            .filter(|&c| {
                c != w && (model.bodies[c].parent.is_none() || model.bodies[c].parent == Some(w))
            })
            .collect();
        world = nest(model, world, w, &kids, &fill, &flex_tag);
    } else {
        for &i in &tops {
            world = world.child(body_tag(model, i, &fill, &flex_tag));
        }
    }
    root = root.child(world);

    // Contacts.
    let mut contact_tag = Tag::new("contact");
    for &(a, b) in &model.excluded_pairs {
        contact_tag = contact_tag.child(
            Tag::new("exclude")
                .attr("body1", &model.bodies[a].name)
                .attr("body2", &model.bodies[b].name),
        );
    }
    for p in &model.pairs {
        let mut t = Tag::new("pair")
            .attr("geom1", &p.geom1)
            .attr("geom2", &p.geom2);
        if !p.name.is_empty() {
            t = t.attr("name", &p.name);
        }
        contact_tag = contact_tag.child(
            t.attr("condim", p.condim)
                .attr("friction", nums(&p.friction))
                .attr("margin", p.margin)
                .attr("gap", p.gap)
                .attr("solref", nums(&p.solref))
                .attr("solimp", nums(&p.solimp))
                .attr("solreffriction", nums(&p.solreffriction)),
        );
    }
    if !contact_tag.children.is_empty() {
        root = root.child(contact_tag);
    }

    // Tendons.
    let mut tendons = Tag::new("tendon");
    for t in &model.tendons {
        let mut tag = match &t.path {
            TendonPath::Spatial(steps) => {
                let mut tag = Tag::new("spatial");
                for s in steps {
                    tag = tag.child(match s {
                        TendonStep::Site(n) => Tag::new("site").attr("site", n),
                        TendonStep::Geom { geom, side_site } => Tag::new("geom")
                            .attr("geom", geom)
                            .opt("sidesite", side_site.as_ref()),
                        TendonStep::Pulley { divisor } => {
                            Tag::new("pulley").attr("divisor", divisor)
                        }
                    });
                }
                tag
            }
            TendonPath::Fixed(terms) => {
                let mut tag = Tag::new("fixed");
                for (j, c) in terms {
                    tag = tag.child(Tag::new("joint").attr("joint", j).attr("coef", c));
                }
                tag
            }
        };
        tag.attrs.insert(0, ("name".into(), t.name.clone()));
        if let Some((lo, hi)) = t.range {
            tag = tag.attr("range", nums(&[lo, hi]));
        }
        for (k, v) in [
            ("stiffness", t.stiffness),
            ("damping", t.damping),
            ("frictionloss", t.friction),
        ] {
            if v != 0.0 {
                tag = tag.attr(k, v);
            }
        }
        tendons = tendons.child(tag.opt("springlength", t.spring_length));
    }
    if !tendons.children.is_empty() {
        root = root.child(tendons);
    }

    // Equalities.
    // Raw flexes: vertices on the model's own bodies.
    let mut deformable = Tag::new("deformable");
    for f in &model.flexes {
        let Some(ex) = f.exact.as_ref().filter(|x| !x.raw_bodies.is_empty()) else {
            continue;
        };
        let bodies: Vec<&str> = ex.raw_bodies.iter().map(|&b| model.bodies[b].name.as_str()).collect();
        let elements: Vec<f32> = f.elements.iter().flatten().map(|&k| k as f32).collect();
        let mut t = Tag::new("flex")
            .attr("name", &f.name)
            .attr("dim", f.dim)
            .attr("body", bodies.join(" "))
            .attr("element", nums(&elements))
            .attr("radius", f.radius)
            .opt("rgba", f.rgba.map(srgba))
            .opt("material", f.material.as_ref());
        if ex.points.iter().any(|p| *p != [0.0; 3]) {
            let v: Vec<String> = ex.points.iter().flatten().map(|x| x.to_string()).collect();
            t = t.attr("vertex", v.join(" "));
        }
        if f.edge_stiffness != 0.0 || f.edge_damping != 0.0 {
            t = t.child(
                Tag::new("edge")
                    .attr("stiffness", f.edge_stiffness)
                    .attr("damping", f.edge_damping),
            );
        }
        if f.young > 0.0 {
            let mode = ["none", "bend", "stretch", "both"][f.elastic2d.min(3) as usize];
            t = t.child(
                Tag::new("elasticity")
                    .attr("young", f.young)
                    .attr("poisson", f.poisson)
                    .attr("thickness", f.thickness)
                    .attr("damping", f.damping)
                    .attr("elastic2d", mode),
            );
        }
        let c = f.contact;
        let mode = ["none", "narrow", "bvh", "sap", "auto"][ex.selfcollide.min(4) as usize];
        t = t.child(
            contact(Tag::new("contact"), &c)
                .attr("contype", c.contype)
                .attr("conaffinity", c.conaffinity)
                .attr("selfcollide", mode)
                .attr("internal", ex.internal)
                .attr("activelayers", ex.activelayers)
                .attr("passive", ex.passive),
        );
        deformable = deformable.child(t);
    }
    if !deformable.children.is_empty() {
        root = root.child(deformable);
    }
    let mut eq = Tag::new("equality");
    for e in &model.equalities {
        let t = match &e.kind {
            EqualityKind::Connect {
                body1,
                body2,
                anchor,
            } => Tag::new("connect")
                .attr("body1", body1)
                .opt("body2", body2.as_ref())
                .attr("anchor", vec3s(*anchor)),
            EqualityKind::ConnectSites { site1, site2 } => Tag::new("connect")
                .attr("site1", site1)
                .attr("site2", site2),
            EqualityKind::Weld {
                body1,
                body2,
                anchor,
            } => Tag::new("weld")
                .attr("body1", body1)
                .opt("body2", body2.as_ref())
                .attr("anchor", vec3s(*anchor)),
            EqualityKind::WeldSites { site1, site2 } => {
                Tag::new("weld").attr("site1", site1).attr("site2", site2)
            }
            EqualityKind::Joint {
                joint1,
                joint2,
                poly,
            } => Tag::new("joint")
                .attr("joint1", joint1)
                .opt("joint2", joint2.as_ref())
                .attr("polycoef", nums(poly)),
            EqualityKind::Tendon {
                tendon1,
                tendon2,
                poly,
            } => Tag::new("tendon")
                .attr("tendon1", tendon1)
                .opt("tendon2", tendon2.as_ref())
                .attr("polycoef", nums(poly)),
            EqualityKind::Flex { flex, kind, cell } => {
                let t = Tag::new(match kind {
                    1 => "flex",
                    2 => "flexvert",
                    _ => "flexstrain",
                })
                .attr("flex", flex);
                if *kind == 3 { t.attr("cell", nums(&cell.map(|c| c as f32))) } else { t }
            }
        };
        let t = if e.name.is_empty() {
            t
        } else {
            t.attr("name", &e.name)
        };
        eq = eq.child(t.attr("active", e.active));
    }
    if !eq.children.is_empty() {
        root = root.child(eq);
    }

    // Actuators: as <general> when not one of the plain kinds.
    let mut acts = Tag::new("actuator");
    for a in &model.actuators {
        let mut t = match &a.kind {
            ActuatorKind::Motor { gain } if *gain == 1.0 => Tag::new("motor"),
            ActuatorKind::Motor { gain } => Tag::new("general").attr("gainprm", gain),
            ActuatorKind::Position { kp, kv } => Tag::new("position").attr("kp", kp).attr("kv", kv),
            ActuatorKind::Velocity { kv } => Tag::new("velocity").attr("kv", kv),
            ActuatorKind::General(g) => {
                let mut t = Tag::new("general");
                t = match g.dynamics {
                    ActuatorDynamics::None => t,
                    ActuatorDynamics::Integrator => t.attr("dyntype", "integrator"),
                    ActuatorDynamics::Filter { tau } => {
                        t.attr("dyntype", "filter").attr("dynprm", tau)
                    }
                    ActuatorDynamics::FilterExact { tau } => {
                        t.attr("dyntype", "filterexact").attr("dynprm", tau)
                    }
                    ActuatorDynamics::Muscle {
                        tau_act,
                        tau_deact,
                        smoothing,
                    } => t
                        .attr("dyntype", "muscle")
                        .attr("dynprm", nums(&[tau_act, tau_deact, smoothing])),
                };
                let muscle = |p: &MuscleParams| {
                    nums(&[
                        p.range.0, p.range.1, p.force, p.scale, p.lmin, p.lmax, p.vmax, p.fpmax,
                        p.fvmax,
                    ])
                };
                t = match &g.gain {
                    ActuatorGain::Fixed(k) => t.attr("gaintype", "fixed").attr("gainprm", k),
                    ActuatorGain::Affine(k) => {
                        t.attr("gaintype", "affine").attr("gainprm", nums(k))
                    }
                    ActuatorGain::Muscle(p) => {
                        t.attr("gaintype", "muscle").attr("gainprm", muscle(p))
                    }
                };
                t = match &g.bias {
                    ActuatorBias::None => t.attr("biastype", "none"),
                    ActuatorBias::Affine(k) => {
                        t.attr("biastype", "affine").attr("biasprm", nums(k))
                    }
                    ActuatorBias::Muscle(p) => {
                        t.attr("biastype", "muscle").attr("biasprm", muscle(p))
                    }
                };
                if let Some((lo, hi)) = g.act_range {
                    t = t
                        .attr("actlimited", "true")
                        .attr("actrange", nums(&[lo, hi]));
                }
                if let Some((lo, hi)) = g.length_range {
                    t = t.attr("lengthrange", nums(&[lo, hi]));
                }
                t
            }
        };
        t.attrs.insert(0, ("name".into(), a.name.clone()));
        t = match &a.target {
            ActuatorTarget::Joint(j) => t.attr("joint", j).attr("gear", nums(&a.gear_full)),
            ActuatorTarget::JointInParent(j) => {
                t.attr("jointinparent", j).attr("gear", nums(&a.gear_full))
            }
            ActuatorTarget::SliderCrank { crank, slider, rod } => t
                .attr("cranksite", crank)
                .attr("slidersite", slider)
                .attr("cranklength", *rod)
                .attr("gear", a.gear),
            ActuatorTarget::Tendon(n) => t.attr("tendon", n).attr("gear", a.gear),
            ActuatorTarget::Site {
                site,
                refsite,
                gear,
            } => t
                .attr("site", site)
                .opt("refsite", refsite.as_ref())
                .attr("gear", nums(gear)),
            ActuatorTarget::Body(b) => t.attr("body", b).attr("gear", a.gear),
        };
        if let Some((lo, hi)) = a.ctrl_range {
            t = t
                .attr("ctrllimited", "true")
                .attr("ctrlrange", nums(&[lo, hi]));
        }
        if let Some((lo, hi)) = a.force_range {
            t = t
                .attr("forcelimited", "true")
                .attr("forcerange", nums(&[lo, hi]));
        }
        acts = acts.child(delay(t, &a.delay));
    }
    if !acts.children.is_empty() {
        root = root.child(acts);
    }

    // Sensors.
    let mut sensors = Tag::new("sensor");
    for s in &model.sensors {
        let frame = |tag: &'static str, o: &SensorObject| {
            let (ty, n) = object(o);
            Tag::new(tag).attr("objtype", ty).attr("objname", n)
        };
        let mut t = match &s.kind {
            SensorKind::JointPos(j) => Tag::new("jointpos").attr("joint", j),
            SensorKind::JointVel(j) => Tag::new("jointvel").attr("joint", j),
            SensorKind::BallQuat(j) => Tag::new("ballquat").attr("joint", j),
            SensorKind::BallAngVel(j) => Tag::new("ballangvel").attr("joint", j),
            SensorKind::ActuatorPos(a) => Tag::new("actuatorpos").attr("actuator", a),
            SensorKind::ActuatorVel(a) => Tag::new("actuatorvel").attr("actuator", a),
            SensorKind::ActuatorFrc(a) => Tag::new("actuatorfrc").attr("actuator", a),
            SensorKind::JointActuatorFrc(j) => Tag::new("jointactuatorfrc").attr("joint", j),
            SensorKind::TendonActuatorFrc(n) => Tag::new("tendonactuatorfrc").attr("tendon", n),
            SensorKind::JointLimitPos(j) => Tag::new("jointlimitpos").attr("joint", j),
            SensorKind::JointLimitVel(j) => Tag::new("jointlimitvel").attr("joint", j),
            SensorKind::JointLimitFrc(j) => Tag::new("jointlimitfrc").attr("joint", j),
            SensorKind::TendonLimitPos(n) => Tag::new("tendonlimitpos").attr("tendon", n),
            SensorKind::TendonLimitVel(n) => Tag::new("tendonlimitvel").attr("tendon", n),
            SensorKind::TendonLimitFrc(n) => Tag::new("tendonlimitfrc").attr("tendon", n),
            SensorKind::FramePos(o) => frame("framepos", o),
            SensorKind::FrameQuat(o) => frame("framequat", o),
            SensorKind::FrameXAxis(o) => frame("framexaxis", o),
            SensorKind::FrameYAxis(o) => frame("frameyaxis", o),
            SensorKind::FrameZAxis(o) => frame("framezaxis", o),
            SensorKind::FrameLinVel(o) => frame("framelinvel", o),
            SensorKind::FrameAngVel(o) => frame("frameangvel", o),
            SensorKind::FrameLinAcc(o) => frame("framelinacc", o),
            SensorKind::FrameAngAcc(o) => frame("frameangacc", o),
            SensorKind::SubtreeCom(b) => Tag::new("subtreecom").attr("body", b),
            SensorKind::SubtreeLinVel(b) => Tag::new("subtreelinvel").attr("body", b),
            SensorKind::SubtreeAngMom(b) => Tag::new("subtreeangmom").attr("body", b),
            SensorKind::Gyro(n) => Tag::new("gyro").attr("site", n),
            SensorKind::Velocimeter(n) => Tag::new("velocimeter").attr("site", n),
            SensorKind::Accelerometer(n) => Tag::new("accelerometer").attr("site", n),
            SensorKind::Touch(n) => Tag::new("touch").attr("site", n),
            SensorKind::Force(n) => Tag::new("force").attr("site", n),
            SensorKind::Torque(n) => Tag::new("torque").attr("site", n),
            SensorKind::Rangefinder(n) => Tag::new("rangefinder").attr("site", n),
            SensorKind::Magnetometer(n) => Tag::new("magnetometer").attr("site", n),
            SensorKind::CamProjection { site, camera } => Tag::new("camprojection")
                .attr("site", site)
                .attr("camera", camera),
            SensorKind::TendonPos(n) => Tag::new("tendonpos").attr("tendon", n),
            SensorKind::TendonVel(n) => Tag::new("tendonvel").attr("tendon", n),
            SensorKind::User { dim } => Tag::new("user").attr("dim", dim),
            SensorKind::InsideSite { object: o, site } => {
                let (ty, n) = object(o);
                Tag::new("insidesite")
                    .attr("objtype", ty)
                    .attr("objname", n)
                    .attr("site", site)
            }
            SensorKind::GeomDist { from, to } => {
                geom_set(geom_set(Tag::new("geomdist"), 1, from), 2, to)
            }
            SensorKind::GeomNormal { from, to } => {
                geom_set(geom_set(Tag::new("geomnormal"), 1, from), 2, to)
            }
            SensorKind::GeomFromTo { from, to } => {
                geom_set(geom_set(Tag::new("geomfromto"), 1, from), 2, to)
            }
            SensorKind::EnergyPotential => Tag::new("e_potential"),
            SensorKind::EnergyKinetic => Tag::new("e_kinetic"),
            SensorKind::Clock => Tag::new("clock"),
            SensorKind::Tactile { geom, mesh, .. } => {
                Tag::new("tactile").attr("geom", geom).attr("mesh", mesh)
            }
            SensorKind::Contact(c) => {
                let names = [
                    "found", "force", "torque", "dist", "pos", "normal", "tangent",
                ];
                let data: Vec<&str> = names
                    .iter()
                    .zip(c.data)
                    .filter(|(_, on)| *on)
                    .map(|(n, _)| *n)
                    .collect();
                let reduce = match c.reduce {
                    ContactReduce::None => "none",
                    ContactReduce::MinDist => "mindist",
                    ContactReduce::MaxForce => "maxforce",
                    ContactReduce::NetForce => "netforce",
                };
                Tag::new("contact")
                    .opt("geom1", c.geom1.as_ref())
                    .opt("geom2", c.geom2.as_ref())
                    .opt("body1", c.body1.as_ref())
                    .opt("body2", c.body2.as_ref())
                    .opt("subtree1", c.subtree1.as_ref())
                    .opt("subtree2", c.subtree2.as_ref())
                    .opt("site", c.site.as_ref())
                    .attr("num", c.num)
                    .attr("data", data.join(" "))
                    .attr("reduce", reduce)
            }
        };
        t.attrs.insert(0, ("name".into(), s.name.clone()));
        if let Some(r) = &s.reference {
            let (ty, n) = object(r);
            t = t.attr("reftype", ty).attr("refname", n);
        }
        if s.cutoff > 0.0 {
            t = t.attr("cutoff", s.cutoff);
        }
        sensors = sensors.child(delay(t, &s.delay));
    }
    if !sensors.children.is_empty() {
        root = root.child(sensors);
    }

    // Keyframes.
    let mut keys = Tag::new("keyframe");
    for k in &model.keyframes {
        let mut t = Tag::new("key").attr("name", &k.name).attr("time", k.time);
        for (n, v) in [
            ("qpos", &k.qpos),
            ("qvel", &k.qvel),
            ("ctrl", &k.ctrl),
            ("act", &k.act),
            ("mpos", &k.mpos),
            ("mquat", &k.mquat),
        ] {
            if !v.is_empty() {
                t = t.attr(n, nums(v));
            }
        }
        keys = keys.child(t);
    }
    if !keys.children.is_empty() {
        root = root.child(keys);
    }

    let mut xml = String::new();
    root.write(&mut xml, 0);
    MjcfExport { xml, files }
}
