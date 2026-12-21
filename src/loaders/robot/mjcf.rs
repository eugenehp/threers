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
    let root = super::document::parse(text)?;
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
    /// `inertiafromgeom`: `Some(true)` always, `Some(false)` never, `None`
    /// ("auto") for bodies with no `<inertial>`.
    inertiafromgeom: Option<bool>,
    /// The geom groups that count toward a body's mass.
    inertiagrouprange: (i64, i64),
    boundmass: f64,
    boundinertia: f64,
    balanceinertia: bool,
    alignfree: bool,
    fitaabb: bool,
}

/// One default class: its parent and, per element kind, its attributes.
struct Class {
    parent: Option<String>,
    attrs: HashMap<String, Attrs>,
    /// Its actuator defaults as written: all of them set up one actuator.
    actuators: Vec<(String, Attrs)>,
    /// An attached file's `main`: nothing is below it but MuJoCo's own
    /// defaults.
    root: bool,
}

struct Ctx<'a> {
    compiler: Compiler,
    classes: HashMap<String, Class>,
    meshes: HashMap<String, Arc<BufferGeometry>>,
    /// `<extension>` plugin instances: name to (plugin, config).
    plugin_instances: HashMap<String, (String, HashMap<String, String>)>,
    /// Each mesh as its file gives it, for the simulator's own processing.
    mesh_sources: HashMap<String, Arc<super::MeshSource>>,
    hfields: HashMap<String, Arc<RobotHeightField>>,
    materials: HashMap<String, [f32; 4]>,
    /// The `<flexcomp>`s and the places of attached flexes in the file's
    /// order, and the place in it of each flex read (`None`: before all).
    flex_order: Vec<(*const Element, Option<String>)>,
    flex_place: std::cell::RefCell<Vec<Option<usize>>>,
    /// Sites that are meshes.
    mesh_sites: std::cell::RefCell<Vec<String>>,
    /// The gauges of named elements in scaled frames, by `kind:name`, and
    /// whether each is a slide joint.
    gauged: std::cell::RefCell<HashMap<String, (super::gauge::Gauge, bool)>>,
    /// The scaled frames around each named element, by `kind:name`.
    chains: std::cell::RefCell<HashMap<String, Vec<(usize, super::gauge::Gauge)>>>,
    /// Identities for scaled frames.
    frame_ids: std::cell::Cell<usize>,
    /// The names of slide joints, and of free joints.
    slides: std::cell::RefCell<std::collections::HashSet<String>>,
    frees: std::cell::RefCell<std::collections::HashSet<String>>,
    /// The scales of keyframe controls and activations, by actuator
    /// (`ctrlscales_`, `actscale_`): each actuator's control count and
    /// factors, and its activation count and factor.
    actscales: std::cell::RefCell<Vec<(Vec<f64>, usize, f64)>>,
    /// The frames scaled bodies stand in, by name, for their keyframes.
    body_frames: std::cell::RefCell<HashMap<String, [f64; 7]>>,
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
    let root = super::attach::expand(root, assets, 0, &|text, assets| {
        let e = super::document::parse(text)?;
        expand_includes(&e, assets, 0)
    })?;
    from_expanded(&root, assets)
}

/// The model of a document whose includes, attachments and replicates are
/// done.
pub(super) fn from_expanded(
    root: &Element,
    assets: &dyn AssetResolver,
) -> Result<RobotModel, RobotLoadError> {
    let mut model = RobotModel {
        name: root.attributes.get("model").cloned().unwrap_or_default(),
        ..Default::default()
    };

    warn_unmodelled(root, &mut model);
    body_references(root, &mut model.fuse_referenced);

    let mut compiler = Compiler {
        degrees: true,
        eulerseq: "xyz".into(),
        meshdir: String::new(),
        texturedir: String::new(),
        autolimits: true,
        inertiafromgeom: None,
        inertiagrouprange: (0, 5),
        boundmass: 0.0,
        boundinertia: 0.0,
        balanceinertia: false,
        alignfree: false,
        fitaabb: false,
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
        if let Some(a) = c.attributes.get("inertiafromgeom") {
            compiler.inertiafromgeom = match a.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        }
        if let Some(r) = c.attributes.get("inertiagrouprange") {
            let v = floats(r)?;
            if v.len() >= 2 {
                compiler.inertiagrouprange = (v[0] as i64, v[1] as i64);
            }
        }
        if let Some(m) = c.attributes.get("boundmass") {
            compiler.boundmass = doubles(m)?.first().copied().unwrap_or(0.0);
        }
        if let Some(m) = c.attributes.get("boundinertia") {
            compiler.boundinertia = doubles(m)?.first().copied().unwrap_or(0.0);
        }
        for (key, to) in [
            ("balanceinertia", &mut compiler.balanceinertia),
            ("alignfree", &mut compiler.alignfree),
            ("fitaabb", &mut compiler.fitaabb),
            ("discardvisual", &mut model.discardvisual),
            ("fusestatic", &mut model.fusestatic),
        ] {
            if let Some(v) = c.attributes.get(key) {
                *to = v == "true";
            }
        }
        if let Some(m) = c.attributes.get("settotalmass") {
            model.settotalmass = doubles(m)?.first().copied().unwrap_or(0.0).max(0.0);
        }
    }
    let mut ctx = Ctx {
        compiler,
        classes: HashMap::new(),
        meshes: HashMap::new(),
        plugin_instances: HashMap::new(),
        mesh_sources: HashMap::new(),
        hfields: HashMap::new(),
        materials: HashMap::new(),
        flex_order: Vec::new(),
        flex_place: Default::default(),
        mesh_sites: Default::default(),
        gauged: Default::default(),
        chains: Default::default(),
        frame_ids: Default::default(),
        slides: Default::default(),
        frees: Default::default(),
        actscales: Default::default(),
        body_frames: Default::default(),
        assets,
    };
    for d in root.find_children("default") {
        read_default(d, None, &mut ctx.classes);
    }
    // `<extension>` plugin instances and their configuration.
    for ext in root.find_children("extension") {
        for p in ext.find_children("plugin") {
            let plugin = p.attributes.get("plugin").cloned().unwrap_or_default();
            for inst in p.find_children("instance") {
                let Some(name) = inst.attributes.get("name") else {
                    continue;
                };
                let mut config = HashMap::new();
                for c in inst.find_children("config") {
                    if let (Some(k), Some(v)) = (c.attributes.get("key"), c.attributes.get("value"))
                    {
                        config.insert(k.clone(), v.clone());
                    }
                }
                // An attached model's does not replace one there is.
                ctx.plugin_instances
                    .entry(name.clone())
                    .or_insert((plugin.clone(), config));
            }
        }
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
    for c in root.find_children("compiler") {
        for l in c.find_children("lengthrange") {
            read_length_range(l, &mut model.options.length_range)?;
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
    // Flexes are numbered as the file has them, whatever their bodies.
    fn flexcomps(e: &Element, out: &mut Vec<(*const Element, Option<String>)>) {
        for c in &e.children {
            match c.name.as_str() {
                "flexcomp" => out.push((c, None)),
                super::attach::FLEX_PLACE => out.push((c, c.attributes.get("name").cloned())),
                "body" => flexcomps(c, out),
                _ => {}
            }
        }
    }
    for w in &worlds {
        flexcomps(w, &mut ctx.flex_order);
    }
    for w in &worlds {
        // The world's own geoms: a fixed body, when there are any.
        // The world's own geoms and sites: a fixed body, when there are any.
        let geoms = body_geoms(w, "main", &ctx, &mut model, &mut Vec::new())?;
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
            // An earlier `<worldbody>`'s bodies (an included file's) come
            // before this one's.
            let before = (0..model.bodies.len())
                .filter(|&i| i != world && model.bodies[i].parent.is_none())
                .count();
            let first = model.flexes.len();
            read_flexcomps(w, world, "main", &ctx, &mut model)?;
            for f in &mut model.flexes[first..] {
                if let Some(x) = f.exact.as_deref_mut() {
                    x.bodies_before += before;
                }
            }
        }
        for b in w.find_children("body") {
            read_body(b, None, "main", &ctx, &mut model)?;
        }
    }

    {
        let mut places = ctx.flex_place.borrow_mut();
        let mut order = places.clone().into_iter();
        model.flexes.sort_by_cached_key(|_| order.next());
        places.sort();
    }

    for c in root.find_children("contact") {
        for e in c.find_children("exclude") {
            let get = |k: &str| e.attributes.get(k).and_then(|n| model.body(n));
            match (get("body1"), get("body2")) {
                (Some(a), Some(b)) => model.excluded_pairs.push((a, b)),
                // A flexcomp's own bodies exist once the model is compiled.
                (a, b)
                    if [(a, "body1"), (b, "body2")].iter().all(|(i, k)| {
                        i.is_some()
                            || e.attributes.get(*k).is_some_and(|n| {
                                model
                                    .flexes
                                    .iter()
                                    .any(|f| super::attach::flexcomp_makes(&f.name, n))
                            })
                    }) =>
                {
                    let name = |k: &str| e.attributes[k].clone();
                    model.excluded_names.push((name("body1"), name("body2")));
                }
                _ => {
                    return Err(RobotLoadError::Invalid(format!(
                        "<exclude> names a body that is not defined: {:?}",
                        e.attributes
                    )));
                }
            }
        }
        for p in c.find_children("pair") {
            let mut a = ctx.resolve(p, "pair", "main");
            gauge_pair(&mut a, &ctx);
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
            let srf = fill("solreffriction", &[0.0, 0.0])?;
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
                adhesion: one("adhesion", 0.0)?,
                solref: [sr[0], sr[1]],
                solimp: [si[0], si[1], si[2], si[3], si[4]],
                solreffriction: [srf[0], srf[1]],
                exact: Exact::of(lone(&a)),
            });
        }
    }
    for a in root.find_children("actuator") {
        // The tendons' gauges, which the actuators on them take.
        for t in root.find_children("tendon") {
            for (k, e) in t.children.iter().enumerate() {
                let (g, linear) = tendon_gauge(e, &ctx);
                if !g.is_identity() {
                    let name = e
                        .attributes
                        .get("name")
                        .cloned()
                        .unwrap_or_else(|| format!("tendon{k}"));
                    ctx.gauged
                        .borrow_mut()
                        .insert(format!("tendon:{name}"), (g, linear));
                }
            }
        }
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
            // One that came with an attachment finds its numbers on the
            // elements they were given for.
            let exact = match key.attributes.get("key:pending") {
                Some(id) => pending_key(id, key, &worlds, root, &model)?,
                None => {
                    let exact = |name: &str| {
                        key.attributes
                            .get(name)
                            .map_or(Ok(Vec::new()), |v| doubles(v))
                    };
                    super::KeyframeExact {
                        time: exact("time")?.first().copied().unwrap_or(0.0),
                        qpos: exact("qpos")?,
                        qvel: exact("qvel")?,
                        ctrl: exact("ctrl")?,
                        act: exact("act")?,
                        mpos: exact("mpos")?,
                        mquat: exact("mquat")?,
                        ..Default::default()
                    }
                }
            };
            model.keyframes.push(RobotKeyframe {
                exact: Some(Box::new(exact)),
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
                plastic: key
                    .attributes
                    .get("plastic")
                    .map(|v| {
                        v.split_whitespace()
                            .filter_map(|t| t.parse().ok())
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        }
    }
    for s in root.find_children("sensor") {
        read_sensors(
            s,
            &ctx.plugin_instances,
            &ctx.mesh_sources,
            &ctx.gauged.borrow(),
            &mut model,
        );
    }
    for t in root
        .find_children("custom")
        .into_iter()
        .flat_map(|c| c.find_children("tuple"))
    {
        for e in t.find_children("element") {
            if e.attributes.get("objtype").is_some_and(|t| t == "geom") {
                model
                    .tuple_geoms
                    .extend(e.attributes.get("objname").cloned());
            }
        }
    }
    // A zone a mesh makes.
    for s in &model.sensors {
        let dist_site =
            |g: &GeomSet| matches!(g, GeomSet::Site(n) if ctx.mesh_sites.borrow().contains(n));
        let on_mesh = match &s.kind {
            SensorKind::Touch(n) | SensorKind::InsideSite { site: n, .. } => {
                ctx.mesh_sites.borrow().contains(n)
            }
            SensorKind::GeomDist { from, to }
            | SensorKind::GeomNormal { from, to }
            | SensorKind::GeomFromTo { from, to } => dist_site(from) || dist_site(to),
            _ => false,
        };
        if on_mesh {
            let line = format!(
                "MJCF: sensor {:?} is on a mesh site whose mesh is not available",
                s.name
            );
            model.refuse(line);
            break;
        }
    }
    for d in root.find_children("deformable") {
        for e in &d.children {
            if e.name == "skin" {
                if let Some(skin) = read_skin(e, &ctx, &mut model)? {
                    model.skins.push(skin);
                }
            } else if e.name == "flex" {
                read_raw_flex(e, &ctx, &mut model)?;
            } else {
                model.warn_once(format!("MJCF: ignored deformable <{}>", e.name));
            }
        }
    }
    // The deprecated global `ipc` flag is that of every flex IPC takes.
    let flag = root
        .find_children("option")
        .into_iter()
        .filter_map(|o| o.find_child("flag")?.attributes.get("ipc"))
        .next_back();
    if flag.is_some_and(|v| v == "enable") {
        for f in &mut model.flexes {
            if let Some(ex) = f.exact.as_deref_mut() {
                ex.ipc |=
                    ex.dof >= 3 || f.dim == 2 || (f.dim == 1 && ex.radius > 0.0 && ex.section == 0);
            }
        }
    }
    // A flex's edge equality is whichever `<equality>` names it first
    // (`flex_edgeequality`).
    let named: Vec<(String, u8)> = model
        .equalities
        .iter()
        .filter_map(|e| match &e.kind {
            EqualityKind::Flex { flex, kind, .. } => Some((flex.clone(), *kind)),
            _ => None,
        })
        .collect();
    for f in &mut model.flexes {
        if let Some((_, kind)) = named.iter().find(|(n, _)| *n == f.name)
            && let Some(ex) = f.exact.as_deref_mut()
        {
            if ex.rigid || (ex.raw_bodies.len() == 1 && !f.points.is_empty()) {
                return Err(RobotLoadError::Invalid(format!(
                    "rigid flex {:?} in equality constraint",
                    f.name
                )));
            }
            ex.edge_equality = *kind;
            ex.explicit_eq = true;
            f.edge_equality = *kind == 1;
        }
    }
    // Keyframes in the units of the compiled model (`ScaleKeyframe`): a
    // slide's coordinate by its stretch, a free body posed in the world by
    // its frame's gauge about the frame.
    {
        use super::gauge::Gauge;
        let gauged = ctx.gauged.borrow();
        let frames = ctx.body_frames.borrow();
        if !gauged.is_empty() {
            let (mut q, mut v) = (0, 0);
            let mut fix: Vec<(usize, usize, Option<f64>, Option<([f64; 7], Gauge)>)> = Vec::new();
            for b in &model.bodies {
                for j in &b.joints {
                    let (nq, nv) = match j.kind {
                        RobotJointKind::Free => (7, 6),
                        RobotJointKind::Ball => (4, 3),
                        _ => (1, 1),
                    };
                    match j.kind {
                        RobotJointKind::Slide => {
                            if let Some((g, true)) = gauged.get(&format!("joint:{}", j.name)) {
                                fix.push((q, v, Some(g.shape), None));
                            }
                        }
                        RobotJointKind::Free => {
                            if let (Some((g, _)), Some(fr)) =
                                (gauged.get(&format!("body:{}", b.name)), frames.get(&b.name))
                            {
                                fix.push((q, v, None, Some((*fr, *g))));
                            }
                        }
                        _ => {}
                    }
                    q += nq;
                    v += nv;
                }
            }
            let scale_vec = |x: &mut [f64], fr: &[f64; 7], g: &Gauge, point: bool| {
                let quat = [fr[3], fr[4], fr[5], fr[6]];
                let neg = [quat[0], -quat[1], -quat[2], -quat[3]];
                let local = [0, 1, 2].map(|i| x[i] - if point { fr[i] } else { 0.0 });
                let mut r = rot_vec_quat(local, neg);
                for c in &mut r {
                    *c *= g.shape;
                }
                let back = rot_vec_quat(r, quat);
                for i in 0..3 {
                    x[i] = back[i] + if point { fr[i] } else { 0.0 };
                }
            };
            for k in &mut model.keyframes {
                let mut ex = k.exact.as_deref().map_or_else(
                    || {
                        (
                            k.qpos.iter().map(|&x| x as f64).collect::<Vec<_>>(),
                            k.qvel.iter().map(|&x| x as f64).collect::<Vec<_>>(),
                        )
                    },
                    |e| (e.qpos.clone(), e.qvel.clone()),
                );
                for (qa, va, f, free) in &fix {
                    if let Some(f) = f {
                        if let Some(x) = ex.0.get_mut(*qa) {
                            *x *= f;
                        }
                        if let Some(x) = ex.1.get_mut(*va) {
                            *x *= f;
                        }
                    }
                    if let Some((fr, g)) = free {
                        if ex.0.len() >= qa + 3 {
                            scale_vec(&mut ex.0[*qa..qa + 3], fr, g, true);
                        }
                        if ex.1.len() >= va + 3 {
                            scale_vec(&mut ex.1[*va..va + 3], fr, g, false);
                        }
                    }
                }
                k.qpos = ex.0.iter().map(|&x| x as f32).collect();
                k.qvel = ex.1.iter().map(|&x| x as f32).collect();
                // Controls and activations by their actuators' input factors.
                let scales = ctx.actscales.borrow();
                let (mut ctrl, mut act) = k.exact.as_deref().map_or_else(
                    || {
                        (
                            k.ctrl.iter().map(|&x| x as f64).collect::<Vec<_>>(),
                            k.act.iter().map(|&x| x as f64).collect::<Vec<_>>(),
                        )
                    },
                    |e| (e.ctrl.clone(), e.act.clone()),
                );
                let (mut ci, mut ai) = (0, 0);
                for (cf, na, af) in scales.iter() {
                    for f in cf {
                        if let Some(x) = ctrl.get_mut(ci) {
                            *x *= f;
                        }
                        ci += 1;
                    }
                    for _ in 0..*na {
                        if let Some(x) = act.get_mut(ai) {
                            *x *= af;
                        }
                        ai += 1;
                    }
                }
                k.ctrl = ctrl.iter().map(|&x| x as f32).collect();
                k.act = act.iter().map(|&x| x as f32).collect();
                let e = k.exact.get_or_insert_with(Default::default);
                e.qpos = ex.0;
                e.qvel = ex.1;
                e.ctrl = ctrl;
                e.act = act;
            }
        }
    }
    Ok(model)
}

/// The numbers of the keyframe stored on the elements under `id`
/// (`super::attach`), each with the joint, body or actuator it is for.
fn pending_key(
    id: &str,
    key: &Element,
    worlds: &[Element],
    root: &Element,
    model: &RobotModel,
) -> Result<super::KeyframeExact, RobotLoadError> {
    let mut out = super::KeyframeExact {
        time: match key.attributes.get("time") {
            Some(t) => doubles(t)?.first().copied().unwrap_or(0.0),
            None => 0.0,
        },
        ..Default::default()
    };
    // The bodies as they were read: a body, then its children.
    fn bodies<'e>(e: &'e Element, out: &mut Vec<&'e Element>) {
        for b in e.find_children("body") {
            out.push(b);
            bodies(b, out);
        }
    }
    let mut elements = Vec::new();
    for w in worlds {
        bodies(w, &mut elements);
    }
    let read = model
        .bodies
        .iter()
        .filter(|b| !(b.parent.is_none() && b.name == "world" && b.joints.is_empty()));
    let get = |e: &Element, what: &str| -> Result<Vec<f64>, RobotLoadError> {
        e.attributes
            .get(&super::attach::key_attr(id, what))
            .map_or(Ok(Vec::new()), |v| doubles(v))
    };
    for (body, e) in read.zip(elements) {
        let joints = e
            .children
            .iter()
            .filter(|c| matches!(c.name.as_str(), "joint" | "freejoint"));
        for (j, e) in body.joints.iter().zip(joints) {
            let (qpos, qvel) = (get(e, "qpos")?, get(e, "qvel")?);
            if !qpos.is_empty() || !qvel.is_empty() {
                out.joints.push((j.name.clone(), qpos, qvel));
            }
        }
        let (mpos, mquat) = (get(e, "mpos")?, get(e, "mquat")?);
        if !mpos.is_empty() || !mquat.is_empty() {
            out.mocap.push((body.name.clone(), mpos, mquat));
        }
    }
    let mut k = 0;
    for a in root.find_children("actuator") {
        for e in &a.children {
            let ctrl = get(e, "ctrl")?;
            if !ctrl.is_empty() {
                out.actuators.push((k, ctrl));
            }
            k += 1;
        }
    }
    Ok(out)
}

/// A raw `<deformable><flex>` (`mjXReader::OneFlex`): elements over
/// vertices on bodies already in the model — one body per vertex, or one
/// body holding them all (a rigid flex); without `vertex`, each vertex
/// is its body's origin. MuJoCo reads these before the bodies' flexcomps,
/// so they come first; an attached model's where it was attached.
fn read_raw_flex(e: &Element, ctx: &Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    let a = &ctx.resolve(e, "flex", "main");
    let name = a.get("name").cloned().unwrap_or_default();
    let dim = a
        .get("dim")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(2usize);
    if !(1..=3).contains(&dim) {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: dim must be 1, 2 or 3"
        )));
    }
    let body_list = |key: &str| -> Result<Vec<usize>, RobotLoadError> {
        a.get(key)
            .map(|v| v.split_whitespace().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|n| {
                model
                    .bodies
                    .iter()
                    .position(|b| b.name == n)
                    .ok_or_else(|| {
                        RobotLoadError::Invalid(format!("flex {name:?}: unknown body {n:?}"))
                    })
            })
            .collect()
    };
    let bodies = body_list("body")?;
    // Interpolated (`node`, `dof`, `cellcount`): the vertices ride a grid
    // of node bodies.
    let nodes = body_list("node")?;
    let order = match a.get("dof").map(String::as_str) {
        Some("trilinear") => 1,
        Some("quadratic") => 2,
        _ => 0,
    };
    let cellcount: [i32; 3] = match a.get("cellcount") {
        Some(v) => {
            let c = floats(v)?;
            [0, 1, 2].map(|i| c.get(i).copied().unwrap_or(1.0) as i32)
        }
        None => [1, 1, 1],
    };
    if !nodes.is_empty() {
        if order == 0 {
            return Err(RobotLoadError::Invalid(format!(
                "flex {name:?}: Interpolation order must be explicitly specified (dof is missing)"
            )));
        }
        if cellcount.iter().any(|&c| c == 0) {
            return Err(RobotLoadError::Invalid(format!(
                "flex {name:?}: cellcount cannot be 0 in any dimension when interpolation order > 0"
            )));
        }
        let expected: i32 = cellcount.iter().map(|&c| c * order + 1).product();
        if nodes.len() as i32 != expected {
            return Err(RobotLoadError::Invalid(format!(
                "flex {name:?}: number of nodes ({}) does not match cellcount and dof expected ({expected})",
                nodes.len()
            )));
        }
        let contact = ctx.flex_part(e, "contact", "main");
        let selfc = contact.get("selfcollide").map(String::as_str);
        if selfc != Some("none") {
            return Err(RobotLoadError::Invalid(format!(
                "flex {name:?}: trilinear interpolation cannot do self-collision"
            )));
        }
        if contact.get("internal").is_some_and(|v| v == "true") {
            return Err(RobotLoadError::Invalid(format!(
                "flex {name:?}: trilinear interpolation cannot do internal collisions"
            )));
        }
    }
    let nodecoord: Vec<f64> = a
        .get("nodecoord")
        .map(|v| {
            v.split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    let vertex: Vec<f64> = a
        .get("vertex")
        .map(|v| {
            v.split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    let elem: Vec<usize> = a
        .get("element")
        .map(|v| {
            v.split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    if elem.is_empty() || elem.len() % (dim + 1) != 0 {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: elem size must be a nonzero multiple of (dim+1)"
        )));
    }
    if bodies.is_empty() {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: vertbody is empty"
        )));
    }
    if vertex.len() % 3 != 0 {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: vert size must be a multiple of 3"
        )));
    }
    let nvert = if vertex.is_empty() {
        bodies.len()
    } else {
        vertex.len() / 3
    };
    if !vertex.is_empty() && bodies.len() != 1 && bodies.len() != nvert {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: vertbody size must be 1 or nvert"
        )));
    }
    if nvert < dim + 1 {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: not enough vertices"
        )));
    }
    if elem.iter().any(|&v| v >= nvert) {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: elem vertex id out of range"
        )));
    }
    let points: Vec<[f64; 3]> = if vertex.is_empty() {
        vec![[0.0; 3]; nvert]
    } else {
        vertex.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
    };
    let edge = ctx.flex_part(e, "edge", "main");
    if dim > 1
        && edge
            .get("stiffness")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
            != 0.0
    {
        return Err(RobotLoadError::Invalid(format!(
            "flex {name:?}: edge stiffness only available for dim=1"
        )));
    }
    let elasticity = ctx.flex_part(e, "elasticity", "main");
    let contact_attrs = ctx.flex_part(e, "contact", "main");
    let one = |m: &HashMap<String, String>, key: &str, d: f32| -> f32 {
        m.get(key)
            .and_then(|v| v.split_whitespace().next()?.parse().ok())
            .unwrap_or(d)
    };
    let contact = geom_contact(
        &contact_attrs,
        one(&contact_attrs, "contype", 1.0) as i64,
        one(&contact_attrs, "conaffinity", 1.0) as i64,
    )?;
    // No pose, no scale: the points are as given.
    let mut attrs = a.clone();
    for k in [
        "pos",
        "quat",
        "euler",
        "axisangle",
        "xyaxes",
        "zaxis",
        "scale",
        "dof",
    ] {
        attrs.remove(k);
    }
    let mut ex = flex_exact(
        &attrs,
        &edge,
        &elasticity,
        &contact_attrs,
        ctx,
        dim,
        &[1, 1, 1],
        "mesh",
        Some(points.clone()),
    )
    .ok_or_else(|| RobotLoadError::Invalid(format!("flex {name:?} could not be read")))?;
    ex.direct = false;
    ex.dof = 0;
    ex.rigid = false;
    ex.edge_equality = 0;
    ex.raw_bodies = bodies;
    if dim == 2 {
        let ids: Option<Vec<usize>> = a.get("elemtexcoord").map(|v| {
            v.split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect()
        });
        let uv = a
            .get("texcoord")
            .map(|v| floats(v))
            .transpose()?
            .unwrap_or_default();
        let refuse = |what: &str| Err(RobotLoadError::Invalid(format!("flex {name:?}: {what}")));
        if uv.len() % 2 != 0 {
            return refuse("texcoord size must be even");
        }
        if uv.is_empty() && ids.is_some() {
            return refuse("elemtexcoord requires texcoord");
        }
        if !uv.is_empty() && uv.len() != 2 * nvert && ids.is_none() {
            return refuse("two texture coordinates per vertex expected");
        }
        if let Some(ids) = &ids {
            if ids.len() != elem.len() {
                return refuse("elemtexcoord size must be (dim+1)*nelem");
            }
            if ids.iter().any(|&t| t >= uv.len() / 2) {
                return refuse("elemtexcoord index out of range");
            }
        }
        if !uv.is_empty() {
            ex.texcoord = uv.as_chunks::<2>().0.to_vec();
            ex.elemtexcoord = ids.unwrap_or_else(|| elem.clone());
        }
    }
    if !nodes.is_empty() {
        if elasticity
            .get("yield")
            .is_some_and(|v| v.split_whitespace().count() == 1)
            && elasticity.get("elastic2d").is_none_or(|v| v == "none")
        {
            ex.stressyield[1] = 0.0;
        }
        ex.dof = if order == 1 { 3 } else { 4 };
        ex.cellcount = cellcount;
        ex.raw_node = nodecoord
            .chunks_exact(3)
            .map(|c| [c[0], c[1], c[2]])
            .collect();
        ex.raw_nodes = nodes;
    }
    let place = e.attributes.get(super::attach::FLEX_PLACE).and_then(|p| {
        ctx.flex_order
            .iter()
            .position(|(_, name)| name.as_ref() == Some(p))
    });
    let mut places = ctx.flex_place.borrow_mut();
    let at = places.partition_point(|x| *x <= place);
    places.insert(at, place);
    model.flexes.insert(
        at,
        RobotFlex {
            name,
            body: 0,
            dim,
            points: points
                .iter()
                .map(|p| Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32))
                .collect(),
            elements: elem.chunks_exact(dim + 1).map(|c| c.to_vec()).collect(),
            pinned: Vec::new(),
            mass: 0.0,
            radius: one(a, "radius", 0.005),
            edge_equality: false,
            edge_stiffness: one(&edge, "stiffness", 0.0),
            edge_damping: one(&edge, "damping", 0.0),
            young: one(&elasticity, "young", 0.0),
            poisson: one(&elasticity, "poisson", 0.0),
            thickness: one(&elasticity, "thickness", -1.0),
            damping: one(&elasticity, "damping", 0.0),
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
            exact: Some(ex),
        },
    );
    Ok(())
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
            let inc = super::document::parse(&text).map_err(|err| match err {
                RobotLoadError::Xml(what) => RobotLoadError::Xml(format!("{file}: {what}")),
                other => other,
            })?;
            let inc = expand_includes(&inc, assets, depth + 1)?;
            out.children.extend(inc.children);
        } else {
            out.children.push(expand_includes(c, assets, depth)?);
        }
    }
    Ok(out)
}

/// The actuator elements, which share one set of defaults.
const ACTUATORS: [&str; 13] = [
    "general",
    "motor",
    "position",
    "velocity",
    "intvelocity",
    "damper",
    "cylinder",
    "muscle",
    "adhesion",
    "pid",
    "orientation",
    "dcmotor",
    "plugin",
];

/// `from` written over `to`. An attribute that may be given in part leaves
/// the numbers it does not give (`ReadAttr` without `exact`).
fn overlay(to: &mut Attrs, from: &Attrs) {
    const PARTIAL: [&str; 25] = [
        "biasprm",
        "damping",
        "dynprm",
        "fluidcoef",
        "friction",
        "gainprm",
        "gear",
        "interval",
        "size",
        "solimp",
        "solimpfriction",
        "solimplimit",
        "solref",
        "solreffriction",
        "solreflimit",
        "stiffness",
        "surfacevel",
        "polycoef",
        "motorconst",
        "nominal",
        "saturation",
        "cogging",
        "controller",
        "thermal",
        "lugre",
    ];
    for (k, v) in from {
        let mut v = v.clone();
        if PARTIAL.contains(&k.as_str())
            && let Some(old) = to.get(k)
        {
            for t in old.split_whitespace().skip(v.split_whitespace().count()) {
                v.push(' ');
                v.push_str(t);
            }
        }
        to.insert(k.clone(), v);
    }
}

/// What an actuator default or element sets: what every kind shares, and
/// what makes up its own kind's control, per class.
#[derive(Clone)]
struct ActuatorSlot {
    tag: String,
    control: Attrs,
    shared: Attrs,
}

impl ActuatorSlot {
    /// Reads an element over it; `above` are the classes over this one,
    /// nearest last (`mjXReader::OneActuator`).
    fn read(&mut self, above: &[ActuatorSlot], tag: &str, given: &Attrs) -> Result<(), String> {
        const CONTROL: [&str; 42] = [
            "kp",
            "kv",
            "dampratio",
            "timeconst",
            "inheritrange",
            "input",
            "ki",
            "imax",
            "slewmax",
            "bias",
            "area",
            "diameter",
            "tausmooth",
            "range",
            "force",
            "scale",
            "lmin",
            "lmax",
            "vmax",
            "fpmax",
            "fvmax",
            "gain",
            "motorconst",
            "resistance",
            "nominal",
            "saturation",
            "inductance",
            "cogging",
            "controller",
            "thermal",
            "lugre",
            "dyntype",
            "gaintype",
            "biastype",
            "dynprm",
            "gainprm",
            "biasprm",
            "actdim",
            "actearly",
            "actlimited",
            "plugin",
            "instance",
        ];
        let mut given = given.clone();
        // Another name of the position setpoint's range.
        if tag == "pid"
            && let Some(r) = given.remove("posrange")
        {
            given.insert("ctrlrange".into(), r);
        }
        let (own, shared): (Attrs, Attrs) = given
            .into_iter()
            .partition(|(k, _)| CONTROL.contains(&k.as_str()));
        let plain = |t: &str| matches!(t, "general" | "plugin");
        let mut control = if plain(tag) {
            self.as_general(tag)?
        } else {
            match std::iter::once(&*self)
                .chain(above.iter().rev())
                .find_map(|s| s.start(tag))
            {
                Some(c) => c?,
                None => Attrs::new(),
            }
        };
        // Either gives the damping.
        if own.contains_key("kv") || own.contains_key("dampratio") {
            control.remove("kv");
            control.remove("dampratio");
        }
        // Either gives the setpoint's range.
        let ranged = match tag {
            "position" | "pid" => Some("ctrlrange"),
            "intvelocity" => Some("actrange"),
            _ => None,
        };
        overlay(&mut self.shared, &shared);
        if let Some(r) = ranged {
            let given = own
                .get("inheritrange")
                .and_then(|v| v.trim().parse::<f64>().ok());
            if shared.contains_key(r) && given.is_none() {
                control.remove("inheritrange");
            } else if given.is_some_and(|x| x > 0.0) && !shared.contains_key(r) {
                self.shared.remove(r);
            }
        }
        overlay(&mut control, &own);
        if !plain(tag) {
            // A shortcut owns these (`SetControl`).
            for k in ["actearly", "actlimited", "actdim"] {
                control.remove(k);
            }
            if matches!(tag, "damper" | "adhesion") {
                self.shared.insert("ctrllimited".into(), "true".into());
            }
        }
        self.tag = if tag == "plugin" {
            "general".into()
        } else {
            tag.into()
        };
        self.control = control;
        Ok(())
    }

    /// What a `<general>` or `<plugin>` starts from here: the parameters the
    /// class's own kind of actuator sets (`mjs_setToPosition` and its like).
    fn as_general(&self, tag: &str) -> Result<Attrs, String> {
        let num = |k: &str, default: f64| {
            self.control
                .get(k)
                .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
                .unwrap_or(default)
        };
        let nth = |k: &str, i: usize, default: f64| {
            self.control
                .get(k)
                .and_then(|v| v.split_whitespace().nth(i)?.parse::<f64>().ok())
                .filter(|x| *x >= 0.0)
                .unwrap_or(default)
        };
        let mut out = Attrs::new();
        let mut put = |k: &str, v: String| out.insert(k.into(), v);
        match self.tag.as_str() {
            "general" | "plugin" => return Ok(self.control.clone()),
            "motor" => {}
            kind @ ("position" | "intvelocity") => {
                let kp = num("kp", 1.0);
                // A damping ratio is kept as a positive bias.
                let b2 = match self.control.contains_key("dampratio") {
                    true => num("dampratio", 0.0),
                    false => -num("kv", 0.0),
                };
                put("gainprm", kp.to_string());
                put("biastype", "affine".into());
                put("biasprm", format!("0 {} {b2}", -kp));
                let tau = num("timeconst", 0.0);
                if self.control.contains_key("timeconst") {
                    put("dynprm", tau.to_string());
                }
                if kind == "intvelocity" {
                    put("dyntype", "integrator".into());
                } else if tau > 0.0 {
                    put("dyntype", "filterexact".into());
                }
                if let Some(r) = self.control.get("inheritrange") {
                    put("inheritrange", r.clone());
                }
            }
            "velocity" => {
                let kv = num("kv", 1.0);
                put("gainprm", kv.to_string());
                put("biastype", "affine".into());
                put("biasprm", format!("0 0 {}", -kv));
            }
            "damper" => {
                put("gaintype", "affine".into());
                put("gainprm", format!("0 0 {}", -num("kv", 1.0)));
            }
            "cylinder" => {
                let area = match self.control.contains_key("diameter") {
                    true => {
                        std::f64::consts::PI / 4.0 * num("diameter", 0.0) * num("diameter", 0.0)
                    }
                    false => num("area", 1.0),
                };
                put("gainprm", area.to_string());
                put("biastype", "affine".into());
                put(
                    "biasprm",
                    self.control
                        .get("bias")
                        .cloned()
                        .unwrap_or_else(|| "0".into()),
                );
                put("dyntype", "filter".into());
                put("dynprm", num("timeconst", 1.0).to_string());
            }
            "adhesion" => {
                put("gainprm", num("gain", 1.0).to_string());
            }
            "muscle" => {
                let prm = [
                    nth("range", 0, 0.75),
                    nth("range", 1, 1.05),
                    nth("force", 0, -1.0),
                    nth("scale", 0, 200.0),
                    nth("lmin", 0, 0.5),
                    nth("lmax", 0, 1.6),
                    nth("vmax", 0, 1.5),
                    nth("fpmax", 0, 1.3),
                    nth("fvmax", 0, 1.2),
                ]
                .map(|x| x.to_string())
                .join(" ");
                put("gaintype", "muscle".into());
                put("gainprm", prm.clone());
                put("biastype", "muscle".into());
                put("biasprm", prm);
                put("dyntype", "muscle".into());
                let (up, down) = (nth("timeconst", 0, 0.01), nth("timeconst", 1, 0.04));
                put("dynprm", format!("{up} {down} {}", num("tausmooth", 0.0)));
            }
            other => {
                return Err(format!(
                    "<{tag}> under a class whose defaults are a <{other}>'s is not modelled"
                ));
            }
        }
        Ok(out)
    }

    /// The parameters shortcut `tag` starts from here, if it does
    /// (`ShortcutInherits`, `mjXShortcutFromActuator`).
    fn start(&self, tag: &str) -> Option<Result<Attrs, String>> {
        if self.tag == tag {
            return Some(Ok(self.control.clone()));
        }
        if self.tag != "general" {
            return None;
        }
        let gain = match tag {
            "damper" => "affine",
            "muscle" => "muscle",
            "dcmotor" => "dcmotor",
            "pid" => "pid",
            "orientation" => "so3",
            _ => "fixed",
        };
        if self.control.get("gaintype").map_or("fixed", String::as_str) != gain {
            return None;
        }
        let prm = |k: &str, i: usize, default: f64| {
            self.control
                .get(k)
                .and_then(|v| v.split_whitespace().nth(i)?.parse::<f64>().ok())
                .unwrap_or(default)
        };
        let (g0, b, d0) = (
            prm("gainprm", 0, 1.0),
            |i| prm("biasprm", i, 0.0),
            prm("dynprm", 0, 1.0),
        );
        let mut out = Attrs::new();
        let mut put = |k: &str, v: f64| out.insert(k.into(), v.to_string());
        match tag {
            "motor" => {}
            "position" | "intvelocity" => {
                put("kp", g0);
                if b(2) < 0.0 {
                    put("kv", -b(2));
                } else if b(2) > 0.0 {
                    put("dampratio", b(2));
                }
                if self
                    .control
                    .get("dyntype")
                    .is_some_and(|t| t == "filterexact")
                {
                    put("timeconst", d0);
                }
                if let Some(r) = self.control.get("inheritrange") {
                    out.insert("inheritrange".into(), r.clone());
                }
            }
            "velocity" => {
                put("kv", g0);
            }
            "damper" => {
                put("kv", -prm("gainprm", 2, 0.0));
            }
            "cylinder" => {
                put("timeconst", d0);
                put("area", g0);
                out.insert("bias".into(), format!("{} {} {}", b(0), b(1), b(2)));
            }
            "adhesion" => {
                put("gain", g0);
            }
            _ => {
                return Some(Err(format!(
                    "<{tag}> under a class whose defaults are a <general>'s is not modelled"
                )))
            }
        }
        Some(Ok(out))
    }
}

fn read_default(d: &Element, parent: Option<&str>, classes: &mut HashMap<String, Class>) {
    let name = d
        .attributes
        .get("class")
        .cloned()
        .unwrap_or_else(|| "main".into());
    let mut attrs: HashMap<String, Attrs> = HashMap::new();
    let mut actuators = Vec::new();
    for c in &d.children {
        if c.name != "default" {
            overlay(attrs.entry(c.name.clone()).or_default(), &c.attributes);
            if ACTUATORS.contains(&c.name.as_str()) {
                actuators.push((c.name.clone(), c.attributes.clone()));
            }
            // A flex's defaults are in its sub-elements too.
            if c.name == "flex" {
                for part in &c.children {
                    attrs
                        .entry(format!("flex/{}", part.name))
                        .or_default()
                        .extend(part.attributes.clone());
                }
            }
        }
    }
    // A class written in several sections adds up.
    let class = classes.entry(name.clone()).or_insert_with(|| Class {
        parent: parent.map(String::from),
        attrs: HashMap::new(),
        actuators: Vec::new(),
        root: d.attributes.contains_key("default:root"),
    });
    for (tag, a) in attrs {
        overlay(class.attrs.entry(tag).or_default(), &a);
    }
    class.actuators.extend(actuators);
    for c in d.find_children("default") {
        read_default(c, Some(&name), classes);
    }
}

impl Ctx<'_> {
    /// `e`'s attributes over its class's defaults for its kind (`tag`, which
    /// is `e.name` except for `freejoint`).
    fn resolve(&self, e: &Element, tag: &str, class: &str) -> Attrs {
        let mut out = Attrs::new();
        for name in self.chain(e, class).iter().rev() {
            if let Some(a) = self.classes.get(name).and_then(|k| k.attrs.get(tag)) {
                overlay(&mut out, a);
            }
        }
        overlay(&mut out, &e.attributes);
        // Resized by its frames (`ApplyGauge`), once its defaults are in.
        if out.contains_key(super::gauge::GAUGE) {
            super::gauge::apply(tag, &mut out);
        }
        out
    }

    /// An actuator's attributes over its class's defaults, which every kind
    /// of actuator has a hand in.
    fn resolve_actuator(&self, e: &Element) -> Result<Attrs, String> {
        let mut slots = vec![ActuatorSlot {
            tag: "general".into(),
            control: Attrs::new(),
            shared: Attrs::new(),
        }];
        for (k, name) in self.chain(e, "main").iter().rev().enumerate() {
            if k > 0 {
                slots.push(slots[k - 1].clone());
            }
            let (slot, above) = slots.split_last_mut().expect("just filled");
            for (tag, a) in self.classes.get(name).map_or(&[][..], |c| &c.actuators) {
                slot.read(above, tag, a)?;
            }
        }
        let (slot, above) = slots.split_last_mut().expect("never empty");
        slot.read(above, &e.name, &e.attributes)?;
        let mut out = std::mem::take(&mut slot.shared);
        out.extend(std::mem::take(&mut slot.control));
        Ok(out)
    }

    /// The classes an element's defaults come from, its own first.
    fn chain(&self, e: &Element, class: &str) -> Vec<String> {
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
        let rooted = chain
            .last()
            .and_then(|n| self.classes.get(n))
            .is_some_and(|c| c.root);
        if !rooted && chain.last().map(String::as_str) != Some("main") {
            chain.push("main".into());
        }
        chain
    }

    /// A flex's or flexcomp's sub-element (`contact`, `edge`,
    /// `elasticity`): its attributes over the same part of its class's
    /// `<flex>` defaults.
    fn flex_part(&self, e: &Element, part: &str, class: &str) -> HashMap<String, String> {
        let mut at = Element {
            name: part.into(),
            attributes: e
                .find_child(part)
                .map(|x| x.attributes.clone())
                .unwrap_or_default(),
            children: Vec::new(),
            text: String::new(),
        };
        if let Some(c) = e.attributes.get("class") {
            at.attributes.insert("class".into(), c.clone());
        }
        self.resolve(&at, &format!("flex/{part}"), class)
            .into_iter()
            .collect()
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
        let mut pose = Pose::new(position, self.orientation(a)?);
        pose.exact = self.exact_pose(a);
        if let Some(frame) = enclosing(a) {
            let e = pose.exact.ok_or_else(|| {
                RobotLoadError::Invalid("a pose inside a <frame> could not be read".into())
            })?;
            let e = frame_accum(frame, e);
            pose = Pose::new(
                vector([e[0], e[1], e[2]]),
                Quaternion {
                    w: e[3] as f32,
                    x: e[4] as f32,
                    y: e[5] as f32,
                    z: e[6] as f32,
                },
            );
            pose.exact = Some(e);
        }
        Ok(pose)
    }

    /// The pose again in double precision, from the attributes' text, as
    /// MuJoCo's compiler works it out (`mjuu_frame2quat` and friends),
    /// before any frame the element stands in.
    fn exact_pose(&self, a: &Attrs) -> Option<[f64; 7]> {
        let parse = |s: &str| -> Option<Vec<f64>> {
            s.split(|c: char| c.is_whitespace() || c == ',')
                .filter(|t| !t.is_empty())
                .map(|t| t.parse::<f64>().ok())
                .collect()
        };
        let pos = match a.get("pos") {
            Some(s) => {
                let v = parse(s)?;
                [*v.first()?, *v.get(1)?, *v.get(2)?]
            }
            None => [0.0; 3],
        };
        // MuJoCo's `ResolveOrientation`, operation for operation.
        let angle = |v: f64| {
            if self.compiler.degrees {
                v / 180.0 * std::f64::consts::PI
            } else {
                v
            }
        };
        let unit = |mut q: [f64; 4]| {
            normvec(&mut q);
            q
        };
        let axis_angle = |mut ax: [f64; 3], ang: f64| {
            if normvec(&mut ax) < 1e-14 {
                return [1.0, 0.0, 0.0, 0.0];
            }
            let ang2 = ang / 2.0;
            [
                ang2.cos(),
                ang2.sin() * ax[0],
                ang2.sin() * ax[1],
                ang2.sin() * ax[2],
            ]
        };
        let quat = if let Some(s) = a.get("quat") {
            let v = parse(s)?;
            unit([*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?])
        } else if let Some(s) = a.get("axisangle") {
            let v = parse(s)?;
            axis_angle([*v.first()?, *v.get(1)?, *v.get(2)?], angle(*v.get(3)?))
        } else if let Some(s) = a.get("euler") {
            let v = parse(s)?;
            let v = [0, 1, 2].map(|k| v.get(k).copied().unwrap_or(0.0));
            euler_quat(v, self.compiler.degrees, &self.compiler.eulerseq)
        } else if let Some(t) = a.get("xyaxes") {
            // The x axis made unit, y made orthogonal to it and unit, z
            // their cross product (`mjuu_frame2quat`).
            let v = parse(t)?;
            if v.len() < 6 {
                return None;
            }
            let mut x = [v[0], v[1], v[2]];
            if normvec(&mut x) < 1e-14 {
                return None;
            }
            let mut y = [v[3], v[4], v[5]];
            let d = x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
            for k in 0..3 {
                y[k] -= x[k] * d;
            }
            if normvec(&mut y) < 1e-14 {
                return None;
            }
            let mut z = [
                x[1] * y[2] - x[2] * y[1],
                x[2] * y[0] - x[0] * y[2],
                x[0] * y[1] - x[1] * y[0],
            ];
            if normvec(&mut z) < 1e-14 {
                return None;
            }
            let m = [x, y, z];
            let mut q = [0.0; 4];
            if m[0][0] + m[1][1] + m[2][2] > 0.0 {
                q[0] = 0.5 * (1.0 + m[0][0] + m[1][1] + m[2][2]).sqrt();
                q[1] = 0.25 * (m[1][2] - m[2][1]) / q[0];
                q[2] = 0.25 * (m[2][0] - m[0][2]) / q[0];
                q[3] = 0.25 * (m[0][1] - m[1][0]) / q[0];
            } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
                q[1] = 0.5 * (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt();
                q[0] = 0.25 * (m[1][2] - m[2][1]) / q[1];
                q[2] = 0.25 * (m[1][0] + m[0][1]) / q[1];
                q[3] = 0.25 * (m[2][0] + m[0][2]) / q[1];
            } else if m[1][1] > m[2][2] {
                q[2] = 0.5 * (1.0 - m[0][0] + m[1][1] - m[2][2]).sqrt();
                q[0] = 0.25 * (m[2][0] - m[0][2]) / q[2];
                q[1] = 0.25 * (m[1][0] + m[0][1]) / q[2];
                q[3] = 0.25 * (m[2][1] + m[1][2]) / q[2];
            } else {
                q[3] = 0.5 * (1.0 - m[0][0] - m[1][1] + m[2][2]).sqrt();
                q[0] = 0.25 * (m[0][1] - m[1][0]) / q[3];
                q[1] = 0.25 * (m[2][0] + m[0][2]) / q[3];
                q[2] = 0.25 * (m[2][1] + m[1][2]) / q[3];
            }
            normvec(&mut q);
            unit(q)
        } else if let Some(t) = a.get("zaxis") {
            // The shortest turn from +z (`mjuu_z2quat`).
            let v = parse(t)?;
            if v.len() < 3 {
                return None;
            }
            let mut zv = [v[0], v[1], v[2]];
            if normvec(&mut zv) < 1e-14 {
                return None;
            }
            // `mjuu_crossvec((0, 0, 1), zaxis)`, term for term.
            let mut q = [
                0.0,
                0.0 * zv[2] - 1.0 * zv[1],
                1.0 * zv[0] - 0.0 * zv[2],
                0.0 * zv[1] - 0.0 * zv[0],
            ];
            let s = normvec(&mut q[1..]);
            if s < 1e-10 {
                q[1] = 1.0;
                q[2] = 0.0;
                q[3] = 0.0;
            }
            let ang = s.atan2(zv[2]);
            q[0] = (ang / 2.0).cos();
            for k in 1..4 {
                q[k] *= (ang / 2.0).sin();
            }
            unit(q)
        } else {
            [1.0, 0.0, 0.0, 0.0]
        };
        Some([pos[0], pos[1], pos[2], quat[0], quat[1], quat[2], quat[3]])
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

/// A built-in mesh's vertices, faces (none for a cone or wedge) and
/// normals, in single precision as `mjCMesh::Make*` writes them.
#[allow(clippy::type_complexity)]
fn builtin_mesh(kind: &str, p: &[f64]) -> Result<(Vec<f32>, Option<Vec<f32>>, Vec<f32>), String> {
    use std::f64::consts::PI;
    let need = |n: usize, what: &str| -> Result<(), String> {
        if p.len() != n {
            Err(format!(
                "{what} requires {n} parameter{}",
                if n > 1 { "s" } else { "" }
            ))
        } else {
            Ok(())
        }
    };
    let aux_c = |w: f64, m: f64| w.cos().abs().powf(m).copysign(w.cos());
    let aux_s = |w: f64, m: f64| w.sin().abs().powf(m).copysign(w.sin());
    let faces = |f: Vec<usize>| Some(f.into_iter().map(|i| i as f32).collect::<Vec<f32>>());
    match kind {
        "hemisphere" => {
            need(1, "Hemisphere mesh type")?;
            let res = p[0] as i64;
            if res < 0 {
                return Err("Hemisphere resolution cannot be negative".into());
            }
            if res > 10 {
                return Err("Hemisphere resolution cannot be greater than 10".into());
            }
            let res = res as usize;
            const NORTH: [f64; 3] = [0.0, 0.0, 1.0];
            const EQ: [[f64; 3]; 4] = [
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
            ];
            let nvert = 1 + 2 * (res + 1) * (res + 2) + 1;
            let mut vert = vec![0f32; 3 * nvert];
            vert[2] = 1.0;
            let mut v = 1;
            for row in 0..=res {
                for side in 0..4 {
                    let factor = (row + 1) as f64 / (res + 1) as f64;
                    let mut start = [0.0; 3];
                    let mut end = [0.0; 3];
                    for i in 0..3 {
                        start[i] = NORTH[i] + factor * (EQ[side][i] - NORTH[i]);
                        end[i] = NORTH[i] + factor * (EQ[(side + 1) % 4][i] - NORTH[i]);
                    }
                    let delta: [f64; 3] = [0, 1, 2].map(|i| (end[i] - start[i]) / (row + 1) as f64);
                    for i in 0..row + 1 {
                        let q: [f64; 3] = [0, 1, 2].map(|j| start[j] + i as f64 * delta[j]);
                        let norm = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
                        for j in 0..3 {
                            vert[3 * v + j] = (q[j] / norm) as f32;
                        }
                        v += 1;
                    }
                }
            }
            let mut f: Vec<usize> = vec![0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 1];
            for row in 0..res {
                let start_curr = 2 * row * (row + 1) + 1;
                let count_curr = 4 * (row + 1);
                let start_next = start_curr + count_curr;
                let count_next = 4 * (row + 2);
                for side in 0..4 {
                    for i in 0..row + 2 {
                        let vc = i + (row + 1) * side;
                        let vn = i + (row + 2) * side;
                        f.extend([
                            start_curr + vc % count_curr,
                            start_next + vn % count_next,
                            start_next + (vn + 1) % count_next,
                        ]);
                        if i < row + 1 {
                            f.extend([
                                start_curr + vc % count_curr,
                                start_next + (vn + 1) % count_next,
                                start_curr + (vc + 1) % count_curr,
                            ]);
                        }
                    }
                }
            }
            let start = 2 * res * (res + 1) + 1;
            let count = 4 * (res + 1);
            for i in 0..count {
                f.extend([start + i, nvert - 1, start + (i + 1) % count]);
            }
            Ok((vert, faces(f), Vec::new()))
        }
        "sphere" => {
            need(1, "Sphere mesh type")?;
            let subdiv = p[0] as i64;
            if subdiv < 0 {
                return Err("Sphere subdivision cannot be negative".into());
            }
            if subdiv > 4 {
                return Err("Sphere subdivision cannot be greater than 4".into());
            }
            let phi = ((1.0 + 5f64.sqrt()) / 2.0) as f32;
            let mut vert: Vec<f32> = vec![
                -1.0, phi, 0.0, 1.0, phi, 0.0, -1.0, -phi, 0.0, 1.0, -phi, 0.0, //
                0.0, -1.0, phi, 0.0, 1.0, phi, 0.0, -1.0, -phi, 0.0, 1.0, -phi, //
                phi, 0.0, -1.0, phi, 0.0, 1.0, -phi, 0.0, -1.0, -phi, 0.0, 1.0,
            ];
            let norm = (1.0 + (phi * phi) as f64).sqrt();
            for v in &mut vert {
                *v = (*v as f64 / norm) as f32;
            }
            let mut face: Vec<usize> = vec![
                0, 11, 5, 0, 5, 1, 0, 1, 7, 0, 7, 10, 0, 10, 11, 1, 5, 9, 5, 11, 4, 11, 10, 2, 10,
                7, 6, 7, 1, 8, 3, 9, 4, 3, 4, 2, 3, 2, 6, 3, 6, 8, 3, 8, 9, 4, 9, 5, 2, 4, 11, 6,
                2, 10, 8, 6, 7, 9, 8, 1,
            ];
            for _ in 0..subdiv {
                let mut cache: std::collections::HashMap<(usize, usize), usize> =
                    Default::default();
                let mut mid = |a: usize, b: usize, vert: &mut Vec<f32>| -> usize {
                    let key = (a.min(b), a.max(b));
                    if let Some(&i) = cache.get(&key) {
                        return i;
                    }
                    let (v1, v2) = (
                        [vert[3 * a], vert[3 * a + 1], vert[3 * a + 2]],
                        [vert[3 * b], vert[3 * b + 1], vert[3 * b + 2]],
                    );
                    let mut m = [
                        (v1[0] + v2[0]) / 2.0f32,
                        (v1[1] + v2[1]) / 2.0f32,
                        (v1[2] + v2[2]) / 2.0f32,
                    ];
                    let n = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
                    for x in &mut m {
                        *x /= n;
                    }
                    let i = vert.len() / 3;
                    vert.extend(m);
                    cache.insert(key, i);
                    i
                };
                let mut nf = Vec::with_capacity(face.len() * 4);
                for t in face.chunks(3) {
                    let (v1, v2, v3) = (t[0], t[1], t[2]);
                    let m12 = mid(v1, v2, &mut vert);
                    let m23 = mid(v2, v3, &mut vert);
                    let m31 = mid(v3, v1, &mut vert);
                    nf.extend([v1, m12, m31, v2, m23, m12, v3, m31, m23, m12, m23, m31]);
                }
                face = nf;
            }
            Ok((vert, faces(face), Vec::new()))
        }
        "supersphere" => {
            need(3, "Supersphere mesh type")?;
            let res = p[0] as i64;
            if res < 3 {
                return Err("Supersphere resolution must be greater than 2".into());
            }
            let (e, n) = (p[1], p[2]);
            if e < 0.0 {
                return Err("Supersphere 'e' cannot be negative".into());
            }
            if n < 0.0 {
                return Err("Supersphere 'n' cannot be negative".into());
            }
            let res = res as usize;
            let nvert = (res - 1) * res + 2;
            let mut vert: Vec<f32> = vec![0.0, 0.0, -1.0];
            for i in 1..res {
                let v = -PI / 2.0 + i as f64 * PI / res as f64;
                for j in 0..res {
                    let u = -PI + j as f64 * 2.0 * PI / res as f64;
                    vert.push((aux_c(v, n) * aux_c(u, e)) as f32);
                    vert.push((aux_c(v, n) * aux_s(u, e)) as f32);
                    vert.push(aux_s(v, n) as f32);
                }
            }
            vert.extend([0.0, 0.0, 1.0]);
            let mut f = Vec::new();
            for j in 0..res {
                f.extend([0, 1 + (j + 1) % res, 1 + j]);
            }
            for i in 0..res - 2 {
                for j in 0..res {
                    let v1 = 1 + i * res + j;
                    let v2 = 1 + i * res + (j + 1) % res;
                    let v4 = 1 + (i + 1) * res + j;
                    let v3 = 1 + (i + 1) * res + (j + 1) % res;
                    f.extend([v1, v2, v4, v2, v3, v4]);
                }
            }
            let last = 1 + (res - 2) * res;
            for j in 0..res {
                f.extend([last + j, last + (j + 1) % res, nvert - 1]);
            }
            Ok((vert, faces(f), Vec::new()))
        }
        "supertorus" => {
            need(4, "Supertorus mesh type")?;
            let res = p[0] as i64;
            if res < 3 {
                return Err("Supertorus resolution must be greater than 3".into());
            }
            let (radius, s, t) = (p[1], p[2], p[3]);
            if radius <= 0.0 || radius > 1.0 {
                return Err("Supertorus radius must be in (0, 1]".into());
            }
            if s <= 0.0 {
                return Err("Supertorus 's' must be greater than 0".into());
            }
            if t <= 0.0 {
                return Err("Supertorus 't' must be greater than 0".into());
            }
            let res = res as usize;
            let mut vert = vec![0f32; 3 * res * res];
            for i in 0..res {
                for j in 0..res {
                    let u = 2.0 * PI * i as f64 / res as f64;
                    let v = 2.0 * PI * j as f64 / res as f64;
                    let k = i * res + j;
                    vert[3 * k] = ((1.0 + radius * aux_c(v, s)) * aux_c(u, t)) as f32;
                    vert[3 * k + 1] = ((1.0 + radius * aux_c(v, s)) * aux_s(u, t)) as f32;
                    vert[3 * k + 2] = (radius * aux_s(v, s)) as f32;
                }
            }
            let mut f = Vec::new();
            for i in 0..res {
                for j in 0..res {
                    let (inx, jn) = ((i + 1) % res, (j + 1) % res);
                    let (v1, v2, v3, v4) =
                        (i * res + j, inx * res + j, inx * res + jn, i * res + jn);
                    f.extend([v1, v2, v4, v2, v3, v4]);
                }
            }
            Ok((vert, faces(f), Vec::new()))
        }
        "wedge" | "plate" => {
            let wedge = kind == "wedge";
            if wedge {
                if p.len() != 5 {
                    return Err("Wedge builtin mesh types require 5 parameters".into());
                }
            } else {
                need(2, "Plate builtin mesh type")?;
            }
            let res = [p[0] as i64, p[1] as i64];
            if wedge {
                let (fov, gamma) = ([p[2], p[3]], p[4]);
                if fov[0] <= 0.0 || fov[0] > 180.0 {
                    return Err("fov[0] must be a float between (0, 180] degrees".into());
                }
                if fov[1] <= 0.0 || fov[1] > 90.0 {
                    return Err("`fov[1]` must be a float between (0, 90] degrees".into());
                }
                if res[0] <= 0 || res[1] <= 0 {
                    return Err("Horizontal and vertical resolutions must be positive".into());
                }
                if !(0.0..=1.0).contains(&gamma) {
                    return Err("`gamma` must be a nonnegative float between [0, 1]".into());
                }
            } else if res[0] <= 0 || res[1] <= 0 {
                return Err("Horizontal and vertical resolutions must be positive".into());
            }
            let res = [res[0] as usize, res[1] as usize];
            let linspace = |lo: f64, hi: f64, n: usize| -> Vec<f64> {
                let inc = if n > 1 {
                    (hi - lo) / (n - 1) as f64
                } else {
                    0.0
                };
                let mut out = Vec::with_capacity(n);
                let mut x = lo;
                for _ in 0..n {
                    out.push(x);
                    x += inc;
                }
                out
            };
            let mut xe = linspace(-1.0, 1.0, res[0] + 1);
            let mut ye = linspace(-1.0, 1.0, res[1] + 1);
            let mut vert = vec![0f32; 3 * res[0] * res[1]];
            let mut normal = vec![0f32; 9 * res[0] * res[1]];
            if wedge {
                let (fov, gamma) = ([p[2], p[3]], p[4]);
                let fovea = |x: f64| -> f64 {
                    if gamma == 0.0 {
                        return x;
                    }
                    let g = gamma.clamp(0.0, 1.0);
                    g * x.powf(5.0) + (1.0 - g) * x
                };
                for x in &mut xe {
                    *x = fovea(*x);
                }
                for y in &mut ye {
                    *y = fovea(*y);
                }
                for x in &mut xe {
                    *x *= fov[0] * PI / 180.0;
                }
                for y in &mut ye {
                    *y *= fov[1] * PI / 180.0;
                }
                let normvec = |v: &mut [f64; 3]| {
                    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    if n < 1e-14 {
                        return;
                    }
                    if (n - 1.0).abs() > 1e-14 {
                        for x in v.iter_mut() {
                            *x /= n;
                        }
                    }
                };
                for i in 0..res[0] {
                    for j in 0..res[1] {
                        let a = 0.5 * (xe[i + 1] + xe[i]);
                        let e = 0.5 * (ye[j + 1] + ye[j]);
                        let r = 1.0;
                        let k = i * res[1] + j;
                        vert[3 * k] = (r * e.cos() * a.sin()) as f32;
                        vert[3 * k + 1] = (r * e.sin()) as f32;
                        vert[3 * k + 2] = (-r * e.cos() * a.cos()) as f32;
                        let mut ta = [r * e.cos() * a.cos(), 0.0, r * e.cos() * a.sin()];
                        let mut te = [-r * e.sin() * a.sin(), r * e.cos(), r * e.sin() * a.cos()];
                        normvec(&mut ta);
                        normvec(&mut te);
                        let n = [
                            te[1] * ta[2] - te[2] * ta[1],
                            te[2] * ta[0] - te[0] * ta[2],
                            te[0] * ta[1] - te[1] * ta[0],
                        ];
                        for c in 0..3 {
                            normal[9 * k + c] = n[c] as f32;
                            normal[9 * k + 3 + c] = ta[c] as f32;
                            normal[9 * k + 6 + c] = te[c] as f32;
                        }
                    }
                }
                return Ok((vert, None, normal));
            }
            let mut f = vec![0usize; 6 * (res[0] - 1) * (res[1] - 1)];
            for i in 0..res[0] {
                for j in 0..res[1] {
                    let k = i * res[1] + j;
                    let dx = 2.0 / res[0] as f64;
                    let dy = 2.0 / res[1] as f64;
                    vert[3 * k] = (-1.0 + (i as f64 + 0.5) * dx) as f32;
                    vert[3 * k + 1] = (-1.0 + (j as f64 + 0.5) * dy) as f32;
                    vert[3 * k + 2] = -1.0;
                    normal[9 * k] = 1.0;
                    normal[9 * k + 4] = 1.0;
                    normal[9 * k + 8] = 1.0;
                    if i > 0 && j > 0 {
                        let c = (i - 1) * (res[1] - 1) + j - 1;
                        f[6 * c..6 * c + 6].copy_from_slice(&[
                            (i - 1) * res[1] + j - 1,
                            i * res[1] + j - 1,
                            (i - 1) * res[1] + j,
                            i * res[1] + j,
                            (i - 1) * res[1] + j,
                            i * res[1] + j - 1,
                        ]);
                    }
                }
            }
            Ok((vert, faces(f), normal))
        }
        "cone" => {
            need(2, "Cone mesh type")?;
            let nedge = p[0] as usize;
            let radius = p[1];
            let n = 3 * (nedge + if radius > 0.0 { nedge } else { 1 });
            let mut vert = vec![0f32; n];
            for i in 0..nedge {
                let ang = 2.0 * i as f64 * PI / nedge as f64;
                vert[3 * i] = ang.cos() as f32;
                vert[3 * i + 1] = ang.sin() as f32;
                vert[3 * i + 2] = -1.0;
            }
            if radius > 0.0 {
                for i in nedge..2 * nedge {
                    let ang = 2.0 * i as f64 * PI / nedge as f64;
                    vert[3 * i] = (radius * ang.cos()) as f32;
                    vert[3 * i + 1] = (radius * ang.sin()) as f32;
                    vert[3 * i + 2] = 1.0;
                }
            } else {
                vert[3 * nedge + 2] = 1.0;
            }
            Ok((vert, None, Vec::new()))
        }
        other => Err(format!("unknown mesh builtin {other:?}")),
    }
}

/// A mesh's `scale` in double precision (MuJoCo's `mjCMesh::scale`).
fn scale64(attrs: &Attrs) -> [f64; 3] {
    let v: Vec<f64> = attrs
        .get("scale")
        .map(|s| {
            s.split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(1.0))
}

/// A mesh's `refpos` and `refquat`, when either is given.
fn mesh_reference(attrs: &Attrs) -> Option<([f64; 3], [f64; 4])> {
    let read = |key: &str| -> Option<Vec<f64>> {
        Some(
            attrs
                .get(key)?
                .split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect(),
        )
    };
    let (pos, quat) = (read("refpos"), read("refquat"));
    if pos.is_none() && quat.is_none() {
        return None;
    }
    Some((
        pos.and_then(|v| v.first_chunk().copied())
            .unwrap_or([0.0; 3]),
        quat.and_then(|v| v.first_chunk().copied())
            .unwrap_or([1.0, 0.0, 0.0, 0.0]),
    ))
}

/// A `<mesh>`'s `maxhullvert`, when it sets one.
fn max_hull_vert(a: &Attrs) -> Result<Option<usize>, RobotLoadError> {
    match a
        .get("maxhullvert")
        .map(|v| floats(v))
        .transpose()?
        .and_then(|v| v.first().copied())
    {
        None | Some(-1.0) => Ok(None),
        Some(n) if n >= 4.0 => Ok(Some(n as usize)),
        Some(_) => Err(RobotLoadError::Invalid(
            "mesh maxhullvert must be larger than 3".into(),
        )),
    }
}

/// A `<mesh>`'s `inertia`.
fn mesh_inertia(a: &Attrs) -> Result<super::MeshInertia, RobotLoadError> {
    use super::MeshInertia as I;
    Ok(match a.get("inertia").map(String::as_str) {
        None | Some("legacy") => I::Legacy,
        Some("exact") => I::Exact,
        Some("convex") => I::Convex,
        Some("shell") => I::Shell,
        Some(other) => {
            return Err(RobotLoadError::Invalid(format!(
                "mesh inertia {other:?} is not one of MuJoCo's"
            )));
        }
    })
}

fn read_assets(a: &Element, ctx: &mut Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    for m in a.find_children("mesh") {
        let attrs = ctx.resolve(m, "mesh", "main");
        // A mesh made from a distance-field plugin's level set.
        if let (Some(name), Some(p)) = (attrs.get("name"), m.find_child("plugin")) {
            let Some(plugin) = sdf_plugin_of(p, ctx) else {
                model.warn_once(format!(
                    "MJCF: mesh {name:?}'s plugin is not a distance field; left out"
                ));
                continue;
            };
            let (vertices, _normals, faces) = plugin.mesh();
            let flat: Vec<f32> = vertices.iter().flatten().copied().collect();
            let idx: Vec<f32> = faces.iter().flatten().map(|&i| i as f32).collect();
            let g = mesh_from_data(&flat, Some(idx))?;
            ctx.mesh_sources.insert(
                name.clone(),
                Arc::new(super::MeshSource {
                    vertices,
                    faces,
                    scale: [1.0; 3],
                    reference: mesh_reference(&attrs),
                    keep_frame: true,
                    inertia: mesh_inertia(&attrs)?,
                    normals: Vec::new(),
                    max_hull_vert: max_hull_vert(&attrs)?,
                }),
            );
            ctx.meshes.insert(
                name.clone(),
                Arc::new(super::referred(g, mesh_reference(&attrs))),
            );
            continue;
        }
        // A built-in mesh (`mjs_makeMesh`): its vertices, faces and
        // normals made as MuJoCo makes them.
        let builtin = match attrs.get("builtin").map(String::as_str) {
            Some("none") | None => None,
            Some(kind) => {
                let params: Vec<f64> = attrs
                    .get("params")
                    .map(|p| {
                        p.split_whitespace()
                            .filter_map(|t| t.parse().ok())
                            .collect()
                    })
                    .ok_or_else(|| {
                        RobotLoadError::Invalid(format!("mesh builtin {kind:?} needs params"))
                    })?;
                Some(builtin_mesh(kind, &params).map_err(RobotLoadError::Invalid)?)
            }
        };
        let Some(file) = attrs.get("file").filter(|_| builtin.is_none()) else {
            let vertex_attr = match &builtin {
                Some(b) => Some(b.0.clone()),
                None => attrs.get("vertex").map(|v| floats(v)).transpose()?,
            };
            match (attrs.get("name"), vertex_attr) {
                (Some(name), Some(vertex)) => {
                    let scale = match attrs.get("scale") {
                        Some(s) => vec3(s)?,
                        None => Vector3::ONE,
                    };
                    let face = match &builtin {
                        Some(b) => b.1.clone(),
                        None => attrs.get("face").map(|f| floats(f)).transpose()?,
                    };
                    let normal = match &builtin {
                        Some(b) => b.2.clone(),
                        None => attrs
                            .get("normal")
                            .map(|f| floats(f))
                            .transpose()?
                            .unwrap_or_default(),
                    };
                    let g = mesh_from_data(&vertex, face.clone())?;
                    ctx.mesh_sources.insert(
                        name.clone(),
                        Arc::new(super::MeshSource {
                            vertices: vertex.as_chunks::<3>().0.to_vec(),
                            faces: face
                                .unwrap_or_default()
                                .as_chunks::<3>()
                                .0
                                .iter()
                                .map(|t| t.map(|i| i as u32))
                                .collect(),
                            scale: scale64(&attrs),
                            reference: mesh_reference(&attrs),
                            keep_frame: false,
                            // A plate has no volume (`MakeRect`).
                            inertia: match attrs.get("builtin").map(String::as_str) {
                                Some("plate") => super::MeshInertia::Shell,
                                _ => mesh_inertia(&attrs)?,
                            },
                            normals: normal.as_chunks::<3>().0.to_vec(),
                            max_hull_vert: max_hull_vert(&attrs)?,
                        }),
                    );
                    ctx.meshes.insert(
                        name.clone(),
                        Arc::new(scaled(super::referred(g, mesh_reference(&attrs)), scale)),
                    );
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
        let raw = mesh_from_bytes(&path, &bytes)?;
        let reference = mesh_reference(&attrs);
        // An OBJ's or MSH's vertices in file order, as MuJoCo keeps them;
        // other formats' as their triangles list them.
        let source = if let Some((v, f)) = super::listed(&path, &bytes)? {
            let (vertices, faces) = super::merge_repeated(&v, &f);
            super::MeshSource {
                vertices,
                faces,
                scale: scale64(&attrs),
                reference,
                inertia: mesh_inertia(&attrs)?,
                max_hull_vert: max_hull_vert(&attrs)?,
                ..Default::default()
            }
        } else {
            let inertia = mesh_inertia(&attrs)?;
            let max_hull_vert = max_hull_vert(&attrs)?;
            super::MeshSource {
                reference,
                inertia,
                max_hull_vert,
                ..super::MeshSource::from_geometry(&raw, scale64(&attrs))
            }
        };
        ctx.mesh_sources.insert(name.clone(), Arc::new(source));
        ctx.meshes.insert(
            name,
            Arc::new(scaled(super::referred(raw, reference), scale)),
        );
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
    // Textures a height field may take its heights from.
    let textures: HashMap<String, Attrs> = a
        .find_children("texture")
        .into_iter()
        .filter_map(|t| {
            let at = ctx.resolve(t, "texture", "main");
            Some((at.get("name")?.clone(), at))
        })
        .collect();
    for h in a.find_children("hfield") {
        if let Some(field) = read_hfield(
            &h.attributes,
            &ctx.compiler.meshdir,
            ctx.assets,
            &textures,
            model,
        )? {
            ctx.hfields.insert(field.name.clone(), Arc::new(field));
        }
    }
    Ok(())
}

fn read_body(
    b: &Element,
    parent: Option<usize>,
    class: &str,
    ctx: &Ctx,
    model: &mut RobotModel,
) -> Result<(), RobotLoadError> {
    let mut attrs = b.attributes.clone();
    super::gauge::apply("body", &mut attrs);
    note_gauge(ctx, "body", &attrs, false);
    if let (Some(n), Some(fr)) = (attrs.get("name"), enclosing(&attrs)) {
        ctx.body_frames.borrow_mut().insert(n.clone(), fr);
    }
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
        sleep: attrs
            .get("sleep")
            .filter(|v| *v != "auto")
            .cloned()
            .unwrap_or_default(),
        gravcomp: attrs
            .get("gravcomp")
            .map(|g| floats(g))
            .transpose()?
            .and_then(|v| v.first().copied())
            .unwrap_or(0.0),
        ..Default::default()
    };

    body.exact = Exact::of(attrs.get("gravcomp"));
    let mut align = None;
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
        {
            let mut named = a.clone();
            named.insert("name".into(), name.clone());
            note_gauge(
                ctx,
                "joint",
                &named,
                a.get("type").is_some_and(|t| t == "slide"),
            );
            if a.get("type").is_some_and(|t| t == "slide") {
                ctx.slides.borrow_mut().insert(name.clone());
            }
            if kind == RobotJointKind::Free {
                ctx.frees.borrow_mut().insert(name.clone());
            }
        }
        let mut joint = RobotJoint::new(name, kind);
        if let Some(p) = a.get("pos") {
            joint.position = vec3(p)?;
            joint.position_exact = Some(triple(&a, "pos", [0.0; 3])?);
        }
        if let Some(ax) = a.get("axis") {
            let v = vec3(ax)?;
            if v.length() > 0.0 {
                joint.axis = v.normalize();
                joint.axis_exact = doubles(ax)?.first_chunk().copied();
            }
        }
        // A frame turns the axis and moves the anchor, but for a free
        // joint's.
        if kind != RobotJointKind::Free
            && let Some(f) = enclosing(&a)
        {
            let q = [f[3], f[4], f[5], f[6]];
            let axis = rot_vec_quat(joint.axis_exact.unwrap_or([0.0, 0.0, 1.0]), q);
            joint.axis = vector(axis).normalize();
            joint.axis_exact = Some(axis);
            let p = joint.position_exact.unwrap_or([0.0; 3]);
            let p = frame_accum(f, [p[0], p[1], p[2], 1.0, 0.0, 0.0, 0.0]);
            joint.position = vector([p[0], p[1], p[2]]);
            joint.position_exact = Some([p[0], p[1], p[2]]);
        }
        let num = |k: &str| a.get(k).and_then(|v| floats(v).ok()?.first().copied());
        let angular = matches!(kind, RobotJointKind::Hinge | RobotJointKind::Ball);
        let unit = |v: f32| if angular { ctx.angle(v) } else { v };
        // Angles in radians, as the compiler turns them.
        if angular {
            for k in ["range", "ref", "springref"] {
                for x in a
                    .get(k)
                    .map(|v| doubles(v))
                    .transpose()?
                    .unwrap_or_default()
                {
                    let rad = if ctx.compiler.degrees {
                        x * (std::f64::consts::PI / 180.0)
                    } else {
                        x
                    };
                    joint.exact.put(unit(x as f32), rad);
                }
            }
        }
        joint.exact.extend(Exact::of(lone(&a)));
        match a.get("align").map(String::as_str) {
            Some("true") if kind == RobotJointKind::Free => align = Some(true),
            Some("false") => align = Some(false),
            _ => {}
        }
        let limited = match a.get("limited").map(String::as_str) {
            Some("true") => true,
            Some("false") => false,
            _ => ctx.compiler.autolimits && a.contains_key("range"),
        };
        if limited && let Some(r) = a.get("range") {
            let r = floats(r)?;
            if r.len() >= 2 && (r[0] < r[1] || kind == RobotJointKind::Ball) {
                // A ball's range is a cone: its second number, the most it
                // may turn from the model's pose whichever way.
                joint.range = Some((unit(r[0]), unit(r[1])));
            }
        } else if limited && kind == RobotJointKind::Ball {
            // Held at the model's pose.
            joint.range = Some((0.0, 0.0));
        }
        joint.reference = num("ref").map(unit).unwrap_or(0.0);
        joint.spring_reference = num("springref").map(unit).unwrap_or(0.0);
        joint.damping = num("damping").unwrap_or(0.0);
        joint.stiffness = num("stiffness").unwrap_or(0.0);
        // The polynomials' higher terms, after the linear one.
        let poly = |k: &str| -> Result<[f32; 2], RobotLoadError> {
            let v = a.get(k).map(|v| floats(v)).transpose()?.unwrap_or_default();
            Ok([
                v.get(1).copied().unwrap_or(0.0),
                v.get(2).copied().unwrap_or(0.0),
            ])
        };
        joint.damping_poly = poly("damping")?;
        joint.stiffness_poly = poly("stiffness")?;
        joint.spring_yield = first64(&a, "springyield")?.unwrap_or(0.0);
        if joint.spring_yield < 0.0 {
            return Err(RobotLoadError::Invalid(
                "springyield cannot be negative in joint".into(),
            ));
        }
        if joint.spring_yield > 0.0 && kind == RobotJointKind::Free {
            return Err(RobotLoadError::Invalid(
                "springyield should not be defined in free joint".into(),
            ));
        }
        if angular && ctx.compiler.degrees {
            joint.spring_yield *= std::f64::consts::PI / 180.0;
        }
        let sd = a
            .get("springdamper")
            .map(|v| floats(v))
            .transpose()?
            .unwrap_or_default();
        joint.spring_damper = match sd[..] {
            [time, ratio, ..] if time > 0.0 && ratio > 0.0 => Some((time, ratio)),
            _ => None,
        };
        joint.friction = num("frictionloss").unwrap_or(0.0);
        joint.armature = num("armature").unwrap_or(0.0);
        joint.margin = num("margin").unwrap_or(0.0);
        joint.limit_softness = softness(&a, "solreflimit", "solimplimit")?;
        joint.friction_softness = softness(&a, "solreffriction", "solimpfriction")?;
        joint.actuator_gravcomp = a.get("actuatorgravcomp").is_some_and(|v| v == "true");
        // The actuator force range: none for free or ball joints; limited
        // when said so, or by `autolimits` when a range is given.
        if matches!(kind, RobotJointKind::Hinge | RobotJointKind::Slide)
            && let Some(r) = a.get("actuatorfrcrange")
        {
            let r = floats(r)?;
            if r.len() >= 2 {
                let limited = match a.get("actuatorfrclimited").map(String::as_str) {
                    Some("true") => true,
                    Some("false") => false,
                    _ => ctx.compiler.autolimits && !(r[0] == 0.0 && r[1] == 0.0),
                };
                if limited && r[0] < r[1] {
                    joint.actuator_force_range = Some((r[0], r[1]));
                }
            }
        }
        body.joints.push(joint);
    }

    if let Some(i) = b.find_child("inertial") {
        let mut ia = i.attributes.clone();
        super::gauge::apply("inertial", &mut ia);
        let a = &ia;
        let pose = ctx.pose(a)?;
        let mass = a
            .get("mass")
            .map(|m| floats(m))
            .transpose()?
            .and_then(|v| v.first().copied())
            .unwrap_or(0.0);
        let full = a.contains_key("fullinertia");
        let given = match a.get("fullinertia").or(a.get("diaginertia")) {
            Some(s) => doubles(s)?,
            None => Vec::new(),
        };
        let mass64 = a.get("mass").map(|m| doubles(m)).transpose()?;
        let exact = pose.exact.map(|p| InertialExact {
            of: Inertial {
                mass: 0.0,
                center: pose.position,
                inertia: [0.0; 6],
            },
            mass: mass64.and_then(|v| v.first().copied()).unwrap_or(0.0),
            pose: p,
            inertia: std::array::from_fn(|k| given.get(k).copied().unwrap_or(0.0)),
            full,
        });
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
        body.inertial_frame = (!full).then_some(pose.rotation);
        body.inertial_exact = exact.map(Box::new);
    }

    let mut masses = Vec::new();
    body.geoms = body_geoms(b, &class, ctx, model, &mut masses)?;
    // The mass from the geoms, as MuJoCo's compiler has it: for a body
    // with no `<inertial>`, or every body with `inertiafromgeom="true"`.
    if ctx
        .compiler
        .inertiafromgeom
        .unwrap_or(body.inertial.is_none())
    {
        // MuJoCo leaves out geoms of no mass; one geom's frame is the body's
        // principal frame, more are decomposed.
        // Without any, an `<inertial>` stays.
        masses.retain(|(m, _)| m.mass > 1e-14);
        if !masses.is_empty() || body.inertial.is_none() {
            body.inertial = super::inertia::combine(&masses);
            body.inertial_exact = None;
            body.inertia_from_geoms = true;
            body.inertial_frame = match masses.as_slice() {
                // A mesh's own principal frame is turned from its geom's.
                [(m, pose)] if m.inertia[3..].iter().all(|x| *x == 0.0) => Some(pose.rotation),
                _ => None,
            };
        }
    }
    body.compile = BodyCompile {
        boundmass: ctx.compiler.boundmass,
        boundinertia: ctx.compiler.boundinertia,
        balanceinertia: ctx.compiler.balanceinertia,
        infers: ctx
            .compiler
            .inertiafromgeom
            .unwrap_or(b.find_child("inertial").is_none()),
        infers_always: ctx.compiler.inertiafromgeom == Some(true),
        align: align.unwrap_or(ctx.compiler.alignfree)
            && matches!(&body.joints[..], [j] if j.kind == RobotJointKind::Free)
            && b.find_child("body").is_none()
            // (A flexcomp makes child bodies, but a rigid one.)
            && b.find_children("flexcomp").iter().all(|f| f.attributes.get("rigid").is_some_and(|r| r == "true")),
    };
    if let Some(i) = &mut body.inertial {
        let c = &ctx.compiler;
        i.mass = i.mass.max(c.boundmass as f32);
        for k in 0..3 {
            i.inertia[k] = i.inertia[k].max(c.boundinertia as f32);
        }
        if let Some(e) = &mut body.inertial_exact {
            e.of = *i;
        }
    }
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
    masses: &mut Vec<(Inertial, Pose)>,
) -> Result<Vec<RobotGeom>, RobotLoadError> {
    let mut out = Vec::new();
    for (k, g) in b.find_children("geom").into_iter().enumerate() {
        let a = ctx.resolve(g, "geom", class);
        note_gauge(ctx, "geom", &a, false);

        let num = |key: &str| a.get(key).and_then(|v| floats(v).ok()?.first().copied());
        let size = match a.get("size") {
            Some(s) => floats(s)?,
            None => Vec::new(),
        };
        let s = |i: usize| size.get(i).copied().unwrap_or(0.0);
        let ty = a.get("type").map(String::as_str).unwrap_or("sphere");
        let mut pose = ctx.pose(&a)?;

        // As the file has it, for a compiler in double precision: the frame
        // is applied last there, after a mesh's own.
        let frame = enclosing(&a);
        let mut exact = super::GeomExact {
            pose: ctx.exact_pose(&a),
            fromto: None,
            frame,
        };

        // `fromto`: a capsule or cylinder from one point to another.
        let mut half_length = s(1);
        let mut fromto = None;
        if let Some(ft) = a.get("fromto") {
            let mut v = floats(ft)?;
            if v.len() >= 6 && matches!(ty, "capsule" | "cylinder" | "box" | "ellipsoid") {
                let ends = doubles(ft)?;
                exact.fromto = ends.first_chunk().copied();
                if let Some(f) = frame {
                    for k in [0, 3] {
                        let p = [ends[k], ends[k + 1], ends[k + 2], 1.0, 0.0, 0.0, 0.0];
                        for (x, y) in v[k..k + 3].iter_mut().zip(frame_accum(f, p)) {
                            *x = y as f32;
                        }
                    }
                }
                fromto = Some([v[0], v[1], v[2], v[3], v[4], v[5]]);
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
                return Err(RobotLoadError::Invalid(format!(
                    "geom {:?}: fromto requires capsule, cylinder, box or ellipsoid",
                    a.get("name").cloned().unwrap_or_default()
                )));
            }
        }

        // A primitive fitted to a mesh: here to the mesh's box.
        let mut fit = None;
        let mut size = size.clone();
        if !matches!(ty, "mesh" | "sdf" | "hfield")
            && let Some(name) = a.get("mesh")
        {
            let Some(mesh) = ctx.meshes.get(name) else {
                model.warn_once(format!(
                    "MJCF: mesh {name:?} is not available; its geoms are left out"
                ));
                continue;
            };
            if fromto.is_some()
                || !matches!(ty, "sphere" | "capsule" | "cylinder" | "ellipsoid" | "box")
            {
                return Err(RobotLoadError::Invalid(format!(
                    "geom: a {ty} cannot be fitted to a mesh"
                )));
            }
            let scale = first64(&a, "fitscale")?.unwrap_or(1.0);
            fit = Some(super::MeshFit {
                aabb: ctx.compiler.fitaabb,
                scale,
            });
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            if let Some(p) = mesh.get_attribute("position") {
                for (i, x) in p.array.iter().enumerate() {
                    lo[i % 3] = lo[i % 3].min(*x);
                    hi[i % 3] = hi[i % 3].max(*x);
                }
            }
            let h = [0, 1, 2].map(|k| (hi[k] - lo[k]) / 2.0 * scale as f32);
            let mid = [0, 1, 2].map(|k| (hi[k] + lo[k]) / 2.0);
            let r = pose.rotation;
            let q = [r.w, r.x, r.y, r.z].map(f64::from);
            pose.position = pose.position + vector(rot_vec_quat(mid.map(f64::from), q));
            size = match ty {
                "sphere" => vec![h[0].max(h[1]).max(h[2])],
                "capsule" => vec![h[0].max(h[1]), (h[2] - h[0].max(h[1])).max(0.0)],
                "cylinder" => vec![h[0].max(h[1]), h[2]],
                _ => h.to_vec(),
            };
            half_length = size.get(1).copied().unwrap_or(0.0);
        }
        let s = |i: usize| size.get(i).copied().unwrap_or(0.0);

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
            // With `fromto`, a box or ellipsoid is `size[0]` across and
            // half the span long (MuJoCo's `size[1] = size[0]`).
            "box" if fromto.is_some() => GeomShape::Box {
                half_extents: Vector3::new(s(0), s(0), half_length),
            },
            "ellipsoid" if fromto.is_some() => GeomShape::Ellipsoid {
                radii: Vector3::new(s(0), s(0), half_length),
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
            "mesh" | "sdf" => {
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
                    Some(f) => {
                        // An instance at the scale of its frames.
                        let g = super::gauge::Gauge::of_element(&a);
                        if g.is_identity() {
                            GeomShape::HeightField { field: f.clone() }
                        } else {
                            let mut h = (**f).clone();
                            let size: Vec<f64> = h
                                .size
                                .iter()
                                .map(|&x| {
                                    h.exact.get(x).unwrap_or_else(|| {
                                        x.to_string().parse().unwrap_or(x as f64)
                                    }) * g.shape
                                })
                                .collect();
                            h.size = [0, 1, 2, 3].map(|k| size[k] as f32);
                            h.exact = Exact::numbers(&size);
                            GeomShape::HeightField { field: Arc::new(h) }
                        }
                    }
                    None => {
                        model.warn_once(format!(
                            "MJCF: height field {name:?} is not available; its geoms are left out"
                        ));
                        continue;
                    }
                }
            }
            other => {
                model.refuse(format!(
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
        let mut surfacevel = [0.0; 6];
        if let Some(v) = a.get("surfacevel") {
            for (k, x) in doubles(v)?.into_iter().take(6).enumerate() {
                surfacevel[k] = x;
            }
        }
        let (lo, hi) = ctx.compiler.inertiagrouprange;
        let counts_for_mass = (lo..=hi).contains(&group);
        let shell_inertia = a.get("shellinertia").is_some_and(|v| v == "true");
        if shell_inertia && (ty == "mesh" || ty == "sdf") {
            return Err(RobotLoadError::Invalid(
                "for mesh geoms, inertia should be specified in the mesh asset".into(),
            ));
        }
        if counts_for_mass
            && let Some(m) = super::inertia::geom_inertial(
                &shape,
                num("mass"),
                num("density").unwrap_or(1000.0),
                shell_inertia,
            )
        {
            masses.push((m, pose));
        }
        out.push(RobotGeom {
            contact,
            fluid,
            surfacevel,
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
            fromto,
            exact: Some(exact),
            numbers: Exact::of(lone(&a)),
            fit,
            shell_inertia,
            counts_for_mass,
            mesh: (ty == "mesh" || ty == "sdf" || fit.is_some())
                .then(|| a.get("mesh").and_then(|n| ctx.mesh_sources.get(n).cloned()))
                .flatten()
                .map(|m| {
                    // An instance at the scale of its frames (`instancemap_`).
                    let g = super::gauge::Gauge::of_element(&a);
                    if g.is_identity() {
                        return m;
                    }
                    let mut m = (*m).clone();
                    for s in &mut m.scale {
                        *s *= g.shape;
                    }
                    Arc::new(m)
                }),
            sdf: ty == "sdf",
            sdf_plugin: (ty == "sdf")
                .then(|| g.find_child("plugin").and_then(|p| sdf_plugin_of(p, ctx)))
                .flatten(),
        });
    }
    Ok(out)
}

/// `<actuator>`: every kind MuJoCo has, as a motor, position or velocity
/// servo when it is one, else as its general model (gain, bias, dynamics).
fn read_actuators(a: &Element, ctx: &Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    for e in &a.children {
        let tag = e.name.as_str();
        let mut pid = None;
        let mut attrs = match ctx.resolve_actuator(e) {
            Ok(a) => a,
            Err(why) => {
                model.refuse(format!("MJCF: {why}"));
                continue;
            }
        };
        let scaled_tag = gauge_actuator(tag, &mut attrs, ctx)?;
        let tag = scaled_tag.as_str();
        let attrs = attrs;
        let mut exact = Exact::of(lone(&attrs));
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
        // Double-precision values, as MuJoCo's compiler reads them.
        let num64 = |k: &str| -> Option<f64> {
            attrs
                .get(k)
                .and_then(|v| v.split_whitespace().next()?.parse().ok())
        };
        let nums64 = |k: &str, n: usize| -> Option<Vec<f64>> {
            attrs.get(k).map(|v| {
                let mut x: Vec<f64> = v
                    .split_whitespace()
                    .filter_map(|t| t.parse().ok())
                    .collect();
                x.resize(n, 0.0);
                x
            })
        };
        let range64 = |r: &str, limited: Option<&str>| -> Option<(f64, f64)> {
            let v = nums64(r, 2)?;
            let on = match limited.and_then(|l| attrs.get(l)).map(String::as_str) {
                Some("true") => true,
                Some("false") => false,
                _ => ctx.compiler.autolimits || limited.is_none(),
            };
            (on && v[0] < v[1]).then_some((v[0], v[1]))
        };
        // `inheritrange`: a servo's setpoint range from its joint's or
        // tendon's, scaled about its middle.
        let inherited = |scale: f64| -> Option<(f64, f64)> {
            if scale <= 0.0 {
                return None;
            }
            let r = if let Some(j) = attrs.get("joint") {
                model
                    .bodies
                    .iter()
                    .flat_map(|b| &b.joints)
                    .find(|x| &x.name == j)?
                    .range?
            } else if let Some(t) = attrs.get("tendon") {
                model.tendons.iter().find(|x| &x.name == t)?.range?
            } else {
                return None;
            };
            // The f32 range as the decimal it was written as.
            let f = |x: f32| -> f64 { format!("{x}").parse().unwrap_or(x as f64) };
            let (lo, hi) = (f(r.0), f(r.1));
            let mean = 0.5 * (hi + lo);
            let radius = 0.5 * (hi - lo) * scale;
            Some((mean - radius, mean + radius))
        };
        let mut native = None;
        let kind = match tag {
            "pid" => {
                let kp = num64("kp").unwrap_or(0.0);
                let mut biasprm = [0.0; 10];
                biasprm[1] = -kp;
                if let Some(kv) = num64("kv") {
                    biasprm[2] = -kv;
                }
                if let Some(r) = num64("dampratio") {
                    biasprm[2] = r;
                }
                let ki = num64("ki").unwrap_or(0.0);
                let slew = num64("slewmax").unwrap_or(0.0);
                let mut gainprm = [0.0; 10];
                let mut dynprm = [0.0; 10];
                gainprm[0] = ki;
                dynprm[1] = slew;
                if ki != 0.0 {
                    dynprm[0] = num64("imax").unwrap_or(0.0);
                }
                let spec = match input_spec(attrs.get("input"))? {
                    0 => 1 | 2,
                    s if s & !(1 | 2 | 4) != 0 => {
                        return Err(RobotLoadError::Invalid(format!(
                            "actuator {name:?}: pid inputs are a subset of [pos, vel, ff]"
                        )));
                    }
                    s => s,
                };
                if (ki > 0.0 || slew > 0.0) && spec & 1 == 0 {
                    return Err(RobotLoadError::Invalid(format!(
                        "actuator {name:?}: pid controller states require the pos input"
                    )));
                }
                let pos = range64("posrange", Some("ctrllimited"))
                    .or(range64("ctrlrange", Some("ctrllimited")))
                    .or(inherited(num64("inheritrange").unwrap_or(0.0)));
                let mut ranges = Vec::new();
                if spec & 1 != 0 {
                    ranges.push(pos);
                }
                if spec & 2 != 0 {
                    ranges.push(range64("velrange", None));
                }
                if spec & 4 != 0 {
                    ranges.push(range64("ffrange", None));
                }
                native = Some(Box::new(super::NativeActuator {
                    kind: super::NativeKind::Pid,
                    dynprm,
                    gainprm,
                    biasprm,
                    actdim: (slew > 0.0) as usize + (ki > 0.0) as usize,
                    ctrlspec: spec,
                    ctrlranges: ranges,
                    forcerange: None,
                }));
                // Elsewhere, a plain servo on the position setpoint.
                ActuatorKind::Position {
                    kp: kp as f32,
                    kv: (-biasprm[2]).max(0.0) as f32,
                }
            }
            "orientation" => {
                let kp = num64("kp").unwrap_or(1.0);
                let mut gainprm = [0.0; 10];
                let mut biasprm = [0.0; 10];
                gainprm[0] = kp;
                biasprm[1] = -kp;
                if let Some(kv) = num64("kv") {
                    biasprm[2] = -kv;
                }
                if let Some(r) = num64("dampratio") {
                    biasprm[2] = r;
                }
                let quat = attrs.get("input").is_some_and(|v| v == "quat");
                native = Some(Box::new(super::NativeActuator {
                    kind: super::NativeKind::So3,
                    dynprm: [0.0; 10],
                    gainprm,
                    biasprm,
                    actdim: 0,
                    ctrlspec: if quat { 2 } else { 1 },
                    ctrlranges: vec![None; if quat { 4 } else { 3 }],
                    forcerange: None,
                }));
                // Not modelled by the body-coordinate world: no force there.
                ActuatorKind::Motor { gain: 0.0 }
            }
            "dcmotor" => {
                let range = range64("ctrlrange", Some("ctrllimited"));
                let spec = input_spec(attrs.get("input"))?;
                let n = dcmotor(&num64, &nums64, spec, range)
                    .map_err(|e| RobotLoadError::Invalid(format!("actuator {name:?}: {e}")))?;
                let k_over_r = (n.gainprm[1] / n.gainprm[0]) as f32;
                // Elsewhere, its stall torque per volt; a controller's
                // setpoints are no voltage.
                let gain = if n.ctrlspec == 8 { k_over_r } else { 0.0 };
                native = Some(Box::new(n));
                ActuatorKind::Motor { gain }
            }
            "motor" => ActuatorKind::Motor { gain: 1.0 },
            "position" => {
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
            "intvelocity" => {
                let mut k = general(
                    ActuatorDynamics::Integrator,
                    ActuatorGain::Fixed(kp),
                    ActuatorBias::Affine([0.0, -kp, -kv]),
                )?;
                // The setpoint it integrates is what is limited.
                if let (ActuatorKind::General(g), Some((lo, hi))) =
                    (&mut k, inherited(num64("inheritrange").unwrap_or(0.0)))
                {
                    g.act_range = Some((lo as f32, hi as f32));
                }
                k
            }
            "damper" => general(
                ActuatorDynamics::None,
                ActuatorGain::Affine([0.0, 0.0, -num("kv").unwrap_or(1.0)]),
                ActuatorBias::None,
            )?,
            "cylinder" => {
                let area = match num("diameter") {
                    Some(d) => {
                        let area = std::f32::consts::PI / 4.0 * d * d;
                        let d = num64("diameter").unwrap_or(0.0);
                        exact.put(area, std::f64::consts::PI / 4.0 * d * d);
                        area
                    }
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
                    "user" => ActuatorDynamics::User,
                    other => {
                        model.refuse(format!(
                            "MJCF: actuator dynamics {other:?} are not modelled"
                        ));
                        continue;
                    }
                };
                let gaintype = match attrs.get("gaintype").map_or("fixed", String::as_str) {
                    "fixed" => ActuatorGain::Fixed(g(0)),
                    "affine" => ActuatorGain::Affine([g(0), g(1), g(2)]),
                    "muscle" => ActuatorGain::Muscle(MuscleParams::from_prm(&gain)),
                    "user" => ActuatorGain::User,
                    other => {
                        model.refuse(format!("MJCF: actuator gain {other:?} is not modelled"));
                        continue;
                    }
                };
                let biastype = match attrs.get("biastype").map_or("none", String::as_str) {
                    "none" => ActuatorBias::None,
                    "affine" => ActuatorBias::Affine([b(0), b(1), b(2)]),
                    "muscle" => ActuatorBias::Muscle(MuscleParams::from_prm(&bias)),
                    "user" => ActuatorBias::User,
                    other => {
                        model.refuse(format!("MJCF: actuator bias {other:?} is not modelled"));
                        continue;
                    }
                };
                // The plain shapes keep their exact, implicit mappings: a
                // position servo is one whose bias is the gain's negative to
                // the last digit.
                let double = |k: &str, i: usize, d: f64| -> Result<f64, RobotLoadError> {
                    let v = attrs.get(k).map(|v| super::doubles(v)).transpose()?;
                    Ok(v.and_then(|v| v.get(i).copied()).unwrap_or(d))
                };
                let servo = double("biasprm", 0, 0.0)? == 0.0
                    && double("biasprm", 1, 0.0)? == -double("gainprm", 0, 1.0)?;
                match (dynamics, gaintype, biastype) {
                    (ActuatorDynamics::None, ActuatorGain::Fixed(g0), ActuatorBias::None) => {
                        ActuatorKind::Motor { gain: g0 }
                    }
                    (
                        ActuatorDynamics::None,
                        ActuatorGain::Fixed(g0),
                        ActuatorBias::Affine([_, _, b2]),
                    ) if servo => ActuatorKind::Position { kp: g0, kv: -b2 },
                    (d, g, b) => general(d, g, b)?,
                }
            }
            "plugin" => {
                // An actuator plugin; MuJoCo's PID controller is modelled.
                let (plugin, mut config) = match attrs
                    .get("instance")
                    .and_then(|n| ctx.plugin_instances.get(n))
                {
                    Some((p, c)) => (p.clone(), c.clone()),
                    None => (
                        attrs.get("plugin").cloned().unwrap_or_default(),
                        HashMap::new(),
                    ),
                };
                for c in e.find_children("config") {
                    if let (Some(k), Some(v)) = (c.attributes.get("key"), c.attributes.get("value"))
                    {
                        config.insert(k.clone(), v.clone());
                    }
                }
                if plugin != "mujoco.pid" {
                    model.refuse(format!("MJCF: actuator plugin {plugin:?} is not modelled"));
                    continue;
                }
                let get = |k: &str| config.get(k).and_then(|v| v.trim().parse::<f64>().ok());
                let ki = get("ki").unwrap_or(0.0);
                pid = Some(super::PidPlugin {
                    kp: get("kp").unwrap_or(0.0),
                    ki,
                    kd: get("kd").unwrap_or(0.0),
                    // MuJoCo keeps the integral's limit, the force's over ki.
                    imax: get("imax").filter(|_| ki != 0.0).map(|x| x / ki),
                    slewmax: get("slewmax"),
                });
                let dyn0 = list("dynprm")?.first().copied().unwrap_or(1.0);
                let dynamics = match attrs.get("dyntype").map_or("none", String::as_str) {
                    "none" => ActuatorDynamics::None,
                    "integrator" => ActuatorDynamics::Integrator,
                    "filter" => ActuatorDynamics::Filter { tau: dyn0 },
                    "filterexact" => ActuatorDynamics::FilterExact { tau: dyn0 },
                    other => {
                        model.refuse(format!(
                            "MJCF: PID input dynamics {other:?} are not modelled"
                        ));
                        continue;
                    }
                };
                general(dynamics, ActuatorGain::Fixed(0.0), ActuatorBias::None)?
            }
            other => {
                model.refuse(format!("MJCF: {other} actuators are not modelled"));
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
            (Some(j), ..)
                if attrs.contains_key("jointinparent") && !attrs.contains_key("joint") =>
            {
                ActuatorTarget::JointInParent(j.clone())
            }
            (Some(j), ..) => ActuatorTarget::Joint(j.clone()),
            (None, Some(t), ..) => ActuatorTarget::Tendon(t.clone()),
            (None, None, Some(site), _) => ActuatorTarget::Site {
                site: site.clone(),
                refsite: attrs.get("refsite").cloned(),
                gear: gear6,
            },
            (None, None, None, Some(b)) => ActuatorTarget::Body(b.clone()),
            _ => match (attrs.get("cranksite"), attrs.get("slidersite")) {
                (Some(c), Some(s)) => {
                    let rod = attrs
                        .get("cranklength")
                        .and_then(|v| v.trim().parse::<f32>().ok())
                        .unwrap_or(0.0);
                    if rod <= 0.0 {
                        return Err(RobotLoadError::Invalid(format!(
                            "actuator {name:?}: slider-crank needs a positive cranklength"
                        )));
                    }
                    ActuatorTarget::SliderCrank {
                        crank: c.clone(),
                        slider: s.clone(),
                        rod,
                    }
                }
                _ => {
                    model.warn_once(format!("MJCF: actuator {name:?} drives nothing; left out"));
                    continue;
                }
            },
        };
        let gear = if matches!(target, ActuatorTarget::Site { .. }) {
            1.0
        } else {
            gear6[0]
        };
        let damping = list("damping")?;
        let damping = [0, 1, 2].map(|i| damping.get(i).copied().unwrap_or(0.0));
        let mut ctrl_range = range("ctrlrange", "ctrllimited")?;
        let mut force_range = range("forcerange", "forcelimited")?;
        let inheritrange = num64("inheritrange").unwrap_or(0.0);
        if inheritrange > 0.0 && tag == "position" {
            ctrl_range = inherited(inheritrange).map(|(a, b)| (a as f32, b as f32));
        }
        if let Some(n) = &native
            && n.kind == super::NativeKind::Pid
        {
            ctrl_range = n
                .ctrlranges
                .first()
                .copied()
                .flatten()
                .map(|(a, b)| (a as f32, b as f32));
        }
        if let Some(n) = &native
            && n.kind == super::NativeKind::DcMotor
        {
            ctrl_range = n
                .ctrlranges
                .first()
                .copied()
                .flatten()
                .map(|(a, b)| (a as f32, b as f32));
            force_range = n.forcerange.map(|(a, b)| (a as f32, b as f32));
        }
        // A built-in controller's activations, as it counts them.
        if let Some(n) = native.as_deref()
            && let Some(last) = ctx.actscales.borrow_mut().last_mut()
        {
            last.1 = n.actdim;
        }
        model.actuators.push(RobotActuator {
            name,
            target,
            kind,
            gear,
            gear_full: gear6,
            group: attrs
                .get("group")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0),
            ctrl_range,
            force_range,
            delay: read_delay(&attrs)?,
            pid,
            native,
            prm_exact: if tag == "general" {
                let prm = |k: &str| attrs.get(k).map_or(Ok(Vec::new()), |v| doubles(v));
                let prm = [prm("dynprm")?, prm("gainprm")?, prm("biasprm")?];
                let short = |x: &f64| (*x as f32).to_string().parse() == Ok(*x);
                (!prm.iter().flatten().all(short)).then(|| Box::new(prm))
            } else {
                None
            },
            // A DC motor always reads its states' next values.
            actearly: attrs.get("actearly").is_some_and(|v| v == "true") || tag == "dcmotor",
            damping,
            armature: num("armature").unwrap_or(0.0),
            dampratio: num("dampratio").filter(|_| matches!(tag, "position" | "intvelocity")),
            inheritrange: (inheritrange > 0.0 && matches!(tag, "position" | "intvelocity" | "pid"))
                .then_some(inheritrange as f32),
            exact,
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
        note_gauge(ctx, "site", &a, false);

        let mut a = a;
        let given = match a.get("size") {
            Some(v) => doubles(v)?,
            None => Vec::new(),
        };
        let mut size = [0, 1, 2].map(|k| given.get(k).copied().unwrap_or(0.005));
        // From one point to another: its length, middle and z axis
        // (`ResolveFromTo`).
        if let Some(ft) = a.remove("fromto") {
            let ends = doubles(&ft)?;
            let ty = a.get("type").map_or("sphere", String::as_str);
            if ends.len() != 6 || !matches!(ty, "capsule" | "cylinder" | "box" | "ellipsoid") {
                return Err(RobotLoadError::Invalid(format!(
                    "site {:?}: fromto requires capsule, cylinder, box or ellipsoid",
                    a.get("name").cloned().unwrap_or_default()
                )));
            }
            let mut along = [0, 1, 2].map(|k| ends[k] - ends[k + 3]);
            size[1] = normvec(&mut along) / 2.0;
            if matches!(ty, "box" | "ellipsoid") {
                size[2] = size[1];
                size[1] = size[0];
            }
            let text = |v: [f64; 3]| format!("{} {} {}", v[0], v[1], v[2]);
            a.insert(
                "pos".into(),
                text([0, 1, 2].map(|k| (ends[k] + ends[k + 3]) / 2.0)),
            );
            a.insert("zaxis".into(), text(along));
            for k in ["quat", "axisangle", "euler", "xyaxes"] {
                a.remove(k);
            }
        }
        let s = |i: usize| size[i] as f32;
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
        let mesh = a
            .get("mesh")
            .and_then(|n| ctx.mesh_sources.get(n).cloned())
            .map(|m| {
                // An instance at the scale of its frames.
                let g = super::gauge::Gauge::of_element(&a);
                if g.is_identity() {
                    return m;
                }
                let mut m = (*m).clone();
                for s in &mut m.scale {
                    *s *= g.shape;
                }
                Arc::new(m)
            });
        if a.contains_key("mesh") && mesh.is_none() {
            ctx.mesh_sites.borrow_mut().push(name.clone());
        }
        model.sites.push(RobotSite {
            name,
            body,
            pose: ctx.pose(&a)?,
            zone,
            exact: Exact::numbers(&size),
            mesh,
        });
    }
    Ok(())
}

/// An actuator's `input` tokens (`ReadInputSpec`): one bit each, in MuJoCo's
/// order; 16 for `none`, 0 when not given.
fn input_spec(v: Option<&String>) -> Result<u8, RobotLoadError> {
    let Some(v) = v else { return Ok(0) };
    if v.trim() == "none" {
        return Ok(16);
    }
    let mut spec = 0u8;
    for w in v.split_whitespace() {
        let bit = match w {
            "pos" => 1,
            "vel" => 2,
            "ff" => 4,
            "voltage" => 8,
            "pressure" => 32,
            _ => {
                return Err(RobotLoadError::Invalid(format!(
                    "invalid actuator input {w:?}"
                )));
            }
        };
        if bit <= spec {
            return Err(RobotLoadError::Invalid(
                "inputs must be listed in canonical order [pos, vel, ff, voltage, pressure]".into(),
            ));
        }
        spec |= bit;
    }
    Ok(spec)
}

/// `<dcmotor>` in MuJoCo's parameters (`mjs_setToDCMotor`): the motor
/// constant and resistance (or what they follow from: a nominal voltage,
/// stall torque and no-load speed), saturation, inductance, cogging, a
/// built-in controller, a thermal model and LuGre friction. `input` is its
/// control signature (0: a voltage), every input in `range`.
fn dcmotor(
    num: &dyn Fn(&str) -> Option<f64>,
    nums: &dyn Fn(&str, usize) -> Option<Vec<f64>>,
    input: u8,
    range: Option<(f64, f64)>,
) -> Result<super::NativeActuator, String> {
    const CONTROLLER: u8 = 1 | 2 | 4;
    const VOLTAGE: u8 = 8;
    const NONE: u8 = 16;
    let input = if input == 0 { VOLTAGE } else { input };
    let motorconst = nums("motorconst", 2);
    let nominal = nums("nominal", 3);
    let saturation = nums("saturation", 3);
    let inductance = nums("inductance", 2);
    let cogging = nums("cogging", 3);
    let controller = nums("controller", 6);
    let thermal = nums("thermal", 6);
    let lugre = nums("lugre", 5);
    let mut r = num("resistance").unwrap_or(0.0);
    let kt = motorconst.as_ref().map_or(0.0, |m| m[0]);
    let mut ke = motorconst.as_ref().map_or(0.0, |m| m[1]);
    if kt < 0.0 || ke < 0.0 {
        return Err("DC motor: motor constants must be non-negative".into());
    }
    let (vn, tau0, omega0) = nominal
        .as_ref()
        .map_or((0.0, 0.0, 0.0), |n| (n[0], n[1], n[2]));
    let b = nums("damping", 3).map_or(0.0, |d| d[0]);
    if vn > 0.0 && ke <= 0.0 && omega0 > 0.0 {
        if b > 0.0 && r > 0.0 {
            let disc = vn * vn - 4.0 * r * b * omega0 * omega0;
            ke = if disc > 0.0 {
                (vn + disc.sqrt()) / (2.0 * omega0)
            } else {
                vn / omega0
            };
        } else if b > 0.0 && tau0 > 0.0 {
            let exact = vn / omega0 - vn * b / tau0;
            ke = if exact > 0.0 { exact } else { vn / omega0 };
        } else {
            ke = vn / omega0;
        }
    }
    let k = if kt > 0.0 && ke > 0.0 {
        (kt * ke).sqrt()
    } else if kt > 0.0 {
        kt
    } else {
        ke
    };
    if r == 0.0 && vn > 0.0 && tau0 > 0.0 && k > 0.0 {
        r = k * vn / tau0;
    }
    // No constant decouples the electrical branch of a passive motor.
    if k <= 0.0 && input != NONE {
        return Err("DC motor: motor constant K must be positive".into());
    }
    if r <= 0.0 {
        return Err("DC motor: resistance R must be positive".into());
    }
    let (mut dynprm, mut gainprm, mut biasprm) = ([0.0; 10], [0.0; 10], [0.0; 10]);
    gainprm[0] = r;
    gainprm[1] = k;
    let c = |i: usize| controller.as_ref().map_or(0.0, |c| c[i]);
    gainprm[4] = c(0);
    gainprm[5] = c(1);
    gainprm[6] = c(2);
    dynprm[7] = c(3);
    dynprm[8] = c(4);
    if c(5) > 0.0 {
        gainprm[7] = c(5);
    }
    let mut force = None;
    if let Some(s) = &saturation {
        if s[0] > 0.0 || s[1] > 0.0 {
            let mut tmax = s[0];
            if tmax == 0.0 && s[1] > 0.0 {
                if k <= 0.0 {
                    return Err("DC motor: current limit requires a positive motor constant".into());
                }
                tmax = k * s[1];
            }
            force = Some((-tmax, tmax));
        }
        if s[2] > 0.0 {
            dynprm[1] = s[2];
        }
    }
    if let Some(cg) = &cogging {
        biasprm[..3].copy_from_slice(&cg[..3]);
    }
    let mut actdim = 0;
    if let Some(ind) = &inductance {
        if ind[0] < 0.0 {
            return Err("DC motor: inductance must be non-negative".into());
        }
        if ind[1] < 0.0 {
            return Err("DC motor: electrical time constant must be non-negative".into());
        }
    }
    let te = match &inductance {
        Some(ind) if ind[0] > 0.0 => ind[0] / r,
        Some(ind) => ind[1],
        None => 0.0,
    };
    dynprm[0] = te;
    actdim += (te > 0.0) as usize;
    actdim += (c(3) > 0.0) as usize;
    actdim += (c(1) > 0.0) as usize;
    if let Some(t) = &thermal
        && (t[0] > 0.0 || t[1] > 0.0 || t[2] > 0.0)
    {
        // Any two of the three; the time constant before the capacitance.
        let (mut rt, mut cap, tth) = (t[0], t[1], t[2]);
        if tth > 0.0 && rt > 0.0 {
            cap = tth / rt;
        } else if tth > 0.0 && cap > 0.0 && rt == 0.0 {
            rt = tth / cap;
        }
        if rt <= 0.0 {
            return Err("DC motor: thermal resistance must be positive".into());
        }
        if cap <= 0.0 {
            return Err("DC motor: thermal capacitance must be positive".into());
        }
        dynprm[2] = rt;
        dynprm[3] = cap;
        dynprm[4] = t[5];
        gainprm[2] = t[3];
        gainprm[3] = t[4];
        actdim += 1;
    }
    if let Some(l) = &lugre
        && l[0] > 0.0
    {
        dynprm[5] = l[0];
        dynprm[6] = l[1];
        biasprm[3] = l[2];
        biasprm[4] = l[3];
        biasprm[5] = l[4];
        actdim += 1;
    }
    // The compiler's checks: a torque-space controller divides by the motor
    // constant, and its gains and states need its inputs.
    if input != NONE && input & !(CONTROLLER | VOLTAGE) != 0 {
        return Err("dcmotor inputs are 'none' or a subset of [pos, vel, ff, voltage]".into());
    }
    let controlled = input != NONE && input & CONTROLLER != 0;
    if controlled && k <= 0.0 {
        return Err("dcmotor controller inputs require a positive motor constant".into());
    }
    if !controlled && (c(0) != 0.0 || c(1) != 0.0 || c(2) != 0.0) {
        return Err("dcmotor controller gains require a controller input [pos, vel, ff]".into());
    }
    if c(1) > 0.0 && (input == NONE || input & 1 == 0) {
        return Err("dcmotor integral gain requires the pos input".into());
    }
    if !controlled && c(3) > 0.0 {
        return Err("dcmotor slew rate limiting requires a controller input [pos, vel, ff]".into());
    }
    let inputs = (input & (CONTROLLER | VOLTAGE)).count_ones() as usize;
    Ok(super::NativeActuator {
        kind: super::NativeKind::DcMotor,
        dynprm,
        gainprm,
        biasprm,
        actdim,
        ctrlspec: input,
        ctrlranges: vec![range; inputs],
        forcerange: force,
    })
}

/// `<sensor>`: those that read what a rigid-body simulation has. The rest are
/// named in the warnings.
/// MuJoCo's `touch_grid` sensor plugin, with its limits; `None` for what
/// it would not start with.
fn touch_grid(s: &Element, instance: Option<&HashMap<String, String>>) -> Option<SensorKind> {
    let mut config = instance.cloned().unwrap_or_default();
    for c in s.find_children("config") {
        if let (Some(k), Some(v)) = (c.attributes.get("key"), c.attributes.get("value")) {
            config.insert(k.clone(), v.clone());
        }
    }
    let list = |k: &str| {
        config
            .get(k)
            .and_then(|v| doubles(v).ok())
            .unwrap_or_default()
    };
    let one = |k: &str| list(k).first().copied().unwrap_or(0.0);
    let (size, fov, gamma) = (list("size"), list("fov"), one("gamma"));
    let channels = if one("nchannel") == 0.0 {
        1.0
    } else {
        one("nchannel")
    };
    let (&[sx, sy], &[fx, fy]) = (&size[..], &fov[..]) else {
        return None;
    };
    let fine = (1.0..=6.0).contains(&channels)
        && sx >= 1.0
        && sy >= 1.0
        && sx * sy * channels <= i32::MAX as f64
        && fx > 0.0
        && fx <= 180.0
        && fy > 0.0
        && fy <= 90.0
        && (0.0..=1.0).contains(&gamma)
        && s.attributes.get("objtype").is_some_and(|t| t == "site");
    fine.then(|| SensorKind::TouchGrid {
        site: s.attributes.get("objname").cloned().unwrap_or_default(),
        size: [sx as usize, sy as usize],
        fov: [fx, fy],
        gamma,
        channels: channels as usize,
    })
}

/// A `<contact>` sensor's attributes, or what MuJoCo refuses them for.
fn contact_spec(a: &Attrs) -> Result<ContactSpec, String> {
    const FIELDS: [&str; 9] = [
        "found", "force", "torque", "dist", "pos", "normal", "tangent", "linvel", "angvel",
    ];
    let opt = |key: &str| a.get(key).cloned();
    // The fields, in this order only (`read_ordered_mask`).
    let asked = a.get("data").map_or("found", String::as_str);
    let mut data = [false; 9];
    let mut next = 0;
    for word in asked.split_whitespace() {
        let i = FIELDS
            .iter()
            .position(|f| *f == word)
            .ok_or_else(|| format!("invalid data {word:?}"))?;
        if i < next {
            return Err(format!(
                "data attributes must be in order: {}",
                FIELDS.join(", ")
            ));
        }
        data[i] = true;
        next = i + 1;
    }
    let reduce = match a.get("reduce").map(String::as_str) {
        None | Some("none") => ContactReduce::None,
        Some("mindist") => ContactReduce::MinDist,
        Some("maxforce") => ContactReduce::MaxForce,
        Some("netforce") => ContactReduce::NetForce,
        Some(other) => return Err(format!("invalid reduce {other:?}")),
    };
    if reduce == ContactReduce::NetForce && (data[7] || data[8]) {
        return Err("netforce reduction is incompatible with linvel or angvel".into());
    }
    let num = a.get("num").map_or("1", |v| v.trim());
    let num: i32 = num
        .parse()
        .map_err(|_| format!("num {num:?} is not a whole number"))?;
    if num <= 0 {
        return Err("'num' must be positive".into());
    }
    Ok(ContactSpec {
        geom1: opt("geom1"),
        geom2: opt("geom2"),
        body1: opt("body1"),
        body2: opt("body2"),
        subtree1: opt("subtree1"),
        subtree2: opt("subtree2"),
        site: opt("site"),
        num: num as usize,
        data,
        reduce,
    })
}

fn read_sensors(
    e: &Element,
    plugins: &HashMap<String, (String, HashMap<String, String>)>,
    meshes: &HashMap<String, Arc<super::MeshSource>>,
    gauged: &HashMap<String, (super::gauge::Gauge, bool)>,
    model: &mut RobotModel,
) {
    for (k, s) in e.children.iter().enumerate() {
        let mut scaled = s.attributes.clone();
        sensor_gauge(&s.name, &mut scaled, gauged);
        let a = &scaled;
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
            match (
                opt(&format!("geom{n}")),
                opt(&format!("body{n}")),
                opt(&format!("site{n}")),
            ) {
                (Some(g), ..) => Some(GeomSet::Geom(g)),
                (None, Some(b), _) => Some(GeomSet::Body(b)),
                (None, None, Some(s)) => Some(GeomSet::Site(s)),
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
            "rangefinder" => {
                let mut fields = 0u8;
                for w in get("data").split_whitespace() {
                    if let Some(k) = super::RAY_FIELDS.iter().position(|f| f.0 == w) {
                        fields |= 1 << k;
                    }
                }
                match (opt("site"), opt("camera")) {
                    (Some(s), _) if fields <= 1 => Some(SensorKind::Rangefinder(s)),
                    (Some(s), _) => Some(SensorKind::Rays {
                        object: SensorObject::Site(s),
                        fields,
                    }),
                    (None, Some(c)) => Some(SensorKind::Rays {
                        object: SensorObject::Camera(c),
                        fields: fields.max(1),
                    }),
                    _ => None,
                }
            }
            "plugin"
                if get("plugin") == "mujoco.sensor.touch_grid"
                    || plugins
                        .get(&get("instance"))
                        .is_some_and(|p| p.0 == "mujoco.sensor.touch_grid") =>
            {
                touch_grid(s, plugins.get(&get("instance")).map(|p| &p.1))
            }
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
                enclosed: get("enclosed") == "true",
            }),
            "distance" | "normal" | "fromto" | "geomdist" | "geomnormal" | "geomfromto" => side(1)
                .zip(side(2))
                .map(|(from, to)| match s.name.trim_start_matches("geom") {
                    "distance" | "dist" => SensorKind::GeomDist { from, to },
                    "normal" => SensorKind::GeomNormal { from, to },
                    _ => SensorKind::GeomFromTo { from, to },
                }),
            "e_potential" => Some(SensorKind::EnergyPotential),
            "e_kinetic" => Some(SensorKind::EnergyKinetic),
            "clock" => Some(SensorKind::Clock),
            "tactile" => match (opt("geom"), a.get("mesh").and_then(|n| meshes.get(n))) {
                (Some(geom), Some(source)) => Some(SensorKind::Tactile {
                    geom,
                    mesh: get("mesh"),
                    source: Some(source.clone()),
                }),
                _ => {
                    model.warn_once(
                        "MJCF: tactile sensors need a geom and a mesh; one without is left out"
                            .into(),
                    );
                    None
                }
            },
            "user" => Some(SensorKind::User {
                dim: a
                    .get("dim")
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(1),
            }),
            "contact" => match contact_spec(a) {
                Ok(spec) => Some(SensorKind::Contact(spec)),
                Err(what) => {
                    model.refuse(format!("MJCF: contact sensor {:?}: {what}", get("name")));
                    continue;
                }
            },
            other => {
                model.refuse(format!("MJCF: {other} sensors are not modelled"));
                continue;
            }
        };
        let Some(kind) = kind else {
            model.refuse(format!(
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
                    model.refuse(format!(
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
            interval: {
                let v = a
                    .get("interval")
                    .and_then(|v| floats(v).ok())
                    .unwrap_or_default();
                [
                    v.first().copied().unwrap_or(0.0),
                    v.get(1).copied().unwrap_or(0.0),
                ]
            },
            exact: Exact::of(lone(&a)),
        });
    }
}

/// The scaled frames around a named element.
fn chain(ctx: &Ctx, kind: &str, name: Option<&String>) -> Vec<(usize, super::gauge::Gauge)> {
    name.and_then(|n| ctx.chains.borrow().get(&format!("{kind}:{n}")).cloned())
        .unwrap_or_default()
}

/// `mjCPair::ApplyGauge`: by the mean of its geoms' gauges.
fn gauge_pair(a: &mut Attrs, ctx: &Ctx) {
    use super::gauge::{fold, mean, scale};
    let g1 = fold(&chain(ctx, "geom", a.get("geom1")));
    let g2 = fold(&chain(ctx, "geom", a.get("geom2")));
    let g = mean(&g1, &g2);
    if g.is_identity() {
        return;
    }
    let fl = g.shape(1.0, 0.0);
    scale(a, "margin", None, fl, None);
    scale(a, "gap", None, fl, None);
    scale(a, "solimp", Some(&[2]), fl, None);
    scale(a, "friction", Some(&[2, 3, 4]), fl, None);
    scale(a, "adhesion", None, g.force(1.0, 1.0), None);
}

/// A joint's coordinate factor: its stretch for a slide, else 1.
fn joint_factor(ctx: &Ctx, name: Option<&String>) -> f64 {
    let Some(n) = name else { return 1.0 };
    match ctx.gauged.borrow().get(&format!("joint:{n}")) {
        Some((g, true)) => g.shape,
        _ => 1.0,
    }
}

/// `mjCTendon::ApplyGauge`: by the gauge of the lowest frame around its
/// path; a joint's coefficient by the ratio of the factors of the length
/// and of the joint's coordinate. Notes the tendon's gauge.
fn gauge_tendon(e: &Element, a: &mut Attrs, name: &str, ctx: &Ctx) -> Element {
    use super::gauge::{lowest, scale, scale_dof_forces, DEFAULT_SOLIMP};
    let mut e = e.clone();
    let chains: Vec<Vec<(usize, super::gauge::Gauge)>> = e
        .children
        .iter()
        .filter_map(|c| match c.name.as_str() {
            k @ ("joint" | "site" | "geom") => Some(chain(ctx, k, c.attributes.get(k))),
            _ => None,
        })
        .collect();
    let refs: Vec<&[(usize, super::gauge::Gauge)]> = chains.iter().map(Vec::as_slice).collect();
    let g = lowest(&refs);
    let linear = e.name != "fixed"
        || e.children.iter().any(|c| {
            c.name == "joint"
                && c.attributes
                    .get("joint")
                    .is_some_and(|j| ctx.slides.borrow().contains(j))
        });
    let fq = if linear { g.shape } else { 1.0 };
    for c in e.children.iter_mut().filter(|c| c.name == "joint") {
        let pf = fq / joint_factor(ctx, c.attributes.get("joint"));
        if pf != 1.0 {
            scale(&mut c.attributes, "coef", None, pf, Some("1"));
        }
    }
    if !g.is_identity() {
        ctx.gauged
            .borrow_mut()
            .insert(format!("tendon:{name}"), (g, linear));
        let springs_given = a
            .get("springlength")
            .is_some_and(|s| s.split_whitespace().any(|x| x != "-1"));
        if springs_given {
            scale(a, "springlength", None, fq, None);
        }
        for k in ["range", "margin"] {
            scale(a, k, None, fq, None);
        }
        for k in ["solimplimit", "solimpfriction"] {
            scale(a, k, Some(&[2]), fq, Some(DEFAULT_SOLIMP));
        }
        scale(a, "width", None, g.shape(1.0, 0.0), Some("0.003"));
        scale_dof_forces(a, &g, if linear { 1.0 } else { 0.0 });
    }
    e
}

/// A tendon's path gauge and whether its length is a length
/// (`PathGauge`, `Linear`), before the tendons are read.
fn tendon_gauge(e: &Element, ctx: &Ctx) -> (super::gauge::Gauge, bool) {
    let chains: Vec<Vec<(usize, super::gauge::Gauge)>> = e
        .children
        .iter()
        .filter_map(|c| match c.name.as_str() {
            k @ ("joint" | "site" | "geom") => Some(chain(ctx, k, c.attributes.get(k))),
            _ => None,
        })
        .collect();
    let refs: Vec<&[(usize, super::gauge::Gauge)]> = chains.iter().map(Vec::as_slice).collect();
    let linear = e.name != "fixed"
        || e.children.iter().any(|c| {
            c.name == "joint"
                && c.attributes
                    .get("joint")
                    .is_some_and(|j| ctx.slides.borrow().contains(j))
        });
    (super::gauge::lowest(&refs), linear)
}

/// `mjCActuator::ApplyGauge` on a shortcut's own attributes: the gauge of
/// its transmission's target, its coordinate `L^q` with factor `fq`; the
/// inputs' factors kept for keyframes. A motor whose gain changes becomes
/// the `<general>` it stands for. Returns the tag to read it as.
fn gauge_actuator(tag: &str, a: &mut Attrs, ctx: &Ctx) -> Result<String, RobotLoadError> {
    use super::gauge::{fold, mean, scale, Gauge};
    let nums = |a: &Attrs, k: &str| -> Vec<f64> {
        a.get(k)
            .map(|v| {
                v.split_whitespace()
                    .filter_map(|t| t.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    };
    let gear = {
        let mut g = nums(a, "gear");
        if g.is_empty() {
            g.push(1.0);
        }
        g.resize(6, 0.0);
        g
    };
    let linear6 = gear[0] != 0.0 || gear[1] != 0.0 || gear[2] != 0.0;
    let site_g = |k: &str| fold(&chain(ctx, "site", a.get(k)));
    let (mut g, mut linear, mut slide, mut free, mut site) =
        (Gauge::default(), false, false, false, false);
    if let Some(j) = a.get("joint").or_else(|| a.get("jointinparent")) {
        g = fold(&chain(ctx, "joint", Some(j)));
        slide = ctx.slides.borrow().contains(j);
        free = ctx.frees.borrow().contains(j);
        linear = slide || (free && linear6);
    } else if let Some(t) = a.get("tendon") {
        if let Some((tg, l)) = ctx.gauged.borrow().get(&format!("tendon:{t}")) {
            g = *tg;
            linear = *l;
        }
    } else if a.contains_key("cranksite") {
        g = mean(&site_g("cranksite"), &site_g("slidersite"));
        linear = true;
    } else if a.contains_key("site") {
        g = site_g("site");
        linear = linear6;
        site = true;
    } else if let Some(b) = a.get("body") {
        g = fold(&chain(ctx, "body", Some(b)));
        linear = true;
    }
    let (ctrln, actn) = actuator_counts(tag, a);
    if g.is_identity() {
        ctx.actscales
            .borrow_mut()
            .push((vec![1.0; ctrln], actn, 1.0));
        return Ok(tag.into());
    }
    let force_identity = g.length == 1.0 && g.mass == 1.0;
    let user = ["gaintype", "biastype", "dyntype"]
        .iter()
        .any(|k| a.get(*k).is_some_and(|v| v == "user"));
    if !force_identity && (user || tag == "plugin" || tag == "dcmotor") {
        return Err(RobotLoadError::Invalid(
            "the parameters of this actuator cannot be scaled; use scaling 'geometry'".into(),
        ));
    }
    let q = if linear { 1.0 } else { 0.0 };
    let fq = if !linear {
        1.0
    } else if slide {
        g.shape
    } else {
        g.shape(1.0, 0.0)
    };
    let p = 2.0 - q;
    if (site || free) && linear6 {
        scale(
            a,
            "gear",
            Some(&[3, 4, 5]),
            g.shape(1.0, 0.0),
            Some("1 0 0 0 0 0"),
        );
    }
    scale(a, "cranklength", None, g.shape(1.0, 0.0), None);
    scale(a, "lengthrange", None, fq, None);
    scale(a, "forcerange", None, g.force(p, 1.0), None);
    if let Some(text) = a.get("damping").cloned() {
        let v: Vec<String> = text
            .split_whitespace()
            .filter_map(|t| t.parse::<f64>().ok())
            .enumerate()
            .map(|(n, x)| (x * g.force(p - (n as f64 + 1.0) * q, 1.0)).to_string())
            .collect();
        a.insert("damping".into(), v.join(" "));
    }
    scale(a, "armature", None, g.force(p - q, 1.0), None);
    // Affine bias: G, G/Q, and G T/Q if negative.
    let affine_bias = |a: &mut Attrs, key: &str| {
        let mut v = nums(a, key);
        if v.is_empty() {
            return;
        }
        v.resize(3.max(v.len()), 0.0);
        v[0] *= g.force(p, 1.0);
        v[1] *= g.force(p - q, 1.0);
        if v[2] < 0.0 {
            v[2] *= g.force(p - q, 1.0);
        }
        a.insert(
            key.into(),
            v.iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(" "),
        );
    };
    let negative_kv = |a: &mut Attrs| scale(a, "kv", None, g.force(p - q, 1.0), None);
    let (mut ctrlf, mut actf) = (vec![1.0; ctrln.max(1)], 1.0);
    let mut dc_range: Option<f64> = None;
    let mut out_tag = tag.to_string();
    match tag {
        "motor" => {
            let f = g.force(p, 1.0);
            if f != 1.0 {
                out_tag = "general".into();
                a.insert("gaintype".into(), "fixed".into());
                a.insert("gainprm".into(), f.to_string());
            }
        }
        "position" | "intvelocity" | "velocity" => {
            // A setpoint of the coordinate or its rate.
            scale(
                a,
                "kp",
                None,
                g.force(p - q, 1.0),
                if tag == "velocity" { None } else { Some("1") },
            );
            if tag == "velocity" {
                scale(a, "kv", None, g.force(p - q, 1.0), Some("1"));
            } else {
                negative_kv(a);
            }
            ctrlf[0] = fq;
            if tag == "intvelocity" || a.contains_key("timeconst") {
                actf = fq;
            }
        }
        "damper" => scale(a, "kv", None, g.force(p - q, 1.0), Some("1")),
        "adhesion" => scale(a, "gain", None, g.force(p, 1.0), Some("1")),
        "cylinder" => {
            let area = match nums(a, "diameter").first() {
                Some(&d) if d >= 0.0 => std::f64::consts::PI / 4.0 * d * d,
                _ => nums(a, "area").first().copied().unwrap_or(1.0),
            };
            a.remove("diameter");
            a.insert("area".into(), (area * g.force(p + 1.0, 0.0)).to_string());
            affine_bias(a, "bias");
            ctrlf[0] = g.force(-1.0, 1.0);
            actf = ctrlf[0];
        }
        "muscle" => {
            if nums(a, "force").first().is_some_and(|f| *f > 0.0) {
                scale(a, "force", None, g.force(p, 1.0), None);
            }
        }
        "dcmotor" => {
            // Under `geometry` alone: what is a coordinate or its rate.
            let spec = input_spec(a.get("input"))?;
            if spec & (1 | 2) != 0 {
                scale(a, "controller", Some(&[3]), fq, None);
            }
            scale(a, "controller", Some(&[4]), fq, None);
            if let Some(mut c) = Some(nums(a, "cogging")).filter(|c| c.len() > 1) {
                c[1] /= fq;
                a.insert(
                    "cogging".into(),
                    c.iter()
                        .map(|x| x.to_string())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
            scale(a, "lugre", Some(&[4]), fq, None);
            scale(a, "velrange", None, fq, None);
            ctrlf = [(1u8, fq), (2, fq), (4, 1.0), (8, 1.0)]
                .into_iter()
                .filter(|(b, _)| spec & b != 0)
                .map(|x| x.1)
                .collect();
            if ctrlf.is_empty() {
                ctrlf.push(1.0);
            }
            // (The control range is the position input's.)
            dc_range = (spec & 1 == 0).then_some(1.0);
        }
        "orientation" => {
            scale(a, "kp", None, g.force(2.0, 1.0), Some("1"));
            scale(a, "kv", None, g.force(2.0, 1.0), None);
        }
        "pid" => {
            scale(a, "ki", None, g.force(p - q, 1.0), None);
            scale(a, "kp", None, g.force(p - q, 1.0), None);
            negative_kv(a);
            scale(a, "imax", None, fq, None);
            scale(a, "slewmax", None, fq, None);
            scale(a, "velrange", None, fq, None);
            scale(a, "ffrange", None, g.force(p, 1.0), None);
            scale(a, "posrange", None, fq, None);
            let spec = input_spec(a.get("input"))?;
            let spec = if spec == 0 { 1 | 2 } else { spec };
            ctrlf = [(1u8, fq), (2, fq), (4, g.force(p, 1.0))]
                .into_iter()
                .filter(|(b, _)| spec & b != 0)
                .map(|x| x.1)
                .collect();
            actf = fq;
        }
        _ => {
            // `<general>`: by its gain's type and input.
            let gaintype = a.get("gaintype").cloned().unwrap_or_else(|| "fixed".into());
            match gaintype.as_str() {
                "fixed" | "affine" => {
                    let spec = input_spec(a.get("input"))?;
                    let (ul, um, fu) = match spec {
                        1 | 2 => (q, 0.0, fq),
                        32 => (-1.0, 1.0, g.force(-1.0, 1.0)),
                        _ => (0.0, 0.0, 1.0),
                    };
                    let mut v = nums(a, "gainprm");
                    if v.is_empty() {
                        v.push(1.0);
                    }
                    v.resize(3.max(v.len()), 0.0);
                    v[0] *= g.force(p - ul, 1.0 - um);
                    if gaintype == "affine" {
                        v[1] *= g.force(p - ul - q, 1.0 - um);
                        v[2] *= g.force(p - ul - q, 1.0 - um);
                    }
                    a.insert(
                        "gainprm".into(),
                        v.iter()
                            .map(|x| x.to_string())
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                    if a.get("biastype").is_some_and(|b| b == "affine") {
                        affine_bias(a, "biasprm");
                    }
                    ctrlf[0] = fu;
                    if matches!(
                        a.get("dyntype").map(String::as_str),
                        Some("integrator" | "filter" | "filterexact")
                    ) {
                        actf = fu;
                    }
                }
                "muscle" => {
                    for k in ["gainprm", "biasprm"] {
                        if k == "biasprm" && !a.get("biastype").is_some_and(|b| b == "muscle") {
                            continue;
                        }
                        let mut v = nums(a, k);
                        if v.len() > 2 && v[2] > 0.0 {
                            v[2] *= g.force(p, 1.0);
                            a.insert(
                                k.into(),
                                v.iter()
                                    .map(|x| x.to_string())
                                    .collect::<Vec<_>>()
                                    .join(" "),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // The control range is that of the first input.
    scale(a, "ctrlrange", None, dc_range.unwrap_or(ctrlf[0]), None);
    scale(a, "actrange", None, actf, None);
    ctx.actscales.borrow_mut().push((ctrlf, actn, actf));
    Ok(out_tag)
}

/// How many controls and activations an actuator has, as its attributes
/// say.
fn actuator_counts(tag: &str, a: &Attrs) -> (usize, usize) {
    let dims = a.get("actdim").and_then(|v| v.trim().parse::<usize>().ok());
    let pos = |k: &str| {
        a.get(k)
            .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
            .is_some_and(|x| x > 0.0)
    };
    match tag {
        "pid" => {
            let spec = input_spec(a.get("input")).unwrap_or(0);
            let spec = if spec == 0 { 3 } else { spec };
            (
                spec.count_ones() as usize,
                pos("ki") as usize + pos("slewmax") as usize,
            )
        }
        "orientation" => (
            if a.get("input").is_some_and(|v| v == "quat") {
                4
            } else {
                3
            },
            0,
        ),
        "intvelocity" | "cylinder" | "muscle" => (1, 1),
        "position" => (1, pos("timeconst") as usize),
        "general" => {
            let has = a.get("dyntype").is_some_and(|d| d != "none");
            (1, dims.unwrap_or(has as usize))
        }
        _ => (1, 0),
    }
}

/// `mjCEquality::ApplyGauge`.
fn gauge_equality(tag: &str, a: &mut Attrs, ctx: &Ctx) {
    use super::gauge::{fold, mean, scale, DEFAULT_SOLIMP};
    let width = match tag {
        "connect" | "weld" => {
            let body = a.contains_key("body1");
            let kind = if body { "body" } else { "site" };
            let g1 = fold(&chain(
                ctx,
                kind,
                a.get(if body { "body1" } else { "site1" }),
            ));
            let g2 = fold(&chain(
                ctx,
                kind,
                a.get(if body { "body2" } else { "site2" }),
            ));
            if g1.is_identity() && g2.is_identity() {
                return;
            }
            let m = mean(&g1, &g2);
            let mut width = m.shape(1.0, 0.0);
            if tag == "connect" {
                if body {
                    scale(a, "anchor", None, g1.shape, Some("0 0 0"));
                    width = g1.shape(1.0, 0.0);
                }
            } else {
                if body {
                    scale(a, "anchor", None, g2.shape, Some("0 0 0"));
                    scale(a, "relpose", Some(&[0, 1, 2]), g1.shape, None);
                }
                scale(a, "torquescale", None, m.shape(1.0, 0.0), Some("1"));
            }
            width
        }
        "joint" | "tendon" => {
            let coord = |k: &str| -> f64 {
                let Some(n) = a.get(k) else { return 1.0 };
                if tag == "joint" {
                    joint_factor(ctx, Some(n))
                } else {
                    match ctx.gauged.borrow().get(&format!("tendon:{n}")) {
                        Some((g, true)) => g.shape(1.0, 0.0),
                        _ => 1.0,
                    }
                }
            };
            let (q1, q2) = (coord(&format!("{tag}1")), coord(&format!("{tag}2")));
            if q1 == 1.0 && q2 == 1.0 {
                return;
            }
            let text = a
                .get("polycoef")
                .cloned()
                .unwrap_or_else(|| "0 1 0 0 0".into());
            let v: Vec<String> = text
                .split_whitespace()
                .filter_map(|t| t.parse::<f64>().ok())
                .enumerate()
                .map(|(k, x)| (x * (q1 / q2.powf(k as f64))).to_string())
                .collect();
            a.insert("polycoef".into(), v.join(" "));
            q1
        }
        _ => return,
    };
    scale(a, "solimp", Some(&[2]), width, Some(DEFAULT_SOLIMP));
}

/// Keep a named element's gauge, if it has one.
fn note_gauge(ctx: &Ctx, kind: &str, a: &Attrs, slide: bool) {
    let chain = super::gauge::chain_of(a);
    if let Some(n) = a.get("name").filter(|_| !chain.is_empty()) {
        ctx.chains.borrow_mut().insert(format!("{kind}:{n}"), chain);
    }
    let g = super::gauge::Gauge::of_element(a);
    if let Some(n) = a.get("name").filter(|_| !g.is_identity()) {
        ctx.gauged
            .borrow_mut()
            .insert(format!("{kind}:{n}"), (g, slide));
    }
}

/// A sensor's cutoff by the gauge of what it reads (`mjCSensor::ApplyGauge`).
fn sensor_gauge(tag: &str, a: &mut Attrs, gauged: &HashMap<String, (super::gauge::Gauge, bool)>) {
    use super::gauge::{mean, sensor_factors, Gauge};
    if gauged.is_empty() || !a.contains_key("cutoff") {
        return;
    }
    let look = |kind: &str, n: Option<&String>| {
        n.and_then(|n| gauged.get(&format!("{kind}:{n}"))).copied()
    };
    let obj = |ty: Option<&String>, n: Option<&String>| -> Option<(Gauge, bool)> {
        match ty?.as_str() {
            "body" | "xbody" => look("body", n),
            k @ ("geom" | "site" | "camera") => look(k, n),
            _ => None,
        }
    };
    let side = |i: u8| {
        look("geom", a.get(&format!("geom{i}")))
            .or_else(|| look("body", a.get(&format!("body{i}"))))
            .or_else(|| look("site", a.get(&format!("site{i}"))))
    };
    let (g, slide) = match tag {
        "jointpos" | "jointvel" | "jointlimitpos" | "jointlimitvel" | "jointlimitfrc"
        | "jointactuatorfrc" => look("joint", a.get("joint")),
        "subtreecom" | "subtreelinvel" | "subtreeangmom" => look("body", a.get("body")),
        t if t.starts_with("tendon") => look("tendon", a.get("tendon")),
        "distance" | "normal" | "fromto" | "geomdist" | "geomnormal" | "geomfromto" => Some((
            mean(
                &side(1).unwrap_or_default().0,
                &side(2).unwrap_or_default().0,
            ),
            false,
        )),
        "insidesite" if a.get("enclosed").is_some_and(|e| e == "true") => Some((
            mean(
                &obj(a.get("objtype"), a.get("objname"))
                    .unwrap_or_default()
                    .0,
                &look("site", a.get("site")).unwrap_or_default().0,
            ),
            false,
        )),
        t if t.starts_with("frame") || t == "insidesite" => obj(a.get("objtype"), a.get("objname")),
        _ => look("site", a.get("site")),
    }
    .unwrap_or_default();
    if g.is_identity() {
        return;
    }
    let (q, fq) = if slide { (1.0, g.shape) } else { (0.0, 1.0) };
    let kind = tag.trim_start_matches("geom");
    let kind = if kind == "dist" { "distance" } else { kind };
    let enclosed = a.get("enclosed").is_some_and(|e| e == "true");
    let (fc, _) = sensor_factors(kind, &g, q, fq, enclosed);
    if let Some(c) = a.get("cutoff").and_then(|c| c.trim().parse::<f64>().ok()) {
        a.insert("cutoff".into(), (c * fc).to_string());
    }
}

/// The attributes whose numbers have no double of their own in the model.
fn lone(a: &Attrs) -> impl Iterator<Item = &String> {
    const OWN: &[&str] = &[
        "name",
        "pos",
        "axis",
        "quat",
        "axisangle",
        "euler",
        "xyaxes",
        "zaxis",
        "fromto",
        "surfacevel",
        "springyield",
    ];
    a.iter()
        .filter(|(k, _)| !OWN.contains(&k.as_str()) && !k.contains(':'))
        .map(|(_, v)| v)
}

/// An attribute's first number in double precision.
fn first64(a: &Attrs, key: &str) -> Result<Option<f64>, RobotLoadError> {
    a.get(key)
        .and_then(|v| v.split_whitespace().next())
        .map(|v| {
            v.parse()
                .map_err(|_| RobotLoadError::Invalid(format!("{key}: {v:?} is not a number")))
        })
        .transpose()
}

/// `<tendon>`: each one's path or joint coefficients, and its range,
/// spring and damper.
fn read_tendons(t: &Element, ctx: &Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    // Each step's `capstan`.
    let friction = |c: &Element| first64(&c.attributes, "capstan").map(|v| v.unwrap_or(0.0));
    for (k, e) in t.children.iter().enumerate() {
        let mut a = ctx.resolve(e, "tendon", "main");
        let name = a
            .get("name")
            .cloned()
            .unwrap_or_else(|| format!("tendon{k}"));
        let scaled = gauge_tendon(e, &mut a, &name, ctx);
        let e = &scaled;
        let mut capstan = Vec::new();
        let path = match e.name.as_str() {
            "spatial" => {
                let mut steps = Vec::new();
                for c in &e.children {
                    if matches!(c.name.as_str(), "site" | "geom" | "pulley") {
                        capstan.push(friction(c)?);
                    }
                    match (c.name.as_str(), first64(&c.attributes, "turns")?) {
                        ("geom", Some(turns)) => {
                            let geom = c.attributes.get("geom").cloned().unwrap_or_default();
                            if !turns.is_finite() || turns.abs() > 1e6 {
                                return Err(RobotLoadError::Invalid(format!(
                                    "geom {geom:?} in tendon {name:?}: turns must be finite and at most 1e6"
                                )));
                            }
                            if c.attributes.contains_key("sidesite") {
                                return Err(RobotLoadError::Invalid(format!(
                                    "geom {geom:?} in tendon {name:?} has turns, it cannot have a side site"
                                )));
                            }
                            steps.push(TendonStep::Spool { geom, turns });
                        }
                        ("site", _) => steps.push(TendonStep::Site(
                            c.attributes.get("site").cloned().unwrap_or_default(),
                        )),
                        ("geom", _) => steps.push(TendonStep::Geom {
                            geom: c.attributes.get("geom").cloned().unwrap_or_default(),
                            side_site: c.attributes.get("sidesite").cloned(),
                        }),
                        ("pulley", _) => steps.push(TendonStep::Pulley {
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
        // The actuators' total force on it: limited when said so, or by
        // `autolimits` when a range is given.
        let frc = a
            .get("actuatorfrcrange")
            .map(|v| floats(v))
            .transpose()?
            .unwrap_or_default();
        let frc = (
            frc.first().copied().unwrap_or(0.0),
            frc.get(1).copied().unwrap_or(0.0),
        );
        let frc_limited = match a.get("actuatorfrclimited").map(String::as_str) {
            Some("true") => true,
            Some("false") => false,
            _ => ctx.compiler.autolimits && frc != (0.0, 0.0),
        };
        if frc_limited && frc.0 >= frc.1 {
            return Err(RobotLoadError::Invalid(format!(
                "tendon {name:?}: actuatorfrcrange[0] should be smaller than actuatorfrcrange[1]"
            )));
        }
        // `springlength` "-1" (MuJoCo's default) means the model's length;
        // one number is both ends.
        let spring_length = match a.get("springlength").map(|v| floats(v)).transpose()? {
            Some(v) if !v.is_empty() => {
                let ends = [v[0], v.get(1).copied().unwrap_or(v[0])];
                if ends[0] > ends[1] {
                    return Err(RobotLoadError::Invalid(format!(
                        "tendon {name:?}: springlength[0] must not be larger than springlength[1]"
                    )));
                }
                (ends != [-1.0, -1.0]).then_some(ends)
            }
            _ => None,
        };
        let friction = num("frictionloss").unwrap_or(0.0);
        let poly = |k: &str| -> Result<[f32; 2], RobotLoadError> {
            let v = a.get(k).map(|v| floats(v)).transpose()?.unwrap_or_default();
            Ok([
                v.get(1).copied().unwrap_or(0.0),
                v.get(2).copied().unwrap_or(0.0),
            ])
        };
        model.tendons.push(RobotTendon {
            name,
            path,
            range,
            stiffness: num("stiffness").unwrap_or(0.0),
            damping: num("damping").unwrap_or(0.0),
            stiffness_poly: poly("stiffness")?,
            damping_poly: poly("damping")?,
            spring_length,
            spring_yield: match first64(&a, "springyield")?.unwrap_or(0.0) {
                y if y < 0.0 => {
                    return Err(RobotLoadError::Invalid(
                        "springyield cannot be negative in tendon".into(),
                    ))
                }
                y => y,
            },
            capstan: if capstan.iter().any(|c| *c != 0.0) {
                capstan
            } else {
                Vec::new()
            },
            tension_ref: match a.get("tensionref").map(String::as_str) {
                Some("first") => 1,
                Some("last") => 2,
                _ => 0,
            },
            friction,
            armature: num("armature").unwrap_or(0.0),
            margin: num("margin").unwrap_or(0.0),
            actuator_force_range: frc_limited.then_some(frc),
            limit_softness: softness(&a, "solreflimit", "solimplimit")?,
            friction_softness: softness(&a, "solreffriction", "solimpfriction")?,
            exact: Exact::of(lone(&a).chain(e.children.iter().flat_map(|c| {
                ["coef", "divisor"]
                    .into_iter()
                    .filter_map(|k| c.attributes.get(k))
            }))),
        });
    }
    Ok(())
}

/// `<equality>`: connects, welds, and joint and tendon couplings.
fn read_equalities(e: &Element, ctx: &Ctx, model: &mut RobotModel) -> Result<(), RobotLoadError> {
    for (k, c) in e.children.iter().enumerate() {
        let mut a = ctx.resolve(c, "equality", "main");
        gauge_equality(&c.name, &mut a, ctx);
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
            "weld" => match sites() {
                Some((site1, site2)) if get("body1").is_none() => {
                    EqualityKind::WeldSites { site1, site2 }
                }
                _ => EqualityKind::Weld {
                    body1: get("body1").unwrap_or_default(),
                    body2: get("body2"),
                    anchor: vec_or("anchor")?,
                },
            },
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
            "flex" | "flexvert" | "flexstrain" => {
                let flex = get("flex").unwrap_or_default();
                let kind = match c.name.as_str() {
                    "flex" => 1,
                    "flexvert" => 2,
                    _ => 3,
                };
                let cv = match a.get("cell") {
                    Some(v) => floats(v)?,
                    None => Vec::new(),
                };
                let cell = [0, 1, 2].map(|i| cv.get(i).copied().unwrap_or(0.0) as f64);
                EqualityKind::Flex { flex, kind, cell }
            }
            "distance" => {
                return Err(RobotLoadError::Invalid(
                    "support for distance equality constraints was removed in MuJoCo 2.2.2".into(),
                ));
            }
            other => {
                model.refuse(format!(
                    "MJCF: {other} equality constraints are not modelled"
                ));
                continue;
            }
        };
        model.equalities.push(RobotEquality {
            name: get("name").unwrap_or_else(|| format!("equality{k}")),
            kind,
            active: a.get("active").is_none_or(|v| v != "false"),
            softness: softness(&a, "solref", "solimp")?,
            relpose: {
                let v = a.get("relpose").map_or(Ok(Vec::new()), |v| floats(v))?;
                std::array::from_fn(|i| v.get(i).copied().unwrap_or(0.0))
            },
            torque_scale: match a.get("torquescale") {
                Some(v) => floats(v)?.first().copied().unwrap_or(1.0),
                None => 1.0,
            },
            exact: Exact::of(lone(&a)),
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
        note_gauge(ctx, "camera", &a, false);
        let asked = pair(&a, "resolution")?.unwrap_or([1.0, 1.0]);
        let resolution = asked.map(|n| n.max(1.0) as u32);
        // Intrinsics count only against a sensor size. A pixel value goes
        // through the pixels per unit length, and over a length given too,
        // each number by itself (`mjCCamera::Compile`).
        let lengths = [pair(&a, "focal")?, pair(&a, "principal")?].map(Option::unwrap_or_default);
        let pixels =
            [pair(&a, "focalpixel")?, pair(&a, "principalpixel")?].map(Option::unwrap_or_default);
        let sensor = pair(&a, "sensorsize")?.filter(|s| s[0] > 0.0 && s[1] > 0.0);
        let bad = |what: &str| {
            let name = a.get("name").cloned().unwrap_or_default();
            RobotLoadError::Invalid(format!("{what} in camera {name:?}"))
        };
        if sensor.is_none() && lengths.iter().chain(&pixels).flatten().any(|x| *x != 0.0) {
            return Err(bad("focal/principal require sensorsize"));
        }
        if sensor.is_some() && asked.iter().any(|n| *n <= 0.0) {
            return Err(bad("sensorsize requires positive resolution"));
        }
        let intrinsics = match sensor {
            Some(sensor) => {
                let density = [0, 1].map(|i| resolution[i] as f32 / sensor[i]);
                let [focal, principal] = [0, 1].map(|k| {
                    [0, 1].map(|i| {
                        if pixels[k][i] != 0.0 {
                            pixels[k][i] / density[i]
                        } else {
                            lengths[k][i]
                        }
                    })
                });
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
        let mut position = v3("pos", Vector3::ZERO)?;
        let mut direction = v3("dir", Vector3::new(0.0, 0.0, -1.0))?;
        if let Some(f) = enclosing(&a) {
            let p = triple(&a, "pos", [0.0; 3])?;
            let p = frame_accum(f, [p[0], p[1], p[2], 1.0, 0.0, 0.0, 0.0]);
            position = vector([p[0], p[1], p[2]]);
            let d = triple(&a, "dir", [0.0, 0.0, -1.0])?;
            direction = vector(rot_vec_quat(d, [f[3], f[4], f[5], f[6]]));
        }
        let att = v3("attenuation", Vector3::new(1.0, 0.0, 0.0))?;
        let exact = {
            let (mut p, mut d) = (
                triple(&a, "pos", [0.0; 3])?,
                triple(&a, "dir", [0.0, 0.0, -1.0])?,
            );
            if let Some(f) = enclosing(&a) {
                let q = frame_accum(f, [p[0], p[1], p[2], 1.0, 0.0, 0.0, 0.0]);
                p = [q[0], q[1], q[2]];
                d = rot_vec_quat(d, [f[3], f[4], f[5], f[6]]);
            }
            if normvec(&mut d.clone()) < 1e-14 {
                return Err(RobotLoadError::Invalid("zero direction in light".into()));
            }
            [p[0], p[1], p[2], d[0], d[1], d[2]]
        };
        model.lights.push(RobotLight {
            exact: Some(exact),
            name: a
                .get("name")
                .cloned()
                .unwrap_or_else(|| format!("{}_light{k}", model.bodies[body].name)),
            body,
            position,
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
    textures: &HashMap<String, Attrs>,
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
        // Written top row first, as MuJoCo reads it: row 0 is the last
        // written, at −Y.
        Some(e) => {
            let v = floats(e)?;
            if nrow > 0 && ncol > 0 && v.len() == nrow * ncol {
                (0..nrow)
                    .rev()
                    .flat_map(|r| v[r * ncol..(r + 1) * ncol].to_vec())
                    .collect()
            } else {
                v
            }
        }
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
    } else if data.is_empty() && a.contains_key("texture") {
        // The heights of a builtin texture, evaluated at the field's
        // samples, bottom row first (`mjCHField::Compile`).
        let bad = |w: String| RobotLoadError::Invalid(format!("height field {name:?}: {w}"));
        let tname = &a["texture"];
        let t = textures
            .get(tname)
            .ok_or_else(|| bad(format!("texture '{tname}' not found in hfield")))?;
        if (nrow == 0) != (ncol == 0) {
            return Err(bad(
                "hfield with texture must specify both nrow and ncol, or neither".into(),
            ));
        }
        if t.get("type").map(String::as_str) != Some("2d") {
            return Err(bad(format!("hfield texture '{tname}' must have type '2d'")));
        }
        let builtin = t
            .get("builtin")
            .and_then(|b| super::procedural::Builtin::parse(b));
        let builtin = match builtin {
            Some(b) if b != super::procedural::Builtin::None && !t.contains_key("file") => b,
            _ => {
                return Err(bad(format!(
                    "hfield texture '{tname}' must be a builtin texture"
                )))
            }
        };
        let d = |k: &str| t.get(k).map(|v| super::doubles(v)).transpose();
        let mut spec = super::procedural::Spec::default();
        if let Some(v) = d("frequency")? {
            for (i, x) in v.into_iter().take(2).enumerate() {
                spec.frequency[i] = x;
            }
        }
        if let Some(v) = d("clip")? {
            for (i, x) in v.into_iter().take(2).enumerate() {
                spec.clip[i] = x;
            }
        }
        let one = |k: &str, def: f64| -> Result<f64, RobotLoadError> {
            Ok(d(k)?.and_then(|v| v.first().copied()).unwrap_or(def))
        };
        spec.seed = one("seed", 0.0)? as i32;
        spec.warp = one("warp", 0.0)?;
        spec.power = one("power", 1.0)?;
        spec.levels = one("levels", 0.0)? as i32;
        spec.softness = one("softness", 0.0)?;
        spec.invert = t.get("invert").is_some_and(|v| v == "true");
        spec.params = d("params")?.unwrap_or_default();
        if nrow == 0 {
            nrow = one("height", 0.0)? as usize;
            ncol = one("width", 0.0)? as usize;
        }
        if nrow < 2 || ncol < 2 {
            return Err(bad("hfield dimensions must be at least 2".into()));
        }
        let scalars = super::procedural::scalars(builtin, &spec, ncol, nrow, true);
        data = (0..nrow)
            .flat_map(|r| scalars[(nrow - 1 - r) * ncol..(nrow - r) * ncol].to_vec())
            .collect();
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
        // (`mjEPS`.)
        if (hi - lo) as f64 > 1e-14 {
            *v /= hi - lo;
        }
    }
    Ok(Some(RobotHeightField {
        name,
        nrow,
        ncol,
        elevation: data,
        size: [size[0], size[1], size[2], size[3]],
        exact: Exact::of(a.get("size")),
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
        adhesion: one("adhesion", 0.0)?,
        priority: one("priority", 0.0)? as i32,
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

/// The names of bodies something refers to (`mjCModel::IsReferenced`): such
/// a body is not fused with its parent under `fusestatic`.
fn body_references(e: &Element, out: &mut Vec<String>) {
    let a = &e.attributes;
    let mut add = |k: &str| {
        if let Some(v) = a.get(k) {
            out.extend(v.split_whitespace().map(String::from));
        }
    };
    match e.name.as_str() {
        "exclude" | "connect" | "weld" => {
            add("body1");
            add("body2");
        }
        "camera" | "light" => add("target"),
        "bone" => add("body"),
        "flex" => add("body"),
        "pair" | "joint" | "geom" | "site" | "frame" | "inertial" | "body" | "worldbody" => {}
        _ => {
            // Actuators and sensors: `body`, the contact sensor's sides,
            // and objects of the body kinds.
            for k in ["body", "body1", "body2", "subtree1", "subtree2"] {
                add(k);
            }
            for (t, n) in [("objtype", "objname"), ("reftype", "refname")] {
                if a.get(t).is_some_and(|t| t == "body" || t == "xbody") {
                    add(n);
                }
            }
        }
    }
    for c in &e.children {
        body_references(c, out);
    }
}

/// Warn of what MuJoCo would act on and this loader does not model, in the
/// file's elements and its default classes: each attribute once, unless it
/// is at its default.
fn warn_unmodelled(e: &Element, model: &mut RobotModel) {
    const TRUE: &[&str] = &["true"];
    /// Element, attribute, and the values that change something (empty:
    /// any number but the default).
    const TABLE: &[(&str, &str, &[&str])] = &[];
    let _ = TRUE;
    for &(tag, attr, values) in TABLE {
        if e.name != tag {
            continue;
        }
        let Some(v) = e.attributes.get(attr) else {
            continue;
        };
        let acts = if values.is_empty() {
            // Every default here is zero or negative.
            floats(v).is_ok_and(|v| v.iter().any(|x| *x > 0.0))
        } else {
            values.contains(&v.as_str())
        };
        if acts {
            model.refuse(format!("MJCF: <{tag} {attr}=\"{v}\"> is not modelled"));
        }
    }
    for c in &e.children {
        warn_unmodelled(c, model);
    }
}

/// A `solref`/`solimp` pair of attributes, missing values defaulted.
fn softness(a: &Attrs, solref: &str, solimp: &str) -> Result<Softness, RobotLoadError> {
    let mut out = Softness::default();
    if let Some(v) = a.get(solref) {
        for (k, x) in floats(v)?.into_iter().take(2).enumerate() {
            out.solref[k] = x;
        }
    }
    if let Some(v) = a.get(solimp) {
        for (k, x) in floats(v)?.into_iter().take(5).enumerate() {
            out.solimp[k] = x;
        }
    }
    Ok(out)
}

/// `<compiler><lengthrange>`
fn read_length_range(l: &Element, lr: &mut LengthRangeOptions) -> Result<(), RobotLoadError> {
    if let Some(mode) = l.attributes.get("mode") {
        lr.mode = match mode.as_str() {
            "none" => LengthRangeMode::None,
            "muscle" => LengthRangeMode::Muscle,
            "muscleuser" => LengthRangeMode::MuscleUser,
            "all" => LengthRangeMode::All,
            other => {
                return Err(RobotLoadError::Invalid(format!(
                    "lengthrange: mode {other:?}"
                )));
            }
        };
    }
    for (key, on) in [
        ("useexisting", &mut lr.useexisting),
        ("uselimit", &mut lr.uselimit),
    ] {
        if let Some(v) = l.attributes.get(key) {
            *on = v == "true";
        }
    }
    for (key, x) in [
        ("accel", &mut lr.accel),
        ("maxforce", &mut lr.maxforce),
        ("timeconst", &mut lr.timeconst),
        ("timestep", &mut lr.timestep),
        ("inttotal", &mut lr.inttotal),
        ("interval", &mut lr.interval),
        ("tolrange", &mut lr.tolrange),
    ] {
        if let Some(v) = l.attributes.get(key) {
            *x = v
                .trim()
                .parse()
                .map_err(|_| RobotLoadError::Invalid(format!("lengthrange: {key} {v:?}")))?;
        }
    }
    Ok(())
}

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
            "discrete" => Integrator::Discrete,
            _ => Integrator::Euler,
        };
    }
    if let Some(c) = a.get("cone") {
        opt.elliptic_cones = c == "elliptic";
    }
    if let Some(v) = a.get("solver") {
        opt.solver = match v.as_str() {
            "PGS" => SolverKind::PGS,
            "CG" => SolverKind::CG,
            _ => SolverKind::Newton,
        };
    }
    if let Some(v) = a.get("jacobian") {
        opt.jacobian = match v.as_str() {
            "dense" => JacobianKind::Dense,
            "sparse" => JacobianKind::Sparse,
            _ => JacobianKind::Auto,
        };
    }
    if let Some(v) = a.get("fricmix") {
        opt.fricmix = match v.as_str() {
            "geometric" => FrictionMix::Geometric,
            "min" => FrictionMix::Min,
            _ => FrictionMix::Max,
        };
    }
    if let Some(v) = a.get("solmix") {
        opt.solmix = match v.as_str() {
            "series" => SoftnessMix::Series,
            _ => SoftnessMix::Average,
        };
    }
    let count = |k: &str, into: &mut usize| -> Result<(), RobotLoadError> {
        if let Some(v) = one(k)? {
            *into = v.max(0.0) as usize;
        }
        Ok(())
    };
    count("iterations", &mut opt.iterations)?;
    count("ls_iterations", &mut opt.ls_iterations)?;
    count("noslip_iterations", &mut opt.noslip_iterations)?;
    count("ccd_iterations", &mut opt.ccd_iterations)?;
    count("sdf_iterations", &mut opt.sdf_iterations)?;
    count("sdf_initpoints", &mut opt.sdf_initpoints)?;
    if let Some(v) = a.get("actuatorgroupdisable") {
        for g in floats(v)? {
            if !(0.0..=30.0).contains(&g) {
                return Err(RobotLoadError::Invalid(
                    "disabled actuator group value must be in 0..=30".into(),
                ));
            }
            opt.disableactuator |= 1 << (g as u32);
        }
    }
    for (k, into) in [
        ("ccd_tolerance", &mut opt.ccd_tolerance),
        ("sleep_tolerance", &mut opt.sleep_tolerance),
        ("tolerance", &mut opt.tolerance),
        ("ls_tolerance", &mut opt.ls_tolerance),
        ("noslip_tolerance", &mut opt.noslip_tolerance),
        ("o_margin", &mut opt.o_margin),
    ] {
        if let Some(v) = one(k)? {
            *into = v;
        }
    }
    opt.exact.extend(Exact::of(lone(&a)));
    // A later `<option>` leaves what it does not give.
    let given = softness(a, "o_solref", "o_solimp")?;
    for (k, key, n) in [(0, "o_solref", 2), (1, "o_solimp", 5)] {
        let count = a
            .get(key)
            .map(|v| floats(v))
            .transpose()?
            .map_or(0, |v| v.len().min(n));
        match k {
            0 => opt.o_softness.solref[..count].copy_from_slice(&given.solref[..count]),
            _ => opt.o_softness.solimp[..count].copy_from_slice(&given.solimp[..count]),
        }
    }
    if let Some(v) = a.get("o_friction") {
        for (k, x) in floats(v)?.into_iter().take(5).enumerate() {
            opt.o_friction[k] = x;
        }
    }
    for f in o.find_children("flag") {
        for (name, value) in &f.attributes {
            opt.flags.retain(|(n, _)| n != name);
            opt.flags.push((name.clone(), value == "enable"));
        }
    }
    Ok(())
}

/// An MJCF `<skin>`, from its attributes or its `.skn` file.
fn read_skin(
    e: &Element,
    ctx: &Ctx,
    model: &mut RobotModel,
) -> Result<Option<RobotSkin>, RobotLoadError> {
    let a = &e.attributes;
    let mut skin = RobotSkin {
        name: a.get("name").cloned().unwrap_or_default(),
        material: a.get("material").cloned(),
        rgba: match a.get("rgba") {
            Some(v) => linear_rgba(&floats(v)?),
            None => [0.5, 0.5, 0.5, 1.0],
        },
        inflate: a
            .get("inflate")
            .map(|v| floats(v))
            .transpose()?
            .and_then(|v| v.first().copied())
            .unwrap_or(0.0),
        group: a
            .get("group")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0),
        ..Default::default()
    };
    if let Some(file) = a.get("file") {
        let path = if ctx.compiler.meshdir.is_empty() {
            file.clone()
        } else {
            format!("{}/{}", ctx.compiler.meshdir.trim_end_matches('/'), file)
        };
        let Some(bytes) = ctx.assets.resolve(&path) else {
            model.warn_once(format!("MJCF: skin {path:?} could not be read; left out"));
            return Ok(None);
        };
        read_skn(&bytes, &mut skin).map_err(|m| RobotLoadError::Invalid(format!("{path}: {m}")))?;
        let part = |k: &str| a.get(k).cloned().unwrap_or_default();
        let (before, after) = (
            part(super::attach::BONE_PREFIX),
            part(super::attach::BONE_SUFFIX),
        );
        for b in &mut skin.bones {
            b.body = format!("{before}{}{after}", b.body);
        }
    } else {
        let list = |k: &str| {
            a.get(k)
                .map(|v| floats(v))
                .transpose()
                .map(Option::unwrap_or_default)
        };
        skin.vertices = list("vertex")?.as_chunks::<3>().0.to_vec();
        skin.texcoord = list("texcoord")?.as_chunks::<2>().0.to_vec();
        skin.faces = list("face")?
            .as_chunks::<3>()
            .0
            .iter()
            .map(|f| f.map(|x| x as u32))
            .collect();
        for b in e.find_children("bone") {
            let ba = &b.attributes;
            let get = |k: &str| {
                ba.get(k)
                    .map(|v| floats(v))
                    .transpose()
                    .map(Option::unwrap_or_default)
            };
            let p = get("bindpos")?;
            let q = get("bindquat")?;
            skin.bones.push(SkinBone {
                body: ba.get("body").cloned().unwrap_or_default(),
                bindpos: [p[0], p[1], p[2]],
                bindquat: [q[0], q[1], q[2], q[3]],
                vertid: get("vertid")?.iter().map(|x| *x as u32).collect(),
                vertweight: get("vertweight")?,
            });
        }
    }
    if skin.vertices.is_empty() || skin.faces.is_empty() || skin.bones.is_empty() {
        model.warn_once(format!(
            "MJCF: skin {:?} is missing data; left out",
            skin.name
        ));
        return Ok(None);
    }
    Ok(Some(skin))
}

/// MuJoCo's binary skin (`.skn`): counts, vertices, texture coordinates,
/// faces, then each bone's body name, bind pose and weighted vertices.
fn read_skn(bytes: &[u8], skin: &mut RobotSkin) -> Result<(), String> {
    let word = |i: usize| -> Result<[u8; 4], String> {
        bytes
            .get(4 * i..4 * i + 4)
            .map(|b| [b[0], b[1], b[2], b[3]])
            .ok_or_else(|| "truncated".to_string())
    };
    let int = |i: usize| word(i).map(i32::from_le_bytes);
    let flt = |i: usize| word(i).map(f32::from_le_bytes);
    let (nvert, ntex, nface, nbone) = (int(0)?, int(1)?, int(2)?, int(3)?);
    if nvert < 0 || ntex < 0 || nface < 0 || nbone < 0 {
        return Err("negative size in header".into());
    }
    let mut at = 4;
    for _ in 0..nvert {
        skin.vertices.push([flt(at)?, flt(at + 1)?, flt(at + 2)?]);
        at += 3;
    }
    for _ in 0..ntex {
        skin.texcoord.push([flt(at)?, flt(at + 1)?]);
        at += 2;
    }
    for _ in 0..nface {
        skin.faces
            .push([int(at)? as u32, int(at + 1)? as u32, int(at + 2)? as u32]);
        at += 3;
    }
    for _ in 0..nbone {
        let raw = bytes
            .get(4 * at..4 * at + 40)
            .ok_or("truncated bone name")?;
        let end = raw.iter().position(|&c| c == 0).unwrap_or(39).min(39);
        let body = String::from_utf8_lossy(&raw[..end]).into_owned();
        at += 10;
        let bindpos = [flt(at)?, flt(at + 1)?, flt(at + 2)?];
        at += 3;
        let bindquat = [flt(at)?, flt(at + 1)?, flt(at + 2)?, flt(at + 3)?];
        at += 4;
        let n = int(at)?;
        at += 1;
        if n < 1 {
            return Err("bone vertex count must be positive".into());
        }
        let mut vertid = Vec::new();
        for k in 0..n as usize {
            vertid.push(int(at + k)? as u32);
        }
        at += n as usize;
        let mut vertweight = Vec::new();
        for k in 0..n as usize {
            vertweight.push(flt(at + k)?);
        }
        at += n as usize;
        skin.bones.push(SkinBone {
            body,
            bindpos,
            bindquat,
            vertid,
            vertweight,
        });
    }
    Ok(())
}

/// The attribute that tells an element the frames it stands in, outermost
/// first: seven numbers each, a position and a quaternion.
const FRAMES: &str = "frame:chain";

/// `e` with its `<frame>`s (a `<replicate>` is frames by now) replaced by
/// their contents, each told the frames it stood in (`FRAMES`) and given
/// the innermost `childclass` unless it has a class. Where an element
/// applies its frames, after its own defaults, is its reader's affair.
/// Bodies' subtrees are flattened too.
fn flatten(e: &Element, ctx: &Ctx) -> Result<Element, RobotLoadError> {
    flatten_gauged(e, ctx, &mut Vec::new())
}

/// As [`flatten`], within frames whose gauges are `gauges` (outermost
/// first): what it holds carries them.
fn flatten_gauged(
    e: &Element,
    ctx: &Ctx,
    gauges: &mut Vec<(usize, super::gauge::Gauge)>,
) -> Result<Element, RobotLoadError> {
    let mut out = Element {
        name: e.name.clone(),
        attributes: e.attributes.clone(),
        children: Vec::with_capacity(e.children.len()),
        text: e.text.clone(),
    };
    flatten_into(e, &mut Vec::new(), None, ctx, &mut out.children, gauges)?;
    Ok(out)
}

fn flatten_into(
    e: &Element,
    frames: &mut Vec<[f64; 7]>,
    class: Option<&String>,
    ctx: &Ctx,
    out: &mut Vec<Element>,
    gauges: &mut Vec<(usize, super::gauge::Gauge)>,
) -> Result<(), RobotLoadError> {
    use super::gauge::{self, Gauge, GAUGE};
    let chain = |gauges: &Vec<(usize, Gauge)>| {
        gauges
            .iter()
            .map(|(id, g)| g.text(*id))
            .collect::<Vec<_>>()
            .join(" ")
    };
    for c in &e.children {
        let mut k = match c.name.as_str() {
            // MuJoCo 4 took the element out of the schema (a cable is a 1D
            // flexcomp now), so its parser stops here.
            "composite" => {
                return Err(RobotLoadError::Invalid(
                    "Schema violation: unrecognized element 'composite'".into(),
                ));
            }
            "frame" => {
                // Its position by the gauge around it; what it holds by its own too.
                let mut fa = c.attributes.clone();
                if !gauges.is_empty() {
                    fa.insert(GAUGE.into(), chain(gauges));
                    gauge::apply("frame", &mut fa);
                }
                let pose = ctx.exact_pose(&fa).ok_or_else(|| {
                    RobotLoadError::Invalid("a <frame>'s pose could not be read".into())
                })?;
                let own = Gauge::of_frame(&c.attributes)?;
                frames.push(pose);
                if let Some(g) = own {
                    let id = ctx.frame_ids.get();
                    ctx.frame_ids.set(id + 1);
                    gauges.push((id, g));
                }
                flatten_into(
                    c,
                    frames,
                    c.attributes.get("childclass").or(class),
                    ctx,
                    out,
                    gauges,
                )?;
                if own.is_some() {
                    gauges.pop();
                }
                frames.pop();
                continue;
            }
            "body" => flatten_gauged(c, ctx, gauges)?,
            "flexcomp" | "replicate" if !gauges.is_empty() => {
                return Err(RobotLoadError::Invalid(format!(
                    "a <{}> in a scaled <frame> is not modelled",
                    c.name
                )));
            }
            _ => c.clone(),
        };
        if !frames.is_empty() {
            let chain: Vec<String> = frames.iter().flatten().map(f64::to_string).collect();
            k.attributes.insert(FRAMES.into(), chain.join(" "));
        }
        if !gauges.is_empty() {
            k.attributes.insert(GAUGE.into(), chain(gauges));
        }
        if let Some(class) = class {
            let key = if k.name == "body" {
                "childclass"
            } else {
                "class"
            };
            k.attributes
                .entry(key.into())
                .or_insert_with(|| class.clone());
        }
        out.push(k);
    }
    Ok(())
}

/// The frames an element's attributes say it stands in, outermost first.
fn frame_chain(a: &Attrs) -> Vec<[f64; 7]> {
    let Some(chain) = a.get(FRAMES) else {
        return Vec::new();
    };
    let v: Vec<f64> = chain.split(' ').filter_map(|t| t.parse().ok()).collect();
    v.as_chunks::<7>().0.to_vec()
}

/// Those frames as one (`mjCFrame::Compile`: each in its parent's, from the
/// outermost in).
fn enclosing(a: &Attrs) -> Option<[f64; 7]> {
    let mut chain = frame_chain(a).into_iter();
    let first = chain.next()?;
    Some(chain.fold(first, |outer, f| frame_accum(outer, f)))
}

/// `mjuu_normvec`: divided by the norm, left alone within 1e-14 of unit
/// length.
fn normvec(q: &mut [f64]) -> f64 {
    let n2: f64 = q.iter().map(|x| x * x).sum();
    if n2 < 1e-14 {
        return 0.0;
    }
    let n = n2.sqrt();
    if (n - 1.0).abs() > 1e-14 {
        for x in q.iter_mut() {
            *x /= n;
        }
    }
    n
}

/// `mjuu_mulquat`.
fn mul_quat(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let mut q = [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ];
    normvec(&mut q);
    q
}

/// The quaternion of Euler angles (`ResolveOrientation`).
pub(super) fn euler_quat(v: [f64; 3], degrees: bool, eulerseq: &str) -> [f64; 4] {
    let mut q = [1.0, 0.0, 0.0, 0.0];
    for (k, c) in eulerseq.chars().take(3).enumerate() {
        let axis = match c.to_ascii_lowercase() {
            'x' => 0,
            'y' => 1,
            _ => 2,
        };
        let e = if degrees {
            v[k] / 180.0 * std::f64::consts::PI
        } else {
            v[k]
        };
        // Only the axis's own slot, as MuJoCo sets it (no -0).
        let mut r = [(e / 2.0).cos(), 0.0, 0.0, 0.0];
        r[1 + axis] = (e / 2.0).sin();
        // Lower case turns about the moving axes, upper about the fixed.
        q = if c.is_ascii_lowercase() {
            mul_quat(q, r)
        } else {
            mul_quat(r, q)
        };
    }
    normvec(&mut q);
    q
}

/// `v` turned by `q` through its matrix (`mjuu_quat2mat`,
/// `mjuu_mulvecmat`).
pub(super) fn turned(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let m = if q == [1.0, 0.0, 0.0, 0.0] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    } else {
        let (q00, q01, q02, q03) = (q[0] * q[0], q[0] * q[1], q[0] * q[2], q[0] * q[3]);
        let (q11, q12, q13) = (q[1] * q[1], q[1] * q[2], q[1] * q[3]);
        let (q22, q23, q33) = (q[2] * q[2], q[2] * q[3], q[3] * q[3]);
        [
            q00 + q11 - q22 - q33,
            2.0 * (q12 - q03),
            2.0 * (q13 + q02),
            2.0 * (q12 + q03),
            q00 - q11 + q22 - q33,
            2.0 * (q23 - q01),
            2.0 * (q13 - q02),
            2.0 * (q23 + q01),
            q00 - q11 - q22 + q33,
        ]
    };
    [0, 3, 6].map(|r| m[r] * v[0] + m[r + 1] * v[1] + m[r + 2] * v[2])
}

/// `child`, a pose in `frame`, in the frame's parent
/// (`mjuu_frameaccumChild`).
fn frame_accum(frame: [f64; 7], child: [f64; 7]) -> [f64; 7] {
    let q = [frame[3], frame[4], frame[5], frame[6]];
    let d = turned(q, [child[0], child[1], child[2]]);
    let r = mul_quat(q, [child[3], child[4], child[5], child[6]]);
    [
        frame[0] + d[0],
        frame[1] + d[1],
        frame[2] + d[2],
        r[0],
        r[1],
        r[2],
        r[3],
    ]
}

/// `mjuu_rotVecQuat`.
fn rot_vec_quat(v: [f64; 3], q: [f64; 4]) -> [f64; 3] {
    if v == [0.0; 3] {
        return [0.0; 3];
    }
    if q == [1.0, 0.0, 0.0, 0.0] {
        return v;
    }
    let t = [
        q[0] * v[0] + q[2] * v[2] - q[3] * v[1],
        q[0] * v[1] + q[3] * v[0] - q[1] * v[2],
        q[0] * v[2] + q[1] * v[1] - q[2] * v[0],
    ];
    [
        v[0] + 2.0 * (q[2] * t[2] - q[3] * t[1]),
        v[1] + 2.0 * (q[3] * t[0] - q[1] * t[2]),
        v[2] + 2.0 * (q[1] * t[1] - q[2] * t[0]),
    ]
}

/// Three numbers of an attribute in double precision.
fn triple(a: &Attrs, key: &str, default: [f64; 3]) -> Result<[f64; 3], RobotLoadError> {
    let Some(v) = a.get(key) else {
        return Ok(default);
    };
    let v = doubles(v)?;
    Ok([0, 1, 2].map(|i| v.get(i).copied().unwrap_or(0.0)))
}

fn vector(v: [f64; 3]) -> Vector3 {
    Vector3::new(v[0] as f32, v[1] as f32, v[2] as f32)
}

/// A mesh from its `vertex` list and, if given, its `face` list; without
/// faces, the vertices' convex hull, as MuJoCo makes it.
/// The distance-field plugin a `<plugin>` element names: an `instance`
/// from `<extension>`, or a `plugin` configured in place.
fn sdf_plugin_of(p: &Element, ctx: &Ctx) -> Option<super::SdfPlugin> {
    let (name, mut config) = match p
        .attributes
        .get("instance")
        .and_then(|n| ctx.plugin_instances.get(n))
    {
        Some((n, c)) => (n.clone(), c.clone()),
        None => (p.attributes.get("plugin").cloned()?, HashMap::new()),
    };
    for c in p.find_children("config") {
        if let (Some(k), Some(v)) = (c.attributes.get("key"), c.attributes.get("value")) {
            config.insert(k.clone(), v.clone());
        }
    }
    super::SdfPlugin::new(&name, &config)
}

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
        // A flexcomp takes the defaults of a `<flex>`.
        let a = ctx.resolve(e, "flex", class);
        let one = |a: &Attrs, key: &str, d: f32| -> Result<f32, RobotLoadError> {
            Ok(a.get(key)
                .map(|v| floats(v))
                .transpose()?
                .and_then(|v| v.first().copied())
                .unwrap_or(d))
        };
        let name = a.get("name").cloned().unwrap_or_else(|| format!("flex{k}"));
        let mut dim = one(&a, "dim", 2.0)? as usize;
        let ty = a.get("type").map(String::as_str).unwrap_or("grid");
        let count = match a.get("count") {
            Some(c) => floats(c)?,
            None => Vec::new(),
        };
        if count.iter().take(3).any(|&c| c < 1.0) {
            return Err(RobotLoadError::Invalid(format!(
                "flexcomp {name:?}: count too small"
            )));
        }
        // Counts not given are 10 (`mjCFlexcomp`); a third count means nothing
        // to a line or a square.
        let solid = match ty {
            "grid" => dim == 3,
            "box" | "cylinder" | "ellipsoid" => true,
            _ => false,
        };
        let count_or = [10.0, 10.0, if solid { 10.0 } else { 1.0 }];
        let n = [0, 1, 2].map(|i| count.get(i).copied().unwrap_or(count_or[i]) as usize);
        let (mut points, mut elements): (Vec<Vector3>, Vec<Vec<usize>>) = (Vec::new(), Vec::new());
        // A mesh flexcomp's points in double precision.
        let mut mesh_points: Option<Vec<[f64; 3]>> = None;
        let mut mesh_uv: (Vec<[f32; 2]>, Vec<usize>) = Default::default();
        match ty {
            "grid" if dim > 0 => {
                let spacing = match a.get("spacing") {
                    Some(c) => floats(c)?,
                    None => vec![0.02; 3],
                };
                let sp = [0, 1, 2].map(|i| spacing.get(i).copied().unwrap_or(0.02));
                // MuJoCo's check: points at least a diameter (and margin) apart.
                let margin = e
                    .find_children("contact")
                    .first()
                    .and_then(|c| c.attributes.get("margin"))
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .unwrap_or(0.0);
                let minspace = 2.0 * one(&a, "radius", 0.005)? as f64 + margin;
                if sp.iter().any(|&s| (s as f64) < minspace) {
                    return Err(RobotLoadError::Xml(format!(
                        "flexcomp {name:?}: spacing must be larger than geometry size"
                    )));
                }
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
                // Points alone are a chain of segments, or each its own
                // element.
                if elements.is_empty() && dim == 1 && points.len() >= 2 {
                    elements = (0..points.len() - 1).map(|i| vec![i, i + 1]).collect();
                } else if elements.is_empty() && dim == 0 {
                    elements = (0..points.len()).map(|i| vec![i]).collect();
                }
            }
            "gmsh" => {
                let Some(file) = a.get("file") else {
                    return Err(RobotLoadError::Invalid(format!(
                        "flexcomp {name:?}: a gmsh flexcomp needs a file"
                    )));
                };
                let path = if ctx.compiler.meshdir.is_empty() {
                    file.clone()
                } else {
                    format!("{}/{}", ctx.compiler.meshdir.trim_end_matches('/'), file)
                };
                let Some(bytes) = ctx.assets.resolve(&path) else {
                    model.warn_once(format!(
                        "MJCF: flexcomp gmsh {path:?} could not be read; left out"
                    ));
                    continue;
                };
                let (d2, mut pts, mut els) = gmsh_read(&bytes)
                    .map_err(|m| RobotLoadError::Invalid(format!("flexcomp {name:?}: {m}")))?;
                if a.get("dim").is_some_and(|d| d.trim() == "0") {
                    // The nodes alone.
                    els = (0..pts.len()).map(|i| vec![i]).collect();
                } else if d2 == 2 {
                    // A surface is a mesh: single precision, repeated
                    // vertices merged.
                    let v: Vec<[f32; 3]> = pts.iter().map(|p| p.map(|x| x as f32)).collect();
                    let f: Vec<[u32; 3]> =
                        els.iter().map(|e| [0, 1, 2].map(|k| e[k] as u32)).collect();
                    let (v, f) = super::merge_repeated(&v, &f);
                    pts = v.iter().map(|p| p.map(f64::from)).collect();
                    els = f.iter().map(|t| t.map(|i| i as usize).to_vec()).collect();
                }
                dim = if a.get("dim").is_some_and(|d| d.trim() == "0") {
                    0
                } else {
                    d2
                };
                elements = els;
                points = pts
                    .iter()
                    .map(|p| Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32))
                    .collect();
                mesh_points = Some(pts);
            }
            "mesh" => {
                let Some(file) = a.get("file") else {
                    return Err(RobotLoadError::Invalid(format!(
                        "flexcomp {name:?}: a mesh flexcomp needs a file"
                    )));
                };
                let path = if ctx.compiler.meshdir.is_empty() {
                    file.clone()
                } else {
                    format!("{}/{}", ctx.compiler.meshdir.trim_end_matches('/'), file)
                };
                let Some(bytes) = ctx.assets.resolve(&path) else {
                    model.warn_once(format!(
                        "MJCF: flexcomp mesh {path:?} could not be read; left out"
                    ));
                    continue;
                };
                // Vertices merged as MuJoCo merges them (`ProcessVertices`):
                // an OBJ's in file order, others' as their triangles list
                // them.
                let lower = path.to_ascii_lowercase();
                if lower.ends_with(".msh") {
                    return Err(RobotLoadError::Invalid(format!(
                        "flexcomp {name:?}: legacy MSH files are not supported in flexcomp"
                    )));
                }
                let (verts, faces) = if let Some((v, f)) = super::listed(&path, &bytes)? {
                    super::merge_repeated(&v, &f)
                } else {
                    let raw = mesh_from_bytes(&path, &bytes)?;
                    let src = super::MeshSource::from_geometry(&raw, [1.0; 3]);
                    (src.vertices.clone(), src.faces.clone())
                };
                let mut pts: Vec<[f64; 3]> = verts.iter().map(|v| v.map(f64::from)).collect();
                let faces = &faces;
                if dim == 2
                    && path.to_ascii_lowercase().ends_with(".obj")
                    && let Ok(text) = std::str::from_utf8(&bytes)
                {
                    mesh_uv = super::obj_texcoord(text);
                }
                match dim {
                    0 => elements = (0..pts.len()).map(|i| vec![i]).collect(),
                    2 => {
                        elements = faces
                            .iter()
                            .map(|f| f.iter().map(|&k| k as usize).collect())
                            .collect()
                    }
                    1 => {
                        elements = faces
                            .iter()
                            .map(|f| vec![f[0] as usize, f[1] as usize])
                            .collect()
                    }
                    _ => {
                        let origin = match a.get("origin") {
                            Some(o) => {
                                let v = floats(o)?;
                                [0, 1, 2].map(|k| v.get(k).copied().unwrap_or(0.0) as f64)
                            }
                            None => {
                                return Err(RobotLoadError::Invalid(format!(
                                    "flexcomp {name:?}: origin must be specified for mesh flexcomps if dim=3"
                                )));
                            }
                        };
                        pts.insert(0, origin);
                        for f in faces {
                            let t = [f[0] as usize + 1, f[1] as usize + 1, f[2] as usize + 1];
                            let e = |k: usize| [0, 1, 2].map(|i| pts[t[k]][i] - origin[i]);
                            let (e1, e2, e3) = (e(0), e(1), e(2));
                            let n = [
                                e1[1] * e2[2] - e1[2] * e2[1],
                                e1[2] * e2[0] - e1[0] * e2[2],
                                e1[0] * e2[1] - e1[1] * e2[0],
                            ];
                            if n[0] * e3[0] + n[1] * e3[1] + n[2] * e3[2] < 1e-15 {
                                continue;
                            }
                            elements.push(vec![0, t[0], t[1], t[2]]);
                        }
                    }
                }
                points = pts
                    .iter()
                    .map(|p| Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32))
                    .collect();
                mesh_points = Some(pts);
            }
            other => {
                let spacing = match a.get("spacing") {
                    Some(c) => floats(c)?,
                    None => vec![0.02; 3],
                };
                let sp = [0, 1, 2].map(|i| spacing.get(i).copied().unwrap_or(0.02) as f64);
                let margin = e
                    .find_children("contact")
                    .first()
                    .and_then(|c| c.attributes.get("margin"))
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .unwrap_or(0.0);
                let minspace = 2.0 * one(&a, "radius", 0.005)? as f64 + margin;
                if sp.iter().any(|&s| s < minspace) {
                    return Err(RobotLoadError::Xml(format!(
                        "flexcomp {name:?}: spacing must be larger than geometry size"
                    )));
                }
                let Some((d2, pts, els)) = flexcomp_shape(other, dim, n, sp) else {
                    model.warn_once(format!(
                        "MJCF: flexcomp type {other:?} is not read; left out"
                    ));
                    continue;
                };
                dim = d2;
                points = pts
                    .iter()
                    .map(|p| Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32))
                    .collect();
                elements = els;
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
        // Pins: by point, by range of points, or by grid coordinates one at
        // a time or in boxes; of an interpolated flex's nodes.
        let mut grid = n;
        let mut npin = points.len();
        let interpolated = match a.get("dof").map(String::as_str) {
            Some("trilinear") => 1,
            Some("quadratic") => 2,
            _ => 0,
        };
        if interpolated > 0 {
            let c = match a.get("cellcount") {
                Some(c) => floats(c)?,
                None => Vec::new(),
            };
            for k in 0..3 {
                let cells = if c.len() == 3 && c[0] >= 0.0 {
                    c[k].max(1.0) as usize
                } else {
                    1
                };
                grid[k] = cells * interpolated + 1;
            }
            npin = grid.iter().product();
        }
        let out_of_range = |what: &str| {
            RobotLoadError::Invalid(format!("flexcomp {name:?}: pin {what} out of range"))
        };
        let mut pinned = Vec::new();
        for pin in e.find_children("pin") {
            let ints = |what: &str| -> Result<Vec<i64>, RobotLoadError> {
                Ok(match pin.attributes.get(what) {
                    Some(v) => floats(v)?.into_iter().map(|x| x as i64).collect(),
                    None => Vec::new(),
                })
            };
            let point = |i: i64, what: &str| -> Result<usize, RobotLoadError> {
                usize::try_from(i)
                    .ok()
                    .filter(|&i| i < npin)
                    .ok_or_else(|| out_of_range(what))
            };
            for i in ints("id")? {
                pinned.push(point(i, "id")?);
            }
            for pair in ints("range")?.chunks(2) {
                let &[lo, hi] = pair else {
                    return Err(RobotLoadError::Invalid(format!(
                        "flexcomp {name:?}: pin range number must be multiple of 2"
                    )));
                };
                pinned.extend(point(lo, "range")?..=point(hi, "range")?);
            }
            let (at, boxes) = (ints("grid")?, ints("gridrange")?);
            if at.is_empty() && boxes.is_empty() {
                continue;
            }
            if dim < 2 || at.len() % dim != 0 || boxes.len() % (2 * dim) != 0 {
                return Err(RobotLoadError::Invalid(format!(
                    "flexcomp {name:?}: pin grid needs dim=2 or 3, and dim numbers a point"
                )));
            }
            let axes = |c: &[i64], what: &str| -> Result<[usize; 3], RobotLoadError> {
                let mut out = [0; 3];
                for (k, &x) in c.iter().enumerate() {
                    out[k] = usize::try_from(x)
                        .ok()
                        .filter(|&x| x < grid[k])
                        .ok_or_else(|| out_of_range(what))?;
                }
                Ok(out)
            };
            let id = |x: usize, y: usize, z: usize| {
                if dim == 2 {
                    x * grid[1] + y
                } else {
                    x * grid[1] * grid[2] + y * grid[2] + z
                }
            };
            for c in at.chunks(dim) {
                let [x, y, z] = axes(c, "grid")?;
                pinned.push(id(x, y, z));
            }
            for c in boxes.chunks(2 * dim) {
                let (lo, hi) = (axes(&c[..dim], "gridrange")?, axes(&c[dim..], "gridrange")?);
                for x in lo[0]..=hi[0] {
                    for y in lo[1]..=hi[1] {
                        pinned.extend((lo[2]..=hi[2]).map(|z| id(x, y, z)));
                    }
                }
            }
        }
        pinned.sort();
        pinned.dedup();
        let edge = ctx.flex_part(e, "edge", class);
        // Particles have nothing between them.
        if dim == 0 {
            let dof = a.get("dof").map(String::as_str);
            let given = |m: &HashMap<String, String>, k: &str| {
                m.get(k)
                    .is_some_and(|v| !matches!(v.as_str(), "0" | "none" | "false"))
            };
            let elastic = e.find_child("elasticity").is_some_and(|x| {
                ["young", "shear", "damping", "elastic2d"]
                    .iter()
                    .any(|k| given(&x.attributes, k))
            });
            if matches!(dof, Some("trilinear" | "quadratic"))
                || elastic
                || ["equality", "stiffness", "damping"]
                    .iter()
                    .any(|k| given(&edge, k))
            {
                return Err(RobotLoadError::Invalid(format!(
                    "flexcomp {name:?}: dim=0 flex does not support edges, elasticity or interpolated dof"
                )));
            }
        }
        // MuJoCo: edge springs only on cables.
        if dim > 1 && one(&edge, "stiffness", 0.0)? > 0.0 {
            return Err(RobotLoadError::Invalid(format!(
                "flexcomp {name:?}: edge stiffness only available for dim=1"
            )));
        }
        let elasticity = ctx.flex_part(e, "elasticity", class);
        let contact_attrs = ctx.flex_part(e, "contact", class);
        let contact = geom_contact(
            &contact_attrs,
            one(&contact_attrs, "contype", 1.0)? as i64,
            one(&contact_attrs, "conaffinity", 1.0)? as i64,
        )?;
        let has_unused = {
            let mut used = vec![false; points.len()];
            for &v in elements.iter().flatten() {
                used[v] = true;
            }
            used.iter().any(|u| !u)
        };
        // A mesh file's own texture coordinates go before any given.
        let (texcoord, elemtexcoord) = if dim != 2 || !mesh_uv.0.is_empty() {
            mesh_uv
        } else {
            let uv = cloth_texcoord(&a, &elasticity, ty, &n, points.len(), &name)?;
            let corners = if uv.is_empty() {
                Vec::new()
            } else {
                elements.iter().flatten().copied().collect()
            };
            (uv, corners)
        };
        let at: *const Element = e;
        ctx.flex_place.borrow_mut().push(
            ctx.flex_order
                .iter()
                .position(|x| x.0 == at)
                .or(Some(usize::MAX)),
        );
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
            exact: flex_exact(
                &a,
                &edge,
                &elasticity,
                &contact_attrs,
                ctx,
                dim,
                &n,
                ty,
                mesh_points,
            )
            .map(|mut x| {
                x.bodies_before = bodies_before(b, e);
                // Only a direct flexcomp with points no element uses
                // drops any.
                x.direct = x.direct && has_unused;
                x.texcoord = texcoord;
                x.elemtexcoord = elemtexcoord;
                x
            }),
        });
    }
    Ok(())
}

/// A 2D flexcomp's texture coordinates: those given, or those a generated
/// one makes for a material, and a grid, square or disc for the axes of a
/// given shear modulus too (`NeedTexcoord`).
fn cloth_texcoord(
    a: &Attrs,
    elasticity: &HashMap<String, String>,
    ty: &str,
    n: &[usize; 3],
    npoint: usize,
    name: &str,
) -> Result<Vec<[f32; 2]>, RobotLoadError> {
    let sheared = elasticity
        .get("shear")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .unwrap_or(0.0)
        > 0.0
        && matches!(
            elasticity.get("elastic2d").map(String::as_str),
            Some("stretch" | "both")
        )
        && !matches!(
            a.get("dof").map(String::as_str),
            Some("trilinear" | "quadratic")
        );
    if let Some(v) = a.get("texcoord") {
        let v = floats(v)?;
        if v.len() != 2 * npoint {
            return Err(RobotLoadError::Invalid(format!(
                "flexcomp {name:?}: two texture coordinates per vertex expected"
            )));
        }
        return Ok(v.as_chunks::<2>().0.to_vec());
    }
    let textured = a.get("material").is_some_and(|m| !m.is_empty());
    match ty {
        "grid" | "square" | "disc" if sheared || textured => {
            let over = [0, 1].map(|k| n[k].saturating_sub(1).max(1) as f64);
            let uv =
                |ix: usize, iy: usize| [(ix as f64 / over[0]) as f32, (iy as f64 / over[1]) as f32];
            Ok((0..n[0])
                .flat_map(|ix| (0..n[1]).map(move |iy| uv(ix, iy)))
                .collect())
        }
        // A box's, by its two coordinates on the side each point is listed on
        // (`BoxData`).
        "box" | "cylinder" | "ellipsoid" if textured => {
            let uv = |i: usize, u: usize, j: usize, v: usize| {
                let over = |k: usize| n[k].saturating_sub(1).max(1) as f32;
                [i as f32 / over(u), j as f32 / over(v)]
            };
            let bottom = (0..n[0]).flat_map(|ix| (0..n[1]).map(move |iy| uv(ix, 0, iy, 1)));
            let front = (0..2)
                .flat_map(|_| (0..n[0]).flat_map(|ix| (1..n[2]).map(move |iz| uv(ix, 0, iz, 2))));
            let left = (0..2).flat_map(|_| {
                (1..n[1].saturating_sub(1)).flat_map(|iy| (1..n[2]).map(move |iz| uv(iy, 1, iz, 2)))
            });
            Ok(bottom.chain(front).chain(left).collect())
        }
        _ => Ok(Vec::new()),
    }
}

/// The bodies an element's earlier siblings add to its parent: each
/// `<body>`, and those inside a `<frame>`.
fn bodies_before(parent: &Element, e: &Element) -> usize {
    fn count(el: &Element) -> usize {
        match el.name.as_str() {
            "body" => 1,
            "frame" => el.children.iter().map(count).sum(),
            _ => 0,
        }
    }
    parent
        .children
        .iter()
        .take_while(|c| !std::ptr::eq(*c, e))
        .map(count)
        .sum()
}

/// A GMSH mesh's points and elements and its dimension
/// (`mjCFlexcomp::LoadGMSH`): format 4.1 (text or binary, one block of
/// nodes and one of elements) or 2.2 text.
fn gmsh_read(bytes: &[u8]) -> Result<(usize, Vec<[f64; 3]>, Vec<Vec<usize>>), String> {
    let find =
        |pat: &str| -> Option<usize> { bytes.windows(pat.len()).position(|w| w == pat.as_bytes()) };
    if !bytes.starts_with(b"$MeshFormat") {
        return Err("GMSH file must begin with $MeshFormat".into());
    }
    let head = String::from_utf8_lossy(&bytes[11..bytes.len().min(64)]).to_string();
    let mut hw = head.split_whitespace();
    let version: f64 = hw
        .next()
        .and_then(|t| t.parse().ok())
        .ok_or("could not read GMSH header")?;
    let binary: i32 = hw
        .next()
        .and_then(|t| t.parse().ok())
        .ok_or("could not read GMSH header")?;
    let v100 = (100.0 * version).round() as i64;
    if v100 != 220 && v100 != 410 {
        return Err("only GMSH file format versions 4.1 and 2.2 are supported".into());
    }
    let (nb, ne) = (
        find("$Nodes").ok_or("GMSH file missing $Nodes")? + 7,
        find("$EndNodes").ok_or("missing $EndNodes")?,
    );
    let (eb, ee) = (
        find("$Elements").ok_or("GMSH file missing $Elements")? + 10,
        find("$EndElements").ok_or("missing $EndElements")?,
    );
    let mut points = Vec::new();
    let mut elements = Vec::new();
    let dim;
    if v100 == 410 && binary != 0 {
        let rd = |at: usize| -> u64 { u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) };
        let ri = |at: usize| -> i32 { i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) };
        let (blocks, nnodes, mintag) = (rd(nb), rd(nb + 8) as usize, rd(nb + 16) as usize);
        if blocks != 1 || rd(nb + 44) as usize != nnodes {
            return Err("all nodes must be in a single block".into());
        }
        dim = ri(nb + 32) as usize;
        let base = nb + 52 + 8 * nnodes;
        for i in 0..nnodes {
            let c = |k: usize| {
                f64::from_le_bytes(
                    bytes[base + 24 * i + 8 * k..base + 24 * i + 8 * k + 8]
                        .try_into()
                        .unwrap(),
                )
            };
            points.push([c(0), c(1), c(2)]);
        }
        let nel = rd(eb + 8) as usize;
        let mut at = eb + 52;
        for _ in 0..nel {
            at += 8;
            let mut e = Vec::new();
            for _ in 0..=dim {
                e.push(rd(at) as usize - mintag);
                at += 8;
            }
            elements.push(e);
        }
        return Ok((dim, points, elements));
    }
    if binary != 0 {
        // Each section's count is text; what follows it starts one byte
        // short of the first zero (`LoadGMSH22`).
        let section = |at: usize, end: usize| -> Result<(usize, usize), String> {
            let head = &bytes[at.min(end)..end.min(at + 10)];
            let len = head.iter().position(|&b| b == 0).unwrap_or(head.len());
            let digits = head.iter().take_while(|b| b.is_ascii_digit()).count();
            let count = std::str::from_utf8(&head[..digits])
                .ok()
                .and_then(|t| t.parse().ok());
            Ok((
                count.ok_or("invalid count in a GMSH section")?,
                at + len - 1,
            ))
        };
        let (nnodes, at) = section(nb, ne)?;
        if nnodes.checked_mul(28).is_none_or(|n| at + n > ne) {
            return Err("insufficient byte size of Nodes".into());
        }
        for i in 0..nnodes {
            let c = |k: usize| {
                let p = at + 28 * i + 4 + 8 * k;
                f64::from_le_bytes(bytes[p..p + 8].try_into().unwrap())
            };
            points.push([c(0), c(1), c(2)]);
        }
        let (nel, at) = section(eb, ee)?;
        let int = |k: usize| -> Result<i32, String> {
            let p = at + 4 * k;
            let b = bytes[..ee]
                .get(p..p + 4)
                .ok_or("insufficient byte size of Elements")?;
            Ok(i32::from_le_bytes(b.try_into().unwrap()))
        };
        let (d, per) = match int(0)? {
            2 => (2, 3),
            4 => (3, 4),
            _ => return Err("invalid number of node tags".into()),
        };
        // With entity tags every element has its own header; without, one
        // header is for them all.
        let tagged = int(2)? > 0;
        for i in 0..nel {
            let first = match () {
                _ if tagged => i * (6 + per) + 6,
                _ => 4 + 5 * i,
            };
            let e = (first..first + per)
                .map(|k| match int(k)? {
                    t if t >= 1 && t as usize <= nnodes => Ok(t as usize - 1),
                    _ => Err("invalid node tag".to_string()),
                })
                .collect::<Result<Vec<usize>, String>>()?;
            elements.push(e);
        }
        return Ok((d, points, elements));
    }
    let text = |a: usize, b: usize| String::from_utf8_lossy(&bytes[a..b]).to_string();
    let nodes = text(nb, ne);
    let elems = text(eb, ee);
    let mut nt = nodes.split_whitespace();
    let mut et = elems.split_whitespace();
    let num = |it: &mut std::str::SplitWhitespace| -> Result<f64, String> {
        it.next()
            .and_then(|t| t.parse::<f64>().ok())
            .ok_or_else(|| "error reading GMSH".to_string())
    };
    if v100 == 410 {
        let (blocks, nnodes, mintag, maxtag) = (
            num(&mut nt)?,
            num(&mut nt)? as usize,
            num(&mut nt)? as usize,
            num(&mut nt)? as usize,
        );
        let (edim, _etag, _par, inblock) = (
            num(&mut nt)? as usize,
            num(&mut nt)?,
            num(&mut nt)?,
            num(&mut nt)? as usize,
        );
        if blocks != 1.0 || nnodes != inblock || maxtag != inblock {
            return Err("all nodes must be in a single block".into());
        }
        dim = edim;
        for i in 0..nnodes {
            if num(&mut nt)? as usize != i + mintag {
                return Err("node tags must be sequential".into());
            }
        }
        for _ in 0..nnodes {
            points.push([num(&mut nt)?, num(&mut nt)?, num(&mut nt)?]);
        }
        let (_b, nel, _mn, _mx) = (
            num(&mut et)?,
            num(&mut et)? as usize,
            num(&mut et)?,
            num(&mut et)?,
        );
        let (_d, _t, _ty, _inb) = (num(&mut et)?, num(&mut et)?, num(&mut et)?, num(&mut et)?);
        for _ in 0..nel {
            num(&mut et)?;
            let mut e = Vec::new();
            for _ in 0..=dim {
                e.push(num(&mut et)? as usize - mintag);
            }
            elements.push(e);
        }
    } else {
        let nnodes = num(&mut nt)? as usize;
        for _ in 0..nnodes {
            num(&mut nt)?;
            points.push([num(&mut nt)?, num(&mut nt)?, num(&mut nt)?]);
        }
        let nel = num(&mut et)? as usize;
        // The first element's type sets the dimension for all.
        let mut nodes_per = 0;
        let mut d = 0;
        for i in 0..nel {
            num(&mut et)?;
            let ty = num(&mut et)? as usize;
            let ntags = num(&mut et)? as usize;
            if i == 0 {
                (d, nodes_per) = match ty {
                    2 => (2, 3),
                    4 => (3, 4),
                    _ => return Err("invalid number of node tags".into()),
                };
            }
            if ntags > 0 {
                num(&mut et)?;
                num(&mut et)?;
            }
            let mut e = Vec::new();
            for _ in 0..nodes_per {
                e.push(num(&mut et)? as usize - 1);
            }
            elements.push(e);
        }
        return Ok((d, points, elements));
    }
    Ok((dim, points, elements))
}

/// `mjuu_normvec` over the first `n` components.
fn normvec_n(v: &mut [f64], n: usize) -> f64 {
    let mut nrm = 0.0;
    for x in &v[..n] {
        nrm += x * x;
    }
    if nrm < 1e-14 {
        return 0.0;
    }
    let nrm = nrm.sqrt();
    if (nrm - 1.0).abs() > 1e-14 {
        for x in &mut v[..n] {
            *x /= nrm;
        }
    }
    nrm
}

/// A generated flexcomp's points (before its pose) and elements, in
/// double precision, and its dimension (`MakeGrid` for `circle`,
/// `MakeSquare` for `square` and `disc`, `MakeBox` for `box`, `cylinder`
/// and `ellipsoid`).
fn flexcomp_shape(
    ty: &str,
    dim: usize,
    count: [usize; 3],
    sp: [f64; 3],
) -> Option<(usize, Vec<[f64; 3]>, Vec<Vec<usize>>)> {
    let c = count.map(|x| x as f64);
    let mut points = Vec::new();
    let mut elements: Vec<Vec<usize>> = Vec::new();
    // Particles: the grid's points inside the shape, each an element.
    if dim == 0
        && matches!(
            ty,
            "grid" | "square" | "disc" | "box" | "cylinder" | "ellipsoid"
        )
    {
        let flat = matches!(ty, "square" | "disc");
        let unit = |i: usize, k: usize| {
            if count[k] > 1 {
                2.0 * i as f64 / (c[k] - 1.0) - 1.0
            } else {
                0.0
            }
        };
        let at = |i: usize, k: usize| sp[k] * (i as f64 - 0.5 * (c[k] - 1.0));
        for ix in 0..count[0] {
            let nx = unit(ix, 0);
            for iy in 0..count[1] {
                let ny = unit(iy, 1);
                if matches!(ty, "disc" | "cylinder") && nx * nx + ny * ny > 1.0 + 1e-12 {
                    continue;
                }
                for iz in 0..if flat { 1 } else { count[2] } {
                    let nz = unit(iz, 2);
                    if ty == "ellipsoid" && nx * nx + ny * ny + nz * nz > 1.0 + 1e-12 {
                        continue;
                    }
                    points.push([at(ix, 0), at(iy, 1), if flat { 0.0 } else { at(iz, 2) }]);
                }
            }
        }
        let elements = (0..points.len()).map(|i| vec![i]).collect();
        return (!points.is_empty()).then_some((0, points, elements));
    }
    match ty {
        "circle" => {
            if dim > 1 {
                return None;
            }
            for ix in 0..count[0] {
                if ix + 1 >= count[0] {
                    continue;
                }
                let theta = 2.0 * std::f64::consts::PI / (c[0] - 1.0);
                let radius = sp[0] / (theta / 2.0).sin() / 2.0;
                points.push([
                    radius * (theta * ix as f64).cos(),
                    radius * (theta * ix as f64).sin(),
                    0.0,
                ]);
                elements.push(if dim == 0 {
                    vec![ix]
                } else {
                    vec![ix, if ix == count[0] - 2 { 0 } else { ix + 1 }]
                });
            }
            Some((dim, points, elements))
        }
        "square" | "disc" => {
            let disc = ty == "disc";
            for ix in 0..count[0] {
                for iy in 0..count[1] {
                    let mut q2t = [[0, 1, 2], [0, 2, 3]];
                    let pos = [
                        sp[0] * (ix as f64 - 0.5 * (c[0] - 1.0)),
                        sp[1] * (iy as f64 - 0.5 * (c[1] - 1.0)),
                    ];
                    points.push([pos[0], pos[1], 0.0]);
                    let eps = 1e-14;
                    if disc
                        && ((pos[0] < -eps && pos[1] > -eps) || (pos[0] > -eps && pos[1] < -eps))
                    {
                        q2t[0][2] = 3;
                        q2t[1][0] = 1;
                    }
                    if ix + 1 < count[0] && iy + 1 < count[1] {
                        let id = |x: usize, y: usize| count[2] * count[1] * x + count[2] * y;
                        let v = [
                            id(ix, iy),
                            id(ix + 1, iy),
                            id(ix + 1, iy + 1),
                            id(ix, iy + 1),
                        ];
                        for t in q2t {
                            elements.push(t.iter().map(|&k| v[k]).collect());
                        }
                    }
                }
            }
            if disc {
                let size = [0.5 * sp[0] * (c[0] - 1.0), 0.5 * sp[1] * (c[1] - 1.0)];
                for p in &mut points {
                    let l0 = p[0].abs().max(p[1].abs());
                    normvec_n(p, 2);
                    p[0] *= size[0] * l0;
                    p[1] *= size[1] * l0;
                }
            }
            Some((2, points, elements))
        }
        "box" | "cylinder" | "ellipsoid" => {
            if count.iter().any(|&k| k < 2) {
                return None;
            }
            let size = [0, 1, 2].map(|k| 0.5 * sp[k] * (c[k] - 1.0));
            let project = |ix: usize, iy: usize, iz: usize| -> [f64; 3] {
                let mut p = [
                    2.0 * ix as f64 / (c[0] - 1.0) - 1.0,
                    2.0 * iy as f64 / (c[1] - 1.0) - 1.0,
                    2.0 * iz as f64 / (c[2] - 1.0) - 1.0,
                ];
                match ty {
                    "box" => {
                        for k in 0..3 {
                            p[k] *= size[k];
                        }
                    }
                    "cylinder" => {
                        let l0 = p[0].abs().max(p[1].abs());
                        normvec_n(&mut p, 2);
                        p[0] *= size[0] * l0;
                        p[1] *= size[1] * l0;
                        p[2] *= size[2];
                    }
                    _ => {
                        normvec_n(&mut p, 3);
                        for k in 0..3 {
                            p[k] *= size[k];
                        }
                    }
                }
                p
            };
            let [n0, n1, n2] = count;
            let box_id = |ix: usize, iy: usize, iz: usize| -> usize {
                if iz == 0 {
                    ix * n1 + iy + 1
                } else if iz == n2 - 1 {
                    n0 * n1 + ix * n1 + iy + 1
                } else if iy == 0 {
                    2 * n0 * n1 + ix * (n2 - 2) + iz - 1 + 1
                } else if iy == n1 - 1 {
                    2 * n0 * n1 + n0 * (n2 - 2) + ix * (n2 - 2) + iz - 1 + 1
                } else if ix == 0 {
                    2 * n0 * n1 + 2 * n0 * (n2 - 2) + (iy - 1) * (n2 - 2) + iz - 1 + 1
                } else {
                    2 * n0 * n1 + 2 * n0 * (n2 - 2) + (n1 - 2) * (n2 - 2) + (iy - 1) * (n2 - 2) + iz
                        - 1
                        + 1
                }
            };
            let lin = |ix: usize, iy: usize, iz: usize| ix * n1 * n2 + iy * n2 + iz;
            if dim == 3 {
                points.push([0.0; 3]);
            }
            // `MakeBox`'s `open` (true as flexcomp calls it): a surface
            // leaves out its top face.
            let open2 = dim == 2;
            let mut idx = vec![0usize; n0 * n1 * n2];
            let mut n = 0;
            for iz in [0, n2 - 1] {
                for ix in 0..n0 {
                    for iy in 0..n1 {
                        if open2 && iz != 0 {
                            continue;
                        }
                        points.push(project(ix, iy, iz));
                        idx[lin(ix, iy, iz)] = n;
                        n += 1;
                    }
                }
            }
            for iy in [0, n1 - 1] {
                for ix in 0..n0 {
                    for iz in 0..n2 {
                        if iz > 0 && (open2 || iz < n2 - 1) {
                            points.push(project(ix, iy, iz));
                            idx[lin(ix, iy, iz)] = n;
                            n += 1;
                        }
                    }
                }
            }
            for ix in [0, n0 - 1] {
                for iy in 0..n1 {
                    for iz in 0..n2 {
                        if iz > 0 && (open2 || iz < n2 - 1) && iy > 0 && iy < n1 - 1 {
                            points.push(project(ix, iy, iz));
                            idx[lin(ix, iy, iz)] = n;
                            n += 1;
                        }
                    }
                }
            }
            for iz in [0, n2 - 1] {
                for ix in 0..n0 {
                    for iy in 0..n1 {
                        if open2 && iz != 0 {
                            continue;
                        }
                        if ix + 1 < n0 && iy + 1 < n1 {
                            if dim == 3 {
                                elements.push(vec![
                                    0,
                                    box_id(ix, iy, iz),
                                    box_id(ix + 1, iy, iz),
                                    box_id(ix + 1, iy + 1, iz),
                                ]);
                                elements.push(vec![
                                    0,
                                    box_id(ix, iy, iz),
                                    box_id(ix, iy + 1, iz),
                                    box_id(ix + 1, iy + 1, iz),
                                ]);
                            } else {
                                let (s1, s2) = if iz == 0 { (1, 0) } else { (0, 1) };
                                elements.push(vec![
                                    idx[lin(ix, iy, iz)],
                                    idx[lin(ix + 1, iy + s1, iz)],
                                    idx[lin(ix + 1, iy + s2, iz)],
                                ]);
                                elements.push(vec![
                                    idx[lin(ix, iy, iz)],
                                    idx[lin(ix + s2, iy + 1, iz)],
                                    idx[lin(ix + s1, iy + 1, iz)],
                                ]);
                            }
                        }
                    }
                }
            }
            for iy in [0, n1 - 1] {
                for ix in 0..n0 {
                    for iz in 0..n2 {
                        if ix + 1 < n0 && iz + 1 < n2 {
                            if dim == 3 {
                                elements.push(vec![
                                    0,
                                    box_id(ix, iy, iz),
                                    box_id(ix + 1, iy, iz),
                                    box_id(ix + 1, iy, iz + 1),
                                ]);
                                elements.push(vec![
                                    0,
                                    box_id(ix, iy, iz),
                                    box_id(ix, iy, iz + 1),
                                    box_id(ix + 1, iy, iz + 1),
                                ]);
                            } else {
                                let (ix0, dx): (usize, i64) =
                                    if iy == 0 { (ix, 1) } else { (ix + 1, -1) };
                                let x1 = (ix0 as i64 + dx) as usize;
                                elements.push(vec![
                                    idx[lin(ix0, iy, iz)],
                                    idx[lin(x1, iy, iz)],
                                    idx[lin(x1, iy, iz + 1)],
                                ]);
                                elements.push(vec![
                                    idx[lin(ix0, iy, iz)],
                                    idx[lin(x1, iy, iz + 1)],
                                    idx[lin(ix0, iy, iz + 1)],
                                ]);
                            }
                        }
                    }
                }
            }
            for ix in [0, n0 - 1] {
                for iy in 0..n1 {
                    for iz in 0..n2 {
                        if iy + 1 < n1 && iz + 1 < n2 {
                            if dim == 3 {
                                elements.push(vec![
                                    0,
                                    box_id(ix, iy, iz),
                                    box_id(ix, iy + 1, iz),
                                    box_id(ix, iy + 1, iz + 1),
                                ]);
                                elements.push(vec![
                                    0,
                                    box_id(ix, iy, iz),
                                    box_id(ix, iy, iz + 1),
                                    box_id(ix, iy + 1, iz + 1),
                                ]);
                            } else {
                                let (iy0, dy): (usize, i64) =
                                    if ix != 0 { (iy, 1) } else { (iy + 1, -1) };
                                let y1 = (iy0 as i64 + dy) as usize;
                                elements.push(vec![
                                    idx[lin(ix, iy0, iz)],
                                    idx[lin(ix, y1, iz)],
                                    idx[lin(ix, y1, iz + 1)],
                                ]);
                                elements.push(vec![
                                    idx[lin(ix, iy0, iz)],
                                    idx[lin(ix, y1, iz + 1)],
                                    idx[lin(ix, iy0, iz + 1)],
                                ]);
                            }
                        }
                    }
                }
            }
            Some((dim, points, elements))
        }
        _ => None,
    }
}

/// A flexcomp's points and numbers in double precision, as MuJoCo's
/// `mjCFlexcomp::Make` computes them (grid and direct types).
#[allow(clippy::too_many_arguments)]
fn flex_exact(
    a: &Attrs,
    edge: &HashMap<String, String>,
    elasticity: &HashMap<String, String>,
    contact: &HashMap<String, String>,
    ctx: &Ctx,
    dim: usize,
    n: &[usize; 3],
    ty: &str,
    mesh_points: Option<Vec<[f64; 3]>>,
) -> Option<Box<super::FlexExact>> {
    let nums = |m: &HashMap<String, String>, k: &str| -> Option<Vec<f64>> {
        m.get(k).map(|v| {
            v.split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect()
        })
    };
    let num = |m: &HashMap<String, String>, k: &str, d: f64| {
        nums(m, k).and_then(|v| v.first().copied()).unwrap_or(d)
    };
    let a_map: HashMap<String, String> = a.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut points: Vec<[f64; 3]> = Vec::new();
    let direct;
    match ty {
        "grid" if dim > 0 => {
            direct = false;
            let sp = nums(&a_map, "spacing").unwrap_or(vec![0.02; 3]);
            let sp = [0, 1, 2].map(|i| sp.get(i).copied().unwrap_or(0.02));
            let c = n.map(|x| x as f64);
            match dim {
                1 => {
                    for ix in 0..n[0] {
                        points.push([sp[0] * (ix as f64 - 0.5 * (c[0] - 1.0)), 0.0, 0.0]);
                    }
                }
                2 => {
                    for ix in 0..n[0] {
                        for iy in 0..n[1] {
                            points.push([
                                sp[0] * (ix as f64 - 0.5 * (c[0] - 1.0)),
                                sp[1] * (iy as f64 - 0.5 * (c[1] - 1.0)),
                                0.0,
                            ]);
                        }
                    }
                }
                _ => {
                    for ix in 0..n[0] {
                        for iy in 0..n[1] {
                            for iz in 0..n[2] {
                                points.push([
                                    sp[0] * (ix as f64 - 0.5 * (c[0] - 1.0)),
                                    sp[1] * (iy as f64 - 0.5 * (c[1] - 1.0)),
                                    sp[2] * (iz as f64 - 0.5 * (c[2] - 1.0)),
                                ]);
                            }
                        }
                    }
                }
            }
        }
        "direct" => {
            direct = true;
            let p = nums(&a_map, "point")?;
            points = p.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        }
        "mesh" | "gmsh" => {
            direct = true;
            points = mesh_points?;
        }
        other => {
            direct = false;
            let sp = nums(&a_map, "spacing").unwrap_or(vec![0.02; 3]);
            let sp = [0, 1, 2].map(|i| sp.get(i).copied().unwrap_or(0.02));
            points = flexcomp_shape(other, dim, *n, sp)?.1;
        }
    }
    // Direct points are scaled; then every point is placed by the pose
    // (`mjuu_trnVecPose`).
    if direct && let Some(sc) = nums(&a_map, "scale") {
        for p in &mut points {
            for k in 0..3 {
                p[k] *= sc.get(k).copied().unwrap_or(1.0);
            }
        }
    }
    // The frames one by one, from the innermost out (`mjCFlexcomp::Make`).
    let pose = ctx
        .exact_pose(a)
        .unwrap_or([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    let pose = frame_chain(a)
        .into_iter()
        .rev()
        .fold(pose, |p, f| frame_accum(f, p));
    let (pos, q) = (
        [pose[0], pose[1], pose[2]],
        [pose[3], pose[4], pose[5], pose[6]],
    );
    for p in &mut points {
        let v = *p;
        let r = if v == [0.0; 3] {
            [0.0; 3]
        } else if q == [1.0, 0.0, 0.0, 0.0] {
            v
        } else {
            let t = [
                q[0] * v[0] + q[2] * v[2] - q[3] * v[1],
                q[0] * v[1] + q[3] * v[0] - q[1] * v[2],
                q[0] * v[2] + q[1] * v[1] - q[2] * v[0],
            ];
            [
                v[0] + 2.0 * (q[2] * t[2] - q[3] * t[1]),
                v[1] + 2.0 * (q[3] * t[0] - q[1] * t[2]),
                v[2] + 2.0 * (q[1] * t[1] - q[2] * t[0]),
            ]
        };
        *p = [r[0] + pos[0], r[1] + pos[1], r[2] + pos[2]];
    }
    let pair2 = |m: &HashMap<String, String>, k: &str, d: [f64; 2]| {
        let v = nums(m, k).unwrap_or_default();
        [
            v.first().copied().unwrap_or(d[0]),
            v.get(1).copied().unwrap_or(d[1]),
        ]
    };
    let five = |m: &HashMap<String, String>, k: &str, d: [f64; 5]| {
        let v = nums(m, k).unwrap_or_default();
        [0, 1, 2, 3, 4].map(|i| v.get(i).copied().unwrap_or(d[i]))
    };
    let fr = nums(contact, "friction").unwrap_or_default();
    Some(Box::new(super::FlexExact {
        points,
        mass: num(&a_map, "mass", 1.0),
        inertiabox: num(
            &a_map,
            "inertiabox",
            if dim == 0 {
                num(&a_map, "radius", 0.005)
            } else {
                0.005
            },
        ),
        radius: num(&a_map, "radius", 0.005),
        dof: match a.get("dof").map(String::as_str) {
            Some("radial") => 1,
            Some("2d") => 2,
            Some("trilinear") => 3,
            Some("quadratic") => 4,
            _ => 0,
        },
        rigid: a.get("rigid").is_some_and(|v| v == "true"),
        young: num(elasticity, "young", 0.0),
        poisson: num(elasticity, "poisson", 0.0),
        thickness: num(elasticity, "thickness", -1.0),
        damping: num(elasticity, "damping", 0.0),
        shear: num(elasticity, "shear", 0.0),
        section: (elasticity.get("section").map(String::as_str) == Some("box")) as u8,
        sectionsize: pair2(elasticity, "sectionsize", [0.0, 0.0]),
        stressyield: match nums(elasticity, "yield").unwrap_or_default()[..] {
            [] => [0.0; 2],
            // One strain is the bending yield too, of a rod or a shell.
            [y] => {
                let plain = !matches!(
                    a.get("dof").map(String::as_str),
                    Some("trilinear" | "quadratic")
                );
                let bends =
                    elasticity.get("elastic2d").is_some_and(|v| v != "none") || (plain && dim <= 2);
                [y, if bends { y } else { 0.0 }]
            }
            [y0, y1, ..] => [y0, y1],
        },
        adhesion: num(contact, "adhesion", 0.0),
        adhesionside: match contact.get("adhesionside").map(String::as_str) {
            Some("pos") => 1,
            Some("neg") => 2,
            _ => 0,
        },
        ipc: contact.get("ipc").is_some_and(|v| v == "true"),
        edge_stiffness: num(edge, "stiffness", 0.0),
        edge_damping: num(edge, "damping", 0.0),
        viscosity: 0.0,
        edge_equality: match edge.get("equality").map(String::as_str) {
            Some("true") => 1,
            Some("vert") => 2,
            Some("strain") => 3,
            _ => 0,
        },
        edge_solref: pair2(edge, "solref", [0.02, 1.0]),
        edge_solimp: five(edge, "solimp", [0.9, 0.95, 0.001, 0.5, 2.0]),
        friction: [
            fr.first().copied().unwrap_or(1.0),
            fr.get(1).copied().unwrap_or(0.005),
            fr.get(2).copied().unwrap_or(0.0001),
        ],
        solref: pair2(contact, "solref", [0.02, 1.0]),
        solimp: five(contact, "solimp", [0.9, 0.95, 0.001, 0.5, 2.0]),
        margin: num(contact, "margin", 0.0),
        gap: num(contact, "gap", 0.0),
        selfcollide: match contact.get("selfcollide").map(String::as_str) {
            Some("none") => 0,
            Some("narrow") => 1,
            Some("bvh") => 2,
            Some("sap") => 3,
            _ => 4,
        },
        internal: contact.get("internal").is_some_and(|v| v == "true"),
        activelayers: num(contact, "activelayers", 1.0) as i32,
        bodies_before: 0,
        direct,
        texcoord: Vec::new(),
        elemtexcoord: Vec::new(),
        raw_bodies: Vec::new(),
        raw_nodes: Vec::new(),
        raw_node: Vec::new(),
        explicit_eq: false,
        cellcount: {
            let c = nums(&a_map, "cellcount").unwrap_or_default();
            if c.len() == 3 && c[0] >= 0.0 {
                [c[0] as i32, c[1] as i32, c[2] as i32]
            } else {
                [1, 1, 1]
            }
        },
    }))
}
