//! What an attached model's global settings do to the model it goes into:
//! MuJoCo's `ResolveConflicts` (`user_resolver.cc`), by the parent's
//! `<compiler conflict="warning|merge|error">`.
//!
//! A setting counts as authored when its file gives it, or when its value is
//! not MuJoCo's default (`mjs_isAuthored`). Where only the child authors one
//! the parent keeps its own, or under `merge` takes the child's. Where both
//! do and differ, `warning` keeps the parent's, `error` refuses the
//! attachment, and `merge` takes the finer or the larger for the settings
//! that have one (a time step, an iteration count) and refuses the rest.

use super::RobotLoadError;
use crate::loaders::xml::Element;
use std::collections::HashMap;

/// What `merge` makes of two authored values.
#[derive(Clone, Copy, PartialEq)]
enum Merge {
    Min,
    Max,
    Refuse,
}
use Merge::{Max, Min, Refuse};

/// The numeric settings: the element that holds each, its name, MuJoCo's
/// default and how it merges, in `VisitConflicts`' order.
const NUMBERS: &[(&[&str], &str, &[f64], Merge)] = &[
    (&["option"], "timestep", &[0.002], Min),
    (&["option"], "tolerance", &[1e-8], Min),
    (&["option"], "ls_tolerance", &[0.01], Min),
    (&["option"], "noslip_tolerance", &[1e-6], Min),
    (&["option"], "ccd_tolerance", &[1e-6], Min),
    (&["option"], "sleep_tolerance", &[1e-3], Min),
    (&["option"], "iterations", &[100.0], Max),
    (&["option"], "ls_iterations", &[50.0], Max),
    (&["option"], "noslip_iterations", &[0.0], Max),
    (&["option"], "ccd_iterations", &[35.0], Max),
    (&["option"], "sdf_iterations", &[10.0], Max),
    (&["option"], "sdf_initpoints", &[40.0], Max),
    (&["option"], "impratio", &[1.0], Refuse),
    (&["option"], "density", &[0.0], Refuse),
    (&["option"], "viscosity", &[0.0], Refuse),
    (&["option"], "o_margin", &[0.0], Refuse),
    (&["option"], "gravity", &[0.0, 0.0, -9.81], Refuse),
    (&["option"], "wind", &[0.0; 3], Refuse),
    (&["option"], "magnetic", &[0.0, -0.5, 0.0], Refuse),
    (&["option"], "o_solref", &[0.02, 1.0], Refuse),
    (
        &["option"],
        "o_solimp",
        &[0.9, 0.95, 0.001, 0.5, 2.0],
        Refuse,
    ),
    (
        &["option"],
        "o_friction",
        &[1.0, 1.0, 0.005, 0.0001, 0.0001],
        Refuse,
    ),
    (&["visual", "map"], "znear", &[0.01], Min),
    (&["visual", "global"], "realtime", &[1.0], Min),
    (&["visual", "map"], "zfar", &[50.0], Max),
    (&["size"], "memory", &[-1.0], Max),
    (&["size"], "njmax", &[-1.0], Max),
    (&["size"], "nconmax", &[-1.0], Max),
    (&["size"], "nuserdata", &[0.0], Max),
    (&["size"], "nkey", &[0.0], Max),
    (&["size"], "nuser_body", &[-1.0], Max),
    (&["size"], "nuser_jnt", &[-1.0], Max),
    (&["size"], "nuser_geom", &[-1.0], Max),
    (&["size"], "nuser_site", &[-1.0], Max),
    (&["size"], "nuser_cam", &[-1.0], Max),
    (&["size"], "nuser_tendon", &[-1.0], Max),
    (&["size"], "nuser_actuator", &[-1.0], Max),
    (&["size"], "nuser_sensor", &[-1.0], Max),
];

/// The `<option>` settings that are one of several words.
const WORDS: &[&str] = &[
    "integrator",
    "cone",
    "jacobian",
    "solver",
    "fricmix",
    "solmix",
];

/// The flags that are on unless disabled, then those off unless enabled.
const DISABLE: &[&str] = &[
    "constraint",
    "equality",
    "frictionloss",
    "limit",
    "contact",
    "spring",
    "damper",
    "gravity",
    "clampctrl",
    "warmstart",
    "filterparent",
    "actuation",
    "refsafe",
    "sensor",
    "midphase",
    "eulerdamp",
    "autoreset",
    "nativeccd",
    "island",
    "multiccd",
];
const ENABLE: &[&str] = &[
    "override",
    "energy",
    "fwdinv",
    "invdiscrete",
    "sleep",
    "diagexact",
    "ipc",
    "speculative",
    "primalnoslip",
];

/// Whether `e` holds settings this module resolves.
pub(super) fn holds(e: &Element) -> bool {
    matches!(e.name.as_str(), "option" | "size" | "visual")
}

/// Every element at `path`, in the order it is read.
fn at<'e>(sections: &'e [Element], path: &[&str]) -> Vec<&'e Element> {
    let mut found: Vec<&Element> = sections.iter().filter(|e| e.name == path[0]).collect();
    for step in &path[1..] {
        found = found
            .into_iter()
            .flat_map(|e| e.find_children(step))
            .collect();
    }
    found
}

/// A size, with the suffix `memory` may have.
fn size(text: &str) -> Option<f64> {
    let text = text.trim();
    let (digits, scale) = match text.bytes().last()? {
        b if b.is_ascii_digit() => (text, 0),
        b => (
            &text[..text.len() - 1],
            10 * (1 + "KMGTPE".find(b.to_ascii_uppercase() as char)?),
        ),
    };
    Some(digits.parse::<f64>().ok()? * (1u64 << scale) as f64)
}

/// A setting's value, a later element's numbers over an earlier one's, and
/// whether any gives it.
fn numbers(
    sections: &[Element],
    path: &[&str],
    key: &str,
    default: &[f64],
) -> Result<(Vec<f64>, bool), RobotLoadError> {
    let (mut value, mut given) = (default.to_vec(), false);
    for e in at(sections, path) {
        let Some(text) = e.attributes.get(key) else {
            continue;
        };
        let read = if key == "memory" {
            vec![size(text)
                .ok_or_else(|| RobotLoadError::Invalid(format!("<size memory={text:?}>")))?]
        } else {
            super::doubles(text)?
        };
        given |= !read.is_empty();
        for (to, x) in value.iter_mut().zip(read) {
            // MuJoCo keeps the visual settings in single precision.
            *to = if path[0] == "visual" {
                f64::from(x as f32)
            } else {
                x
            };
        }
    }
    Ok((value, given))
}

fn text(v: &[f64]) -> String {
    v.iter().map(f64::to_string).collect::<Vec<_>>().join(" ")
}

fn element(name: &str) -> Element {
    Element {
        name: name.into(),
        attributes: HashMap::new(),
        children: Vec::new(),
        text: String::new(),
    }
}

/// `key="value"` put on the element at `path` of `sections`' last section of
/// that name, made when it is not there.
fn put(sections: &mut Vec<Element>, path: &[&str], key: &str, value: String) {
    let i = sections
        .iter()
        .position(|e| e.name == path[0])
        .unwrap_or_else(|| {
            sections.push(element(path[0]));
            sections.len() - 1
        });
    if path.len() > 1 {
        put(&mut sections[i].children, &path[1..], key, value);
    } else {
        sections[i].attributes.insert(key.into(), value);
    }
}

/// The groups `actuatorgroupdisable` names.
fn groups(sections: &[Element]) -> Result<Vec<usize>, RobotLoadError> {
    let mut out = Vec::new();
    for e in at(sections, &["option"]) {
        if let Some(v) = e.attributes.get("actuatorgroupdisable") {
            out.extend(super::doubles(v)?.into_iter().map(|g| g as usize));
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// Attach a model whose settings are in `child` to one whose are in
/// `parent`: the sections that, read after the parent's own, leave it as
/// MuJoCo does.
pub(super) fn resolve(
    parent: &[Element],
    child: &[Element],
    policy: &str,
) -> Result<Vec<Element>, RobotLoadError> {
    let (merge, refuse) = (policy == "merge", policy == "error");
    let mut taken = Vec::new();
    let mut errors = Vec::new();
    for &(path, key, default, how) in NUMBERS {
        let (p, p_given) = numbers(parent, path, key, default)?;
        let (c, c_given) = numbers(child, path, key, default)?;
        if !(c_given || c != default) {
            continue;
        }
        let p_authored = p_given || p != default;
        if p == c || !p_authored {
            // Taken over, the parent authors it from here on.
            if merge && !p_given {
                put(&mut taken, path, key, text(&c));
            }
        } else if refuse || (merge && how == Refuse) {
            errors.push(format!(
                "{key}: parent has {}, child has {}",
                text(&p),
                text(&c)
            ));
        } else if merge {
            let one = if how == Min {
                p[0].min(c[0])
            } else {
                p[0].max(c[0])
            };
            put(&mut taken, path, key, text(&[one]));
        }
    }
    let last = |sections: &[Element], path: &[&str], key: &str| {
        at(sections, path)
            .into_iter()
            .filter_map(|e| e.attributes.get(key))
            .next_back()
            .cloned()
    };
    for key in WORDS {
        let Some(c) = last(child, &["option"], key) else {
            continue;
        };
        let p = last(parent, &["option"], key);
        match p {
            None if merge => put(&mut taken, &["option"], key, c),
            Some(p) if p != c && (merge || refuse) => {
                errors.push(format!("{key}: parent has {p}, child has {c}"));
            }
            _ => {}
        }
    }
    let flag = ["option", "flag"];
    for (names, set) in [(DISABLE, "disable"), (ENABLE, "enable")] {
        for name in names {
            let Some(c) = last(child, &flag, name) else {
                continue;
            };
            let p = last(parent, &flag, name);
            let c_set = c == set;
            let p_set = p.as_deref() == Some(set);
            if merge {
                // What either sets is set.
                if p.is_none() || (c_set && !p_set) {
                    let other = if set == "disable" {
                        "enable"
                    } else {
                        "disable"
                    };
                    let value = if c_set || p_set { set } else { other };
                    put(&mut taken, &flag, name, value.into());
                }
            } else if refuse && p.is_some() && c_set != p_set {
                let word = |on: bool| if on { "set" } else { "unset" };
                errors.push(format!(
                    "flag '{name}': parent {}, child {}",
                    word(p_set),
                    word(c_set)
                ));
            }
        }
    }
    if merge {
        let have = groups(parent)?;
        let more: Vec<f64> = groups(child)?
            .into_iter()
            .filter(|g| !have.contains(g))
            .map(|g| g as f64)
            .collect();
        if !more.is_empty() {
            put(&mut taken, &["option"], "actuatorgroupdisable", text(&more));
        }
    }
    if !errors.is_empty() {
        return Err(RobotLoadError::Invalid(format!(
            "Attach conflict, policy is '{policy}': {}",
            errors.join("; ")
        )));
    }
    Ok(taken)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections(xml: &str) -> Vec<Element> {
        super::super::document::parse(&format!("<mujoco>{xml}</mujoco>"))
            .unwrap()
            .children
    }

    /// Each policy over settings one side gives, both give and neither does.
    #[test]
    fn policies() {
        let parent = sections(
            r#"<option timestep="0.002" iterations="20"><flag energy="enable"/></option>"#,
        );
        let child = sections(
            r#"<option timestep="0.004" iterations="30" gravity="0 0 -5" cone="elliptic">
               <flag contact="disable" energy="disable"/></option>"#,
        );
        assert!(resolve(&parent, &child, "warning").unwrap().is_empty());
        let taken = resolve(&parent, &child, "merge").unwrap();
        let o = &taken[0].attributes;
        assert_eq!(
            (o["timestep"].as_str(), o["iterations"].as_str()),
            ("0.002", "30")
        );
        assert_eq!(
            (o["gravity"].as_str(), o["cone"].as_str()),
            ("0 0 -5", "elliptic")
        );
        let flags = &taken[0].find_child("flag").unwrap().attributes;
        assert_eq!(flags.get("contact").map(String::as_str), Some("disable"));
        assert_eq!(flags.get("energy"), None);
        assert!(resolve(&parent, &child, "error").is_err());
        // What cannot be merged, given by both.
        let other = sections(r#"<option gravity="0 0 -1"/>"#);
        assert!(resolve(&other, &child, "merge").is_err());
        // The same value is no conflict.
        assert!(resolve(&other, &other, "error").unwrap().is_empty());
    }

    #[test]
    fn memory_suffix() {
        assert_eq!(size("2K"), Some(2048.0));
        assert_eq!(size("-1"), Some(-1.0));
        assert_eq!(size("1x"), None);
    }
}
