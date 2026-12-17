//! MJCF model composition (`<attach>`, MuJoCo's mjSpec attachment written
//! in XML): `<asset><model name file/>` names another MJCF file, and
//! `<attach model body prefix/>` inside a body grafts that file's body —
//! with everything below it — there, every name the child defines
//! prefixed. What the grafted part needs comes along under the same
//! prefix: the child's assets, its default classes (its `main` becoming
//! `{prefix}main`, the grafted root's class), and the actuators, sensors,
//! tendons, equalities and contact pairs and exclusions that refer only to
//! what was grafted. Without `body` the child's whole worldbody is
//! grafted. Keyframes are not carried over.

use super::AssetResolver;
use super::RobotLoadError;
use crate::loaders::xml::Element;
use std::collections::{HashMap, HashSet};

/// Attributes that name another element.
const REFS: &[&str] = &[
    "class",
    "childclass",
    "joint",
    "joint1",
    "joint2",
    "jointinparent",
    "body",
    "body1",
    "body2",
    "geom",
    "geom1",
    "geom2",
    "site",
    "site1",
    "site2",
    "sidesite",
    "refsite",
    "cranksite",
    "slidersite",
    "tendon",
    "tendon1",
    "tendon2",
    "actuator",
    "objname",
    "refname",
    "mesh",
    "material",
    "texture",
    "hfield",
    "target",
    "subtree1",
    "subtree2",
    "camera",
];

/// Attributes that name a kinematic object an element depends on.
const OBJECT_REFS: &[&str] = &[
    "joint",
    "joint1",
    "joint2",
    "jointinparent",
    "body",
    "body1",
    "body2",
    "geom",
    "geom1",
    "geom2",
    "site",
    "site1",
    "site2",
    "refsite",
    "cranksite",
    "slidersite",
    "tendon",
    "tendon1",
    "tendon2",
    "actuator",
    "objname",
    "refname",
    "subtree1",
    "subtree2",
];

/// Every `name` (and default `class`) an element tree defines.
fn names(e: &Element, out: &mut HashSet<String>) {
    if let Some(n) = e.attributes.get("name") {
        out.insert(n.clone());
    }
    if e.name == "default"
        && let Some(c) = e.attributes.get("class")
    {
        out.insert(c.clone());
    }
    for c in &e.children {
        names(c, out);
    }
}

/// The tree with every name the child defines prefixed, references too.
fn prefixed(e: &Element, prefix: &str, defined: &HashSet<String>) -> Element {
    let mut out = e.clone();
    if let Some(n) = out.attributes.get_mut("name") {
        *n = format!("{prefix}{n}");
    }
    for key in REFS {
        if let Some(v) = out.attributes.get_mut(*key)
            && defined.contains(v.as_str())
        {
            *v = format!("{prefix}{v}");
        }
    }
    out.children = e
        .children
        .iter()
        .map(|c| prefixed(c, prefix, defined))
        .collect();
    out
}

/// Whether every object an element (and its children) refers to is in
/// `kept` — or is not the child's at all.
fn refers_within(e: &Element, kept: &HashSet<String>, defined: &HashSet<String>) -> bool {
    for key in OBJECT_REFS {
        if let Some(v) = e.attributes.get(*key)
            && defined.contains(v.as_str())
            && !kept.contains(v.as_str())
        {
            return false;
        }
    }
    e.children.iter().all(|c| refers_within(c, kept, defined))
}

fn find_body<'a>(e: &'a Element, name: &str) -> Option<&'a Element> {
    for c in &e.children {
        if c.name == "body" && c.attributes.get("name").is_some_and(|n| n == name) {
            return Some(c);
        }
        if let Some(b) = find_body(c, name) {
            return Some(b);
        }
    }
    None
}

/// What one `<attach>` brings: the grafted elements, and the sections to
/// merge into the parent model.
struct Graft {
    elements: Vec<Element>,
    sections: Vec<Element>,
}

fn graft(child: &Element, body: Option<&str>, prefix: &str) -> Result<Graft, RobotLoadError> {
    let mut defined = HashSet::new();
    names(child, &mut defined);
    defined.insert("main".into());
    let worldbody = child
        .find_child("worldbody")
        .ok_or_else(|| RobotLoadError::Invalid("an attached model has no <worldbody>".into()))?;
    let roots: Vec<Element> = match body {
        Some(b) => vec![find_body(worldbody, b)
            .ok_or_else(|| RobotLoadError::Invalid(format!("attached model has no body {b:?}")))?
            .clone()],
        None => worldbody.children.clone(),
    };
    // What the grafted part defines (before prefixing).
    let mut kept = HashSet::new();
    for r in &roots {
        names(r, &mut kept);
    }
    let mut elements: Vec<Element> = roots
        .iter()
        .map(|r| prefixed(r, prefix, &defined))
        .collect();
    // The child's own defaults: its `main` class, prefixed, for the root.
    let has_defaults = !child.find_children("default").is_empty();
    if has_defaults {
        for e in &mut elements {
            if matches!(e.name.as_str(), "body" | "frame")
                && !e.attributes.contains_key("childclass")
            {
                e.attributes
                    .insert("childclass".into(), format!("{prefix}main"));
            }
        }
    }
    let mut sections = Vec::new();
    for d in child.find_children("default") {
        let mut d = prefixed(d, prefix, &defined);
        d.attributes
            .entry("class".into())
            .or_insert_with(|| format!("{prefix}main"));
        if d.attributes.get("class").is_some_and(|c| c == "main") {
            d.attributes.insert("class".into(), format!("{prefix}main"));
        }
        sections.push(Element {
            name: "default".into(),
            attributes: HashMap::new(),
            children: vec![d],
            text: String::new(),
        });
    }
    for a in child.find_children("asset") {
        let mut a = prefixed(a, prefix, &defined);
        a.children.retain(|c| c.name != "model");
        sections.push(a);
    }
    // Tendons over the grafted part, then what refers to it.
    let mut kept_all = kept.clone();
    for t in child.find_children("tendon") {
        for c in &t.children {
            if refers_within(c, &kept_all, &defined)
                && let Some(n) = c.attributes.get("name")
            {
                kept_all.insert(n.clone());
            }
        }
    }
    for section in ["tendon", "actuator", "sensor", "equality", "contact"] {
        for s in child.find_children(section) {
            let mut out = s.clone();
            out.children
                .retain(|c| refers_within(c, &kept_all, &defined));
            if section == "actuator" {
                for c in &out.children {
                    if let Some(n) = c.attributes.get("name") {
                        kept_all.insert(n.clone());
                    }
                }
            }
            if !out.children.is_empty() {
                sections.push(prefixed(&out, prefix, &defined));
            }
        }
    }
    Ok(Graft { elements, sections })
}

/// Replace every `<attach>` under `e`, collecting the sections to merge.
fn replace(
    e: &Element,
    models: &HashMap<String, Element>,
    sections: &mut Vec<Element>,
) -> Result<Element, RobotLoadError> {
    let mut out = Element {
        name: e.name.clone(),
        attributes: e.attributes.clone(),
        children: Vec::with_capacity(e.children.len()),
        text: e.text.clone(),
    };
    for c in &e.children {
        if c.name == "attach" {
            let model = c.attributes.get("model").cloned().unwrap_or_default();
            let child = models.get(&model).ok_or_else(|| {
                RobotLoadError::Invalid(format!("<attach model={model:?}>: no such <model>"))
            })?;
            let prefix = c.attributes.get("prefix").cloned().unwrap_or_default();
            let g = graft(child, c.attributes.get("body").map(String::as_str), &prefix)?;
            out.children.extend(g.elements);
            sections.extend(g.sections);
        } else {
            out.children.push(replace(c, models, sections)?);
        }
    }
    Ok(out)
}

/// Expand every `<attach>` of `root` (`depth` guards nesting); `parse`
/// reads an attached file's text as the parent's own reader does.
pub(super) fn expand(
    root: Element,
    assets: &dyn AssetResolver,
    depth: usize,
    parse: &dyn Fn(&str, &dyn AssetResolver) -> Result<Element, RobotLoadError>,
) -> Result<Element, RobotLoadError> {
    let mut files: Vec<(String, String)> = Vec::new();
    for a in root.find_children("asset") {
        for m in a.find_children("model") {
            if let (Some(n), Some(f)) = (m.attributes.get("name"), m.attributes.get("file")) {
                files.push((n.clone(), f.clone()));
            }
        }
    }
    if files.is_empty() {
        return Ok(root);
    }
    if depth > 8 {
        return Err(RobotLoadError::Invalid(
            "<attach> nested more than 8 deep".into(),
        ));
    }
    let mut models = HashMap::new();
    for (name, file) in files {
        let bytes = assets.resolve(&file).ok_or_else(|| {
            RobotLoadError::Invalid(format!("<model file={file:?}> could not be read"))
        })?;
        let text = String::from_utf8(bytes)
            .map_err(|_| RobotLoadError::Invalid(format!("{file}: not text")))?;
        let child = parse(&text, assets)?;
        models.insert(name, expand(child, assets, depth + 1, parse)?);
    }
    let mut sections = Vec::new();
    let mut out = replace(&root, &models, &mut sections)?;
    for a in out.children.iter_mut().filter(|c| c.name == "asset") {
        a.children.retain(|c| c.name != "model");
    }
    // Child defaults nest under the parent's top default class.
    for s in sections {
        if s.name == "default" {
            match out.children.iter_mut().find(|c| c.name == "default") {
                Some(top) => top.children.extend(s.children),
                None => out.children.insert(0, s),
            }
        } else {
            out.children.push(s);
        }
    }
    Ok(out)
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
