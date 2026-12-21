//! MJCF model composition, as MuJoCo's reader does it while it reads the
//! world: `<attach>` and `<replicate>` (both mjSpec attachment).
//!
//! `<asset><model name file/>` names another MJCF file, and
//! `<attach model body|frame prefix/>` grafts that file's body (or frame, or
//! whole world) there, every name the child defines prefixed; without
//! `model`, a body or frame already read in this one is copied.
//! `<replicate count offset euler sep>` grafts its own contents `count`
//! times, each copy in a frame of its own, a number after every name.
//!
//! What refers to the grafted part comes along: after every attachment the
//! pairs, exclusions, tendons, equalities, actuators and sensors whose
//! references are found under the new names are copied to the end of their
//! lists (flexes and skins the same, by the bodies they ride on), and once a `<replicate>` is done those that named the original are
//! dropped with it (`mjCModel::operator+=`, `RemoveFromList`). From
//! another file also come its assets, its plugin instances, its default
//! classes (its `main` becoming `{prefix}main`), what
//! `<compiler conflict>` makes of its global settings ([`super::conflict`])
//! and its keyframes: each one's numbers stay on
//! the joints, actuators and mocap bodies they belong to, whatever is
//! copied or added around them, until the whole model is laid out
//! (`mjCModel::StoreKeyframes`).

use super::AssetResolver;
use super::RobotLoadError;
use crate::loaders::xml::Element;
use std::collections::{HashMap, HashSet};

/// Attributes of the tree, the assets and the defaults that name another
/// element.
const REFS: &[&str] = &[
    "class",
    "childclass",
    "mesh",
    "material",
    "texture",
    "hfield",
    "target",
    "instance",
];

/// The sections whose elements refer to the tree, in the order MuJoCo
/// copies them.
const LISTS: &[&str] = &[
    "deformable",
    "contact",
    "tendon",
    "equality",
    "actuator",
    "sensor",
];

/// The element that stands in the tree where an attachment's flexes join the
/// list, and the attribute by which a `<flex>` names it. One without comes
/// before every flex of the tree, as the reader has it.
pub(super) const FLEX_PLACE: &str = "flex:place";

/// The prefix and suffix a skin file's bone names take (`bone_prefix_`).
pub(super) const BONE_PREFIX: &str = "bone:prefix";
pub(super) const BONE_SUFFIX: &str = "bone:suffix";

/// The attribute that carries a keyframe's numbers on an element:
/// `key:{id}:{vector}`.
pub(super) fn key_attr(id: &str, vector: &str) -> String {
    format!("key:{id}:{vector}")
}

fn invalid(m: String) -> RobotLoadError {
    RobotLoadError::Invalid(m)
}

fn element(name: &str) -> Element {
    Element {
        name: name.into(),
        attributes: HashMap::new(),
        children: Vec::new(),
        text: String::new(),
    }
}

/// The kinds of object a reference can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Body,
    Frame,
    Joint,
    Geom,
    Site,
    Camera,
    Tendon,
    Actuator,
    Flex,
}

/// The names a part of the model defines.
#[derive(Default, Clone)]
struct Names {
    set: HashSet<(Kind, String)>,
    /// Flexcomps, which name bodies and joints of their own.
    flexcomps: Vec<String>,
    /// Where attached flexes go ([`FLEX_PLACE`]).
    places: HashSet<String>,
}

impl Names {
    fn has(&self, kind: Kind, name: &str) -> bool {
        self.set.contains(&(kind, name.to_string()))
            || (matches!(kind, Kind::Body | Kind::Joint)
                && self.flexcomps.iter().any(|f| flexcomp_makes(f, name)))
    }

    /// Everything the tree below `e` (and `e`) defines.
    fn collect(&mut self, e: &Element) {
        let kind = match e.name.as_str() {
            "body" => Some(Kind::Body),
            "frame" => Some(Kind::Frame),
            "joint" | "freejoint" => Some(Kind::Joint),
            "geom" => Some(Kind::Geom),
            "site" => Some(Kind::Site),
            "camera" => Some(Kind::Camera),
            "flexcomp" => Some(Kind::Flex),
            _ => None,
        };
        if e.name == FLEX_PLACE {
            self.places.extend(e.attributes.get("name").cloned());
        }
        if let (Some(k), Some(n)) = (kind, e.attributes.get("name")) {
            self.set.insert((k, n.clone()));
            if k == Kind::Flex {
                self.flexcomps.push(n.clone());
            }
        }
        for c in &e.children {
            self.collect(c);
        }
    }
}

/// Whether flexcomp `flex` makes a body or joint called `name`: a point's
/// (`{flex}_{i}`, its slides `{flex}_{i}_{axis}`) or a rod's twist.
pub(super) fn flexcomp_makes(flex: &str, name: &str) -> bool {
    name.strip_prefix(flex)
        .and_then(|r| r.strip_prefix('_'))
        .is_some_and(|r| {
            let r = r
                .strip_prefix("twist")
                .map_or(r, |t| t.trim_start_matches('_'));
            r.chars().all(|c| c.is_ascii_digit() || c == '_')
        })
}

/// How an attachment renames.
struct Space<'a> {
    prefix: &'a str,
    suffix: &'a str,
}

impl Space<'_> {
    fn of(&self, n: &str) -> String {
        format!("{}{n}{}", self.prefix, self.suffix)
    }
}

/// The references an element of a section makes: for each, the attribute and
/// what it names.
fn references(e: &Element) -> Vec<(&'static str, Kind)> {
    let mut out = Vec::new();
    let mut add = |key: &'static str, kind: Kind| {
        if e.attributes.contains_key(key) {
            out.push((key, kind));
        }
    };
    for k in ["joint", "joint1", "joint2", "jointinparent"] {
        add(k, Kind::Joint);
    }
    for k in ["body", "body1", "body2", "subtree1", "subtree2"] {
        add(k, Kind::Body);
    }
    for k in ["geom", "geom1", "geom2"] {
        add(k, Kind::Geom);
    }
    for k in [
        "site",
        "site1",
        "site2",
        "sidesite",
        "refsite",
        "cranksite",
        "slidersite",
    ] {
        add(k, Kind::Site);
    }
    for k in ["tendon", "tendon1", "tendon2"] {
        add(k, Kind::Tendon);
    }
    add("actuator", Kind::Actuator);
    add("camera", Kind::Camera);
    add("flex", Kind::Flex);
    for (name, ty) in [("objname", "objtype"), ("refname", "reftype")] {
        let kind = match e.attributes.get(ty).map(String::as_str) {
            Some("geom") => Kind::Geom,
            Some("site") => Kind::Site,
            Some("camera") => Kind::Camera,
            Some("joint") => Kind::Joint,
            Some("tendon") => Kind::Tendon,
            Some("actuator") => Kind::Actuator,
            Some("flex") => Kind::Flex,
            _ => Kind::Body,
        };
        add(name, kind);
    }
    out
}

/// The bodies a `<flex>` (`body`, `node`) or a `<skin>` (its bones') names.
fn carriers(e: &Element) -> Vec<String> {
    if e.name == "skin" {
        let bones = e.find_children("bone");
        return bones
            .iter()
            .map(|b| b.attributes.get("body").cloned().unwrap_or_default())
            .collect();
    }
    let lists = ["body", "node"]
        .into_iter()
        .filter_map(|k| e.attributes.get(k));
    lists
        .flat_map(|v| v.split_whitespace().map(String::from))
        .collect()
}

/// A `<flex>` or `<skin>` for an attachment, as [`namespaced`] for the rest:
/// left out unless every body it rides on came along (a flex may also ride
/// on the world). `file` says it comes from another file's model; in the
/// same one a skin that lists no bones stays where it is.
fn carried(e: &Element, made: &Names, space: &Space, file: bool) -> Option<Element> {
    let skin = e.name == "skin";
    let bodies = carriers(e);
    if skin && bodies.is_empty() && !file {
        return None;
    }
    let world = |b: &str| !skin && b == "world";
    if !bodies.iter().all(|b| world(b) || made.has(Kind::Body, b)) {
        return None;
    }
    let mut out = e.clone();
    if let Some(n) = out.attributes.get_mut("name") {
        *n = space.of(n);
    }
    if skin {
        for b in &mut out.children {
            if let Some(v) = b.attributes.get_mut("body") {
                *v = space.of(v);
            }
        }
        let before = e.attributes.get(BONE_PREFIX).map_or("", String::as_str);
        let after = e.attributes.get(BONE_SUFFIX).map_or("", String::as_str);
        out.attributes
            .insert(BONE_PREFIX.into(), format!("{}{before}", space.prefix));
        out.attributes
            .insert(BONE_SUFFIX.into(), format!("{after}{}", space.suffix));
        return Some(out);
    }
    for key in ["body", "node"] {
        if let Some(v) = out.attributes.get_mut(key) {
            let names = v
                .split_whitespace()
                .map(|b| if world(b) { b.into() } else { space.of(b) });
            *v = names.collect::<Vec<_>>().join(" ");
        }
    }
    Some(out)
}

/// `e`, an element of `section`, for an attachment that made `made` (under
/// the names before `space` renames them): its references renamed, or
/// `None` when MuJoCo does not find what it refers to and leaves it out
/// (`ResolveReferences`).
fn namespaced(section: &str, e: &Element, made: &Names, space: &Space) -> Option<Element> {
    let mut out = e.clone();
    if let Some(n) = out.attributes.get_mut("name") {
        *n = space.of(n);
    }
    if section == "tendon" {
        // Each step under the new name, else as written; at least one new.
        let mut found = 0;
        for c in &mut out.children {
            let refs = references(c);
            if refs.is_empty()
                || !refs
                    .iter()
                    .all(|(k, kind)| made.has(*kind, &c.attributes[*k]))
            {
                continue;
            }
            for (k, _) in refs {
                let v = c.attributes.get_mut(k).unwrap();
                *v = space.of(v);
            }
            found += 1;
        }
        return (found > 0).then_some(out);
    }
    let refs = references(e);
    let hits: Vec<bool> = refs
        .iter()
        .map(|(k, kind)| made.has(*kind, &e.attributes[*k]))
        .collect();
    let world =
        |(k, kind): &(&'static str, Kind)| *kind == Kind::Body && e.attributes[*k] == "world";
    let keep = match section {
        // Both namespaced, or one of them left as written.
        "contact" => hits.iter().any(|h| *h),
        // A sensor of nothing (a clock, the energies) is always found.
        "sensor" => refs.is_empty() || hits.iter().any(|h| *h),
        // Everything namespaced but the world.
        _ => {
            hits.iter().any(|h| *h)
                && refs
                    .iter()
                    .zip(&hits)
                    .all(|(r, h)| *h || (section == "equality" && world(r)))
        }
    };
    if !keep {
        return None;
    }
    for ((k, _), hit) in refs.iter().zip(&hits) {
        if *hit {
            let v = out.attributes.get_mut(*k).unwrap();
            *v = space.of(v);
        }
    }
    Some(out)
}

/// The elements outside the tree that refer to it, section by section, and
/// the keyframes whose numbers wait on the elements.
#[derive(Default, Clone)]
struct Lists {
    of: HashMap<&'static str, Vec<Element>>,
    keys: Vec<Element>,
}

impl Lists {
    /// The elements that refer to `made`, renamed by `space`, for an
    /// attachment to add (`mjCModel::operator+=`). A copy takes the
    /// keyframes' numbers with it (`ForgetKeyframes`). A flex goes to its own
    /// place in the attached part, or, without one there, to the part's head,
    /// called `head`.
    fn copies(
        &mut self,
        made: &Names,
        space: &Space,
        class: Option<&str>,
        head: &str,
    ) -> Vec<(&'static str, Element)> {
        let mut made = made.clone();
        let mut out = Vec::new();
        for section in LISTS {
            for e in self.of.get_mut(section).into_iter().flatten() {
                let new = if *section == "deformable" {
                    carried(e, &made, space, class.is_some())
                } else {
                    namespaced(section, e, &made, space)
                };
                let Some(mut n) = new else {
                    continue;
                };
                if e.name == "flex" {
                    let place = match e.attributes.get(FLEX_PLACE) {
                        Some(p) if made.places.contains(p) => space.of(p),
                        _ => head.to_string(),
                    };
                    n.attributes.insert(FLEX_PLACE.into(), place);
                }
                // What refers to a tendon or an actuator finds its copy.
                let kind = match *section {
                    "tendon" => Some(Kind::Tendon),
                    "actuator" => Some(Kind::Actuator),
                    "deformable" if e.name == "flex" => Some(Kind::Flex),
                    _ => None,
                };
                if let (Some(k), Some(name)) = (kind, e.attributes.get("name")) {
                    made.set.insert((k, name.clone()));
                }
                // Another file's elements take its defaults, materials and
                // plugin instances.
                if let Some(class) = class {
                    for key in ["class", "material", "instance"] {
                        if let Some(v) = n.attributes.get_mut(key)
                            && !(key == "class" && v == "main")
                        {
                            *v = space.of(v);
                        }
                    }
                    n.attributes
                        .entry("class".into())
                        .and_modify(|c| {
                            if c == "main" {
                                *c = class.to_string();
                            }
                        })
                        .or_insert_with(|| class.to_string());
                }
                forget_keys(e);
                out.push((*section, n));
            }
        }
        out
    }

    fn add(&mut self, elements: Vec<(&'static str, Element)>) {
        for (section, e) in elements {
            self.of.entry(section).or_default().push(e);
        }
    }

    /// Without what refers to `gone` (`mjCModel::RemoveFromList`).
    fn remove(&mut self, gone: &Names) {
        let mut gone = gone.clone();
        for section in LISTS {
            let kind = match *section {
                "tendon" => Some(Kind::Tendon),
                "actuator" => Some(Kind::Actuator),
                "deformable" => Some(Kind::Flex),
                _ => None,
            };
            let Some(list) = self.of.get_mut(section) else {
                continue;
            };
            list.retain(|e| {
                let refers = |e: &Element| {
                    references(e)
                        .iter()
                        .any(|(k, kind)| gone.has(*kind, &e.attributes[*k]))
                };
                let out = match *section {
                    "deformable" => carriers(e).iter().any(|b| gone.has(Kind::Body, b)),
                    "tendon" => refers(e) || e.children.iter().any(refers),
                    _ => refers(e),
                };
                if out
                    && e.name != "skin"
                    && let (Some(k), Some(n)) = (kind, e.attributes.get("name"))
                {
                    gone.set.insert((k, n.clone()));
                }
                !out
            });
        }
    }
}

/// The tree with every name of the child's prefixed, and its references to
/// the child's other names.
fn prefixed(e: &Element, space: &Space, defined: &HashSet<String>) -> Element {
    let mut out = e.clone();
    if let Some(n) = out.attributes.get_mut("name") {
        *n = space.of(n);
    }
    for key in REFS {
        if let Some(v) = out.attributes.get_mut(*key)
            && defined.contains(v.as_str())
        {
            *v = space.of(v);
        }
    }
    out.children = e
        .children
        .iter()
        .map(|c| prefixed(c, space, defined))
        .collect();
    out
}

/// Every `name` (and default `class`) an element tree defines.
fn all_names(e: &Element, out: &mut HashSet<String>) {
    if let Some(n) = e.attributes.get("name") {
        out.insert(n.clone());
    }
    if e.name == "default"
        && let Some(c) = e.attributes.get("class")
    {
        out.insert(c.clone());
    }
    for c in &e.children {
        all_names(c, out);
    }
}

/// The `tag` element called `name` below `e`, its class the one it stands
/// in when it gives none.
fn find(e: &Element, tag: &str, name: &str, class: Option<&String>) -> Option<Element> {
    for c in &e.children {
        if !matches!(c.name.as_str(), "body" | "frame") {
            continue;
        }
        let class = c.attributes.get("childclass").or(class);
        if c.name == tag && c.attributes.get("name").is_some_and(|n| n == name) {
            let mut out = c.clone();
            if let Some(class) = class {
                out.attributes.insert("childclass".into(), class.clone());
            }
            return Some(out);
        }
        if let Some(b) = find(c, tag, name, class) {
            return Some(b);
        }
    }
    None
}

/// A model file read and expanded, ready to be attached.
struct Child {
    root: Element,
    world: Element,
    lists: Lists,
    /// `<compiler>`'s attributes.
    compiler: HashMap<String, String>,
}

/// Each element keeps its own file's `<compiler>` in MuJoCo; here one reads
/// them all, so a child that reads its numbers otherwise is refused.
fn compatible(
    parent: &HashMap<String, String>,
    child: &Child,
    model: &str,
) -> Result<(), RobotLoadError> {
    let files = child.root.find_children("asset").iter().any(|a| {
        a.children
            .iter()
            .any(|c| c.attributes.contains_key("file") && c.name != "model")
    });
    for (key, default) in [
        ("angle", "degree"),
        ("eulerseq", "xyz"),
        ("autolimits", "true"),
        ("inertiafromgeom", "auto"),
        ("inertiagrouprange", "0 5"),
        ("boundmass", "0"),
        ("boundinertia", "0"),
        ("assetdir", ""),
        ("meshdir", ""),
        ("texturedir", ""),
    ] {
        let of = |c: &HashMap<String, String>| {
            c.get(key).cloned().unwrap_or_else(|| default.to_string())
        };
        if key.ends_with("dir") && !files {
            continue;
        }
        if of(parent) != of(&child.compiler) {
            return Err(invalid(format!(
                "attached model '{model}' has its own <compiler {key}=...>, which is not supported"
            )));
        }
    }
    Ok(())
}

/// What reading one model needs.
struct Reader<'a> {
    children: HashMap<String, Child>,
    compiler: HashMap<String, String>,
    lists: Lists,
    /// Sections other files bring: defaults and assets.
    sections: Vec<Element>,
    /// The global settings (`<option>`, `<size>`, `<visual>`), then what
    /// `merge` took from other files.
    settings: Vec<Element>,
    /// The attachments made, counted over every file.
    attached: usize,
    assets: &'a dyn AssetResolver,
}

fn compiler_of(root: &Element) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for c in root.find_children("compiler") {
        out.extend(c.attributes.clone());
    }
    out
}

impl Reader<'_> {
    /// The contents of `e`, read into the world: attachments made, replicates
    /// repeated. `root` is the world as read so far, for a copy of a part of
    /// it; `path` leads from there to where `e`'s contents go.
    fn read(
        &mut self,
        e: &Element,
        root: &mut Element,
        path: &mut Vec<usize>,
    ) -> Result<(), RobotLoadError> {
        for c in &e.children {
            match c.name.as_str() {
                "attach" => {
                    let grafted = self.attach(c, root)?;
                    at(root, path).children.push(grafted);
                }
                "replicate" => self.replicate(c, root, path)?,
                _ => {
                    let me = Element {
                        name: c.name.clone(),
                        attributes: c.attributes.clone(),
                        children: Vec::new(),
                        text: c.text.clone(),
                    };
                    let parent = at(root, path);
                    path.push(parent.children.len());
                    parent.children.push(me);
                    self.read(c, root, path)?;
                    path.pop();
                }
            }
        }
        Ok(())
    }

    /// `<attach>`: what it puts in the tree.
    fn attach(&mut self, c: &Element, root: &mut Element) -> Result<Element, RobotLoadError> {
        let get = |k: &str| c.attributes.get(k).map(String::as_str);
        let prefix = get("prefix").unwrap_or_default();
        let space = Space { prefix, suffix: "" };
        let source = match (get("body"), get("frame")) {
            (Some(b), _) => Some(("body", b)),
            (None, Some(f)) => Some(("frame", f)),
            _ => None,
        };
        let Some(model) = get("model") else {
            // A part of this model, as it is so far, again.
            let (tag, name) = source.ok_or_else(|| {
                invalid(
                    "either 'body' or 'frame' attribute must be specified for self-attach".into(),
                )
            })?;
            let part = find(root, tag, name, None).ok_or_else(|| {
                invalid(format!(
                    "could not find {tag} '{name}' in the current model for self-attachment"
                ))
            })?;
            if let Some(e) = find_mut(root, tag, name) {
                forget_keys(e);
            }
            let mut made = Names::default();
            made.collect(&part);
            let mut copy = renamed(&part, &space, &made);
            self.attached += 1;
            let head = format!("{FLEX_PLACE}:{}", self.attached);
            let new = self.lists.copies(&made, &space, None, &head);
            place_flexes(&new, &head, &mut copy);
            self.lists.add(new);
            return Ok(copy);
        };
        let child = self
            .children
            .get_mut(model)
            .ok_or_else(|| invalid(format!("could not find model '{model}'")))?;
        compatible(&self.compiler, child, model)?;
        let theirs: Vec<Element> = child
            .root
            .children
            .iter()
            .filter(|c| super::conflict::holds(c))
            .cloned()
            .collect();
        let policy = self
            .compiler
            .get("conflict")
            .map_or("warning", String::as_str);
        self.settings
            .extend(super::conflict::resolve(&self.settings, &theirs, policy)?);
        let main = format!("{prefix}main");
        let part = match source {
            Some((tag, name)) => find(&child.world, tag, name, None).ok_or_else(|| {
                invalid(format!(
                    "could not find {tag} '{name}' in model asset '{model}'"
                ))
            })?,
            None => Element {
                name: "frame".into(),
                attributes: HashMap::new(),
                children: child.world.children.clone(),
                text: String::new(),
            },
        };
        let mut defined = HashSet::new();
        all_names(&child.root, &mut defined);
        defined.remove("main");
        let mut made = Names::default();
        made.collect(&part);
        let mut grafted = prefixed(&part, &space, &defined);
        // The child's own `main`, prefixed, where no class is given.
        match grafted.attributes.get_mut("childclass") {
            Some(k) if k == "main" => *k = main.clone(),
            Some(_) => {}
            None => {
                grafted.attributes.insert("childclass".into(), main.clone());
            }
        }
        // Its keyframes: the numbers come with the elements, under an id of
        // this attachment's own (`PendingKeyName`).
        self.attached += 1;
        let serial = self.attached;
        let mut from = child.lists.clone();
        for k in &mut from.keys {
            if k.attributes.remove("key:own").is_none() {
                continue;
            }
            let n = k.attributes.entry("name".into()).or_default();
            *n = space.of(n);
            let id = k.attributes["key:pending"].clone();
            let new = format!("{id}.{serial}");
            rekey(&mut grafted, &id, &new);
            for e in from.of.get_mut("actuator").into_iter().flatten() {
                rekey(e, &id, &new);
            }
            k.attributes.insert("key:pending".into(), new);
        }
        let head = format!("{FLEX_PLACE}:{serial}");
        let new = from.copies(&made, &space, Some(&main), &head);
        place_flexes(&new, &head, &mut grafted);
        self.lists.add(new);
        self.lists.keys.append(&mut from.keys);
        // What others had brought to it goes with the first copy.
        for k in &child.lists.keys {
            if !k.attributes.contains_key("key:own") {
                let id = k.attributes["key:pending"].clone();
                forget_key(&mut child.world, &id);
                for e in child.lists.of.get_mut("actuator").into_iter().flatten() {
                    forget_key(e, &id);
                }
            }
        }
        // Its defaults, a class tree of their own, its plugin instances and
        // its assets.
        let mut top = element("default");
        for d in child.root.find_children("default") {
            top.children.extend(prefixed(d, &space, &defined).children);
        }
        top.attributes.insert("class".into(), main);
        top.attributes.insert("default:root".into(), "true".into());
        self.sections.push(top);
        for x in child.root.find_children("extension") {
            self.sections.push(prefixed(x, &space, &defined));
        }
        for a in child.root.find_children("asset") {
            let mut a = prefixed(a, &space, &defined);
            a.children.retain(|c| c.name != "model");
            self.sections.push(a);
        }
        Ok(grafted)
    }

    /// `<replicate>`: its contents read once, attached `count` times, then
    /// dropped.
    fn replicate(
        &mut self,
        c: &Element,
        root: &mut Element,
        path: &mut [usize],
    ) -> Result<(), RobotLoadError> {
        let numbers = |k: &str| -> Result<[f64; 3], RobotLoadError> {
            let v = c.attributes.get(k).map(|v| super::doubles(v)).transpose()?;
            let v = v.unwrap_or_default();
            Ok([0, 1, 2].map(|i| v.get(i).copied().unwrap_or(0.0)))
        };
        let count = c
            .attributes
            .get("count")
            .and_then(|v| v.trim().parse::<i64>().ok())
            .ok_or_else(|| invalid("<replicate> needs a count".into()))?
            .max(0) as usize;
        let offset = numbers("offset")?;
        let euler = numbers("euler")?;
        let sep = c.attributes.get("sep").cloned().unwrap_or_default();
        let digits = count.to_string().len();
        // Read in its own place, so that a copy of a part of it finds it.
        let slot = at(root, path).children.len();
        let mut frame = element("frame");
        if let Some(k) = c.attributes.get("childclass") {
            frame.attributes.insert("childclass".into(), k.clone());
        }
        at(root, path).children.push(frame);
        let mut inner = path.to_vec();
        inner.push(slot);
        self.read(c, root, &mut inner)?;
        let mut part = at(root, path).children.pop().unwrap();
        if part
            .children
            .iter()
            .any(|e| matches!(e.name.as_str(), "joint" | "freejoint"))
        {
            return Err(invalid(
                "joint cannot be a direct child of replicate".into(),
            ));
        }
        let mut made = Names::default();
        made.collect(&part);
        let degrees = self.compiler.get("angle").is_none_or(|a| a != "radian");
        let seq = self.compiler.get("eulerseq").map_or("xyz", String::as_str);
        let mut position = [0.0; 3];
        for i in 0..count {
            let suffix = format!("{sep}{i:0digits$}");
            let space = Space {
                prefix: "",
                suffix: &suffix,
            };
            // From the first copy's turn anew, for precision.
            let turn = super::mjcf::euler_quat(euler.map(|e| i as f64 * e), degrees, seq);
            let mut copy = renamed(&part, &space, &made);
            let text = |v: &[f64]| v.iter().map(f64::to_string).collect::<Vec<_>>().join(" ");
            copy.attributes.insert("pos".into(), text(&position));
            copy.attributes.insert("quat".into(), text(&turn));
            // The first copy takes the keyframes' numbers.
            forget_keys(&mut part);
            self.attached += 1;
            let head = format!("{FLEX_PLACE}:{}", self.attached);
            let new = self.lists.copies(&made, &space, None, &head);
            place_flexes(&new, &head, &mut copy);
            self.lists.add(new);
            at(root, path).children.push(copy);
            // `mjuu_frameaccum`: the offset in the frame turned so far.
            let d = super::mjcf::turned(turn, offset);
            for k in 0..3 {
                position[k] += d[k];
            }
        }
        self.lists.remove(&made);
        Ok(())
    }
}

/// The place called `head` put before `part`'s contents, when a flex among
/// `new` goes there.
fn place_flexes(new: &[(&'static str, Element)], head: &str, part: &mut Element) {
    if new
        .iter()
        .any(|(_, e)| e.attributes.get(FLEX_PLACE).is_some_and(|p| p == head))
    {
        let mut place = element(FLEX_PLACE);
        place.attributes.insert("name".into(), head.into());
        part.children.insert(0, place);
    }
}

/// The element itself that `find` finds.
fn find_mut<'e>(e: &'e mut Element, tag: &str, name: &str) -> Option<&'e mut Element> {
    for c in &mut e.children {
        if !matches!(c.name.as_str(), "body" | "frame") {
            continue;
        }
        if c.name == tag && c.attributes.get("name").is_some_and(|n| n == name) {
            return Some(c);
        }
        if let Some(b) = find_mut(c, tag, name) {
            return Some(b);
        }
    }
    None
}

/// The element `path` leads to.
fn at<'e>(root: &'e mut Element, path: &[usize]) -> &'e mut Element {
    let mut e = root;
    for &i in path {
        e = &mut e.children[i];
    }
    e
}

/// A copy of part of the same model: its names renamed, and the cameras' and
/// lights' targets inside it.
fn renamed(e: &Element, space: &Space, made: &Names) -> Element {
    let mut out = e.clone();
    if let Some(n) = out.attributes.get_mut("name") {
        *n = space.of(n);
    }
    if matches!(e.name.as_str(), "camera" | "light")
        && let Some(t) = out.attributes.get_mut("target")
        && made.has(Kind::Body, t)
    {
        *t = space.of(t);
    }
    out.children = e.children.iter().map(|c| renamed(c, space, made)).collect();
    out
}

/// The keyframes' numbers taken off `e` and what is below it.
fn forget_keys(e: &mut Element) {
    e.attributes.retain(|k, _| !k.starts_with("key:"));
    for c in &mut e.children {
        forget_keys(c);
    }
}

/// Keyframe `id`'s taken off.
fn forget_key(e: &mut Element, id: &str) {
    e.attributes.retain(|k, _| {
        k.strip_prefix("key:")
            .and_then(|k| k.rsplit_once(':'))
            .is_none_or(|(i, _)| i != id)
    });
    for c in &mut e.children {
        forget_key(c, id);
    }
}

/// Keyframe `id`'s numbers on `e` and below, filed under `new`.
fn rekey(e: &mut Element, id: &str, new: &str) {
    for what in ["qpos", "qvel", "ctrl", "mpos", "mquat"] {
        if let Some(v) = e.attributes.remove(&key_attr(id, what)) {
            e.attributes.insert(key_attr(new, what), v);
        }
    }
    for c in &mut e.children {
        rekey(c, id, new);
    }
}

/// The joints, then the mocap bodies, below `e` in the order MuJoCo lists
/// them: a body's own joints, then each child body's.
fn visit(e: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    fn own(e: &mut Element, f: &mut dyn FnMut(&mut Element)) {
        for c in &mut e.children {
            match c.name.as_str() {
                "joint" | "freejoint" => f(c),
                "frame" => own(c, f),
                _ => {}
            }
        }
    }
    fn kids(e: &mut Element, f: &mut dyn FnMut(&mut Element)) {
        for c in &mut e.children {
            match c.name.as_str() {
                "body" => visit(c, f),
                "frame" => kids(c, f),
                _ => {}
            }
        }
    }
    if e.name == "body" {
        f(e);
    }
    own(e, f);
    kids(e, f);
}

/// A child's own keyframes put on its elements, under `id`s no other file's
/// have.
fn store_keys(
    child: &mut Child,
    file: &str,
    serial: &mut usize,
    assets: &dyn AssetResolver,
) -> Result<(), RobotLoadError> {
    let keys: Vec<Element> = child
        .root
        .find_children("keyframe")
        .iter()
        .flat_map(|k| k.find_children("key"))
        .filter(|k| !k.attributes.contains_key("key:pending"))
        .cloned()
        .collect();
    if keys.is_empty() {
        return Ok(());
    }
    // The child compiled alone gives its layout.
    let layout = super::mjcf::from_expanded(&child.root, assets)?;
    let sizes: Vec<(usize, usize)> = layout
        .bodies
        .iter()
        .flat_map(|b| &b.joints)
        .map(|j| match j.kind {
            super::RobotJointKind::Free => (7, 6),
            super::RobotJointKind::Ball => (4, 3),
            _ => (1, 1),
        })
        .collect();
    let mut own = Vec::new();
    for key in keys {
        *serial += 1;
        let id = serial.to_string();
        let name = key.attributes.get("name").cloned().unwrap_or_default();
        let list = |k: &str| -> Result<Vec<f64>, RobotLoadError> {
            key.attributes
                .get(k)
                .map_or(Ok(Vec::new()), |v| super::doubles(v))
        };
        let (qpos, qvel, ctrl) = (list("qpos")?, list("qvel")?, list("ctrl")?);
        let (mpos, mquat) = (list("mpos")?, list("mquat")?);
        if !list("act")?.is_empty() || !list("plastic")?.is_empty() {
            return Err(invalid(format!(
                "attached model {file:?}: keyframe '{name}' gives act or plastic, which is not supported"
            )));
        }
        if !layout.flexes.is_empty() && !(qpos.is_empty() && qvel.is_empty()) {
            return Err(invalid(format!(
                "attached model {file:?}: keyframe '{name}' of a model with flexes is not supported"
            )));
        }
        let (nq, nv) = sizes.iter().fold((0, 0), |a, s| (a.0 + s.0, a.1 + s.1));
        for (what, n, size) in [("qpos", qpos.len(), nq), ("qvel", qvel.len(), nv)] {
            if n > size {
                return Err(invalid(format!(
                    "Keyframe '{name}' has invalid {what} size, got {n}, should be {size}"
                )));
            }
        }
        let text = |v: &[f64]| v.iter().map(f64::to_string).collect::<Vec<_>>().join(" ");
        let (mut j, mut q, mut v, mut mocap) = (0, 0, 0, 0);
        visit(&mut child.world, &mut |e| {
            if e.name == "body" {
                if e.attributes.get("mocap").is_some_and(|m| m == "true") {
                    for (what, list, n) in [("mpos", &mpos, 3), ("mquat", &mquat, 4)] {
                        if let Some(x) = list.chunks_exact(n).nth(mocap) {
                            e.attributes.insert(key_attr(&id, what), text(x));
                        }
                    }
                    mocap += 1;
                }
                return;
            }
            let (a, b) = sizes[j];
            // A joint given in part keeps the rest of its own pose; velocity
            // not given is none.
            if q < qpos.len() {
                let x = &qpos[q..(q + a).min(qpos.len())];
                e.attributes.insert(key_attr(&id, "qpos"), text(x));
            }
            if v < qvel.len() {
                let x = &qvel[v..(v + b).min(qvel.len())];
                e.attributes.insert(key_attr(&id, "qvel"), text(x));
            }
            j += 1;
            q += a;
            v += b;
        });
        for (e, x) in child
            .lists
            .of
            .get_mut("actuator")
            .into_iter()
            .flatten()
            .zip(&ctrl)
        {
            e.attributes.insert(key_attr(&id, "ctrl"), x.to_string());
        }
        let mut k = element("key");
        k.attributes.insert("name".into(), name);
        if let Some(t) = key.attributes.get("time") {
            k.attributes.insert("time".into(), t.clone());
        }
        k.attributes.insert("key:pending".into(), id);
        k.attributes.insert("key:own".into(), "true".into());
        own.push(k);
    }
    // Its own before those it took from others.
    own.append(&mut child.lists.keys);
    child.lists.keys = own;
    Ok(())
}

/// Read `root`'s world with every `<attach>` and `<replicate>` done
/// (`depth` guards nesting); `parse` reads an attached file's text as the
/// parent's own reader does.
pub(super) fn expand(
    root: Element,
    assets: &dyn AssetResolver,
    depth: usize,
    parse: &dyn Fn(&str, &dyn AssetResolver) -> Result<Element, RobotLoadError>,
) -> Result<Element, RobotLoadError> {
    let mut serial = 0;
    Ok(expand_child(root, assets, depth, &mut serial, parse)?.root)
}

fn expand_child(
    root: Element,
    assets: &dyn AssetResolver,
    depth: usize,
    serial: &mut usize,
    parse: &dyn Fn(&str, &dyn AssetResolver) -> Result<Element, RobotLoadError>,
) -> Result<Child, RobotLoadError> {
    if depth > 8 {
        return Err(invalid("<attach> nested more than 8 deep".into()));
    }
    let mut reader = Reader {
        children: HashMap::new(),
        compiler: compiler_of(&root),
        lists: Lists::default(),
        sections: Vec::new(),
        settings: root
            .children
            .iter()
            .filter(|c| super::conflict::holds(c))
            .cloned()
            .collect(),
        attached: 0,
        assets,
    };
    for a in root.find_children("asset") {
        for m in a.find_children("model") {
            let Some(file) = m.attributes.get("file") else {
                continue;
            };
            let bytes = reader
                .assets
                .resolve(file)
                .ok_or_else(|| invalid(format!("<model file={file:?}> could not be read")))?;
            let text =
                String::from_utf8(bytes).map_err(|_| invalid(format!("{file}: not text")))?;
            let mut child = expand_child(parse(&text, assets)?, assets, depth + 1, serial, parse)?;
            store_keys(&mut child, file, serial, assets)?;
            // Known by its own model name unless given one here.
            let name = m
                .attributes
                .get("name")
                .or_else(|| child.root.attributes.get("model"))
                .cloned()
                .unwrap_or_else(|| "MuJoCo Model".into());
            reader.children.insert(name, child);
        }
    }
    reader.attached = *serial;
    let given = reader.settings.len();
    let mut out = element(&root.name);
    out.attributes = root.attributes.clone();
    out.text = root.text.clone();
    for c in &root.children {
        match LISTS.iter().find(|l| **l == c.name) {
            Some(l) => reader
                .lists
                .of
                .entry(l)
                .or_default()
                .extend(c.children.iter().cloned()),
            None if c.name == "worldbody" => {}
            None => out.children.push(c.clone()),
        }
    }
    let mut world = element("worldbody");
    for w in root.find_children("worldbody") {
        reader.read(w, &mut world, &mut Vec::new())?;
    }
    for a in out.children.iter_mut().filter(|c| c.name == "asset") {
        a.children.retain(|c| c.name != "model");
    }
    *serial = reader.attached;
    out.children.extend(reader.settings.drain(given..));
    out.children.append(&mut reader.sections);
    for l in LISTS {
        if let Some(children) = reader.lists.of.get(l).filter(|v| !v.is_empty()) {
            let mut s = element(l);
            s.children = children.clone();
            out.children.push(s);
        }
    }
    // The model's own keyframes, then those that came with what it took.
    if !reader.lists.keys.is_empty() {
        let mut s = element("keyframe");
        s.children = reader.lists.keys.clone();
        out.children.push(s);
    }
    out.children.push(world.clone());
    Ok(Child {
        root: out,
        world,
        lists: reader.lists,
        compiler: reader.compiler,
    })
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use std::collections::HashMap;

    struct Files(HashMap<String, String>);
    impl AssetResolver for Files {
        fn resolve(&self, path: &str) -> Option<Vec<u8>> {
            self.0.get(path).map(|s| s.as_bytes().to_vec())
        }
    }

    /// A gripper file attached twice under two prefixes: both copies, their
    /// actuators and their default class.
    #[test]
    fn attach_twice() {
        let gripper = r#"<mujoco><default><joint damping="0.7"/></default>
            <worldbody><body name="base"><body name="finger"><joint name="slide" type="slide"/>
            <geom name="pad" type="box" size="0.01 0.01 0.01"/></body></body></worldbody>
            <actuator><position name="close" joint="slide" kp="10"/></actuator>
            <sensor><jointpos name="opening" joint="slide"/></sensor></mujoco>"#;
        let arm = r#"<mujoco><asset><model name="g" file="gripper.xml"/></asset>
            <worldbody><body name="left" pos="-1 0 0"><attach model="g" body="base" prefix="l_"/></body>
            <body name="right" pos="1 0 0"><attach model="g" body="base" prefix="r_"/></body>
            </worldbody></mujoco>"#;
        let files = Files(HashMap::from([(
            "gripper.xml".to_string(),
            gripper.to_string(),
        )]));
        let m = parse_mjcf(arm, &files).unwrap();
        for p in ["l_", "r_"] {
            assert!(m.bodies.iter().any(|b| b.name == format!("{p}finger")));
            assert!(m.actuators.iter().any(|a| a.name == format!("{p}close")));
            assert!(m.sensors.iter().any(|s| s.name == format!("{p}opening")));
            let j = m
                .bodies
                .iter()
                .flat_map(|b| &b.joints)
                .find(|j| j.name == format!("{p}slide"))
                .unwrap();
            assert!((j.damping - 0.7).abs() < 1e-6, "{}", j.damping);
        }
    }
}
