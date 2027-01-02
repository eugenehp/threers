//! An assembly as JSON.

use super::mates::{
    Assembly, Component, ComponentId, Joined, Link, Mate, MateId, MateKind, Place, Pose, Travel,
};
use super::save::*;
use super::slots::Slots;
use super::CadError;
use crate::loaders::json::{self, Value};

fn travel(t: Travel) -> &'static str {
    match t {
        Travel::X => "x",
        Travel::Y => "y",
        Travel::Z => "z",
        Travel::Turn => "turn",
    }
}

fn kind_name(k: MateKind) -> &'static str {
    match k {
        MateKind::Fastened => "fastened",
        MateKind::Revolute => "revolute",
        MateKind::Slider => "slider",
        MateKind::Cylindrical => "cylindrical",
        MateKind::Planar => "planar",
        MateKind::Ball => "ball",
        MateKind::Parallel => "parallel",
        MateKind::PinSlot => "pin_slot",
        MateKind::Tangent => "tangent",
    }
}

pub(super) fn place(p: &Place) -> Value {
    match p {
        Place::Frame(f) => object([("frame", frame(f))]),
        Place::Face(f) => object([("face", face_ref(f))]),
        Place::Edge(e) => object([("edge", edge_ref(e))]),
        Place::In(c, p) => object([("in", object([("part", plain(c.0)), ("at", place(p))]))]),
    }
}

pub(super) fn component(c: &Component) -> Value {
    object([
        ("name", Value::string(&c.name)),
        ("fixed", Value::Bool(c.fixed)),
        ("origin", numbers(&c.pose.origin)),
        ("rotation", numbers(&c.pose.rotation)),
        (
            "assembly",
            c.inner.as_ref().map_or(Value::Null, |a| assembly(a)),
        ),
    ])
}

pub(super) fn mate(j: &Joined) -> Value {
    let m = &j.mate;
    let named = |t: Travel| Value::string(travel(t));
    object([
        ("name", Value::string(&j.name)),
        ("kind", Value::string(kind_name(m.kind))),
        ("parts", list(&m.parts, |p| plain(p.0))),
        ("places", list(&m.places, place)),
        ("flipped", Value::Bool(m.flipped)),
        (
            "held",
            list(&m.held, |(t, d)| Value::Array(vec![named(*t), dim(d)])),
        ),
        (
            "limits",
            list(&m.limits, |(t, lo, hi)| {
                Value::Array(vec![named(*t), dim(lo), dim(hi)])
            }),
        ),
        ("turn", j.turn.map_or(Value::Null, number)),
    ])
}

pub(super) fn link(l: &Link) -> Value {
    let end = |(m, t): (MateId, Travel)| Value::Array(vec![plain(m.0), Value::string(travel(t))]);
    object([
        ("from", end(l.from)),
        ("to", end(l.to)),
        ("ratio", dim(&l.ratio)),
        ("offset", dim(&l.offset)),
    ])
}

fn read_travel(v: &Value) -> Read<Travel> {
    let mut all = Travel::ALL.into_iter();
    all.find(|t| v.as_str() == Some(travel(*t)))
        .ok_or_else(|| format!("{} is not x, y, z or turn", v.to_json()))
}

fn read_name(v: &Value) -> Read<String> {
    let name = get(v, "name")?.as_str();
    name.map(String::from)
        .ok_or_else(|| "its name is no text".into())
}

pub(super) fn read_component(v: &Value) -> Read<Component> {
    let rotation: [f64; 4] = read_numbers(get(v, "rotation")?)?;
    if (rotation.iter().map(|c| c * c).sum::<f64>() - 1.0).abs() > 1e-6 {
        return Err("a rotation is not of length 1".into());
    }
    Ok(Component {
        name: read_name(v)?,
        part: None,
        inner: maybe(v, "assembly", read_assembly)?.map(Box::new),
        pose: Pose {
            origin: read_numbers(get(v, "origin")?)?,
            rotation,
        },
        fixed: read_bool(get(v, "fixed")?)?,
    })
}

pub(super) fn read_place(v: &Value) -> Read<Place> {
    match kind(v)? {
        ("frame", v) => read_frame(v).map(Place::Frame),
        ("face", v) => read_face_ref(v).map(Place::Face),
        ("edge", v) => read_edge_ref(v).map(Place::Edge),
        ("in", v) => {
            let part = read_any(get(v, "part")?)?;
            Ok(read_place(get(v, "at")?)?.of(ComponentId(part)))
        }
        (other, _) => Err(format!("a mate cannot be on {other:?}")),
    }
}

pub(super) fn read_mate(v: &Value, components: Option<&Slots<Component>>) -> Read<Joined> {
    let name = get(v, "kind")?.as_str();
    let mut kinds = MateKind::ALL.into_iter();
    let of = |v: &Value| match v.as_array().map(Vec::as_slice) {
        Some([t, d]) => Ok((read_travel(t)?, read_dim(d)?)),
        _ => Err("what is held is a travel and a value".to_string()),
    };
    let between = |v: &Value| match v.as_array().map(Vec::as_slice) {
        Some([t, lo, hi]) => Ok((read_travel(t)?, read_dim(lo)?, read_dim(hi)?)),
        _ => Err("a limit is a travel and two values".to_string()),
    };
    let part = |v: &Value| read_among(v, components).map(ComponentId);
    let two = |_| "a mate has two parts and two places".to_string();
    Ok(Joined {
        name: read_name(v)?,
        mate: Mate {
            kind: kinds
                .find(|k| name == Some(kind_name(*k)))
                .ok_or("there is no such kind of mate")?,
            parts: read_list(get(v, "parts")?, part)?.try_into().map_err(two)?,
            places: read_list(get(v, "places")?, read_place)?
                .try_into()
                .map_err(|_| "a mate has two parts and two places")?,
            flipped: read_bool(get(v, "flipped")?)?,
            held: read_list(get(v, "held")?, of)?,
            limits: read_list(get(v, "limits")?, between)?,
        },
        turn: maybe(v, "turn", read_number)?,
    })
}

pub(super) fn read_link(v: &Value, mates: Option<&Slots<Joined>>) -> Read<Link> {
    let end = |name: &str| match get(v, name)?.as_array().map(Vec::as_slice) {
        Some([m, t]) => Ok((MateId(read_among(m, mates)?), read_travel(t)?)),
        _ => Err("a link's end is a mate and a travel".to_string()),
    };
    Ok(Link {
        from: end("from")?,
        to: end("to")?,
        ratio: read_dim(get(v, "ratio")?)?,
        offset: read_dim(get(v, "offset")?)?,
    })
}

fn assembly(a: &Assembly) -> Value {
    object([
        ("version", index(VERSION)),
        ("components", slots(&a.components, component)),
        ("mates", slots(&a.mates, mate)),
        ("links", slots(&a.links, link)),
    ])
}

fn read_assembly(v: &Value) -> Read<Assembly> {
    let version = read_index(get(v, "version")?, usize::MAX)?;
    if version != VERSION {
        return Err(format!("version {version} is not one that is read here"));
    }
    let components = read_slots(get(v, "components")?, read_component)?;
    let mates = |v: &Value| read_mate(v, Some(&components));
    let mates = read_slots(get(v, "mates")?, mates)?;
    let links = |v: &Value| read_link(v, Some(&mates));
    let links = read_slots(get(v, "links")?, links)?;
    Ok(Assembly {
        components,
        mates,
        links,
    })
}

impl Assembly {
    /// The parts' names and where they are, the mates and the links as JSON,
    /// and the assemblies in it. The solids are not in it: save the
    /// [`History`](super::History) of each beside it.
    pub fn to_json(&self) -> String {
        assembly(self).to_json()
    }

    /// Reads what [`to_json`](Self::to_json) writes, ids and all. The parts
    /// are without their solids until [`set_part`](Self::set_part) brings
    /// them; mates on faces and edges need them to be solved.
    pub fn from_json(src: &str) -> Result<Assembly, CadError> {
        let read = || read_assembly(&json::parse(src)?);
        read().map_err(CadError)
    }
}
