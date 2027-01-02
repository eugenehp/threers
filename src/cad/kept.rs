//! What of a part, an assembly or a drawing can be compared and merged.

use super::history::{FeatureId, History, Item};
use super::mates::{Assembly, Component};
use super::save::*;
use super::save_assembly as joined;
use super::save_sheet as drawn;
use super::sheet::Sheet;
use super::slots::{Slots, SITE};
use crate::loaders::json::Value;
use std::collections::{BTreeMap, HashMap};

/// What [`Versions`](super::Versions) and [`Shared`](super::Shared) keep: a
/// [`History`], an [`Assembly`] or a [`Sheet`].
///
/// It is not for other types to implement.
pub trait Design: Kept {}
impl Design for History {}
impl Design for Assembly {}
impl Design for Sheet {}

/// What is known of a kind of design beyond its steps.
#[derive(Debug)]
pub struct Kind {
    pub(super) what: &'static str,
    /// Whether it matters which comes after which.
    pub(super) ordered: bool,
    /// Where a step goes if it does not: after what it rests on.
    pub(super) rank: fn(u64) -> (u64, u64),
    /// What a step that has no name is called.
    pub(super) step: fn(u64) -> String,
    pub(super) check: fn(u64, &Value) -> Read<()>,
    /// The steps that there must be for this one.
    pub(super) needs: fn(u64, &Value) -> Vec<u64>,
    pub(super) setting: fn(&str, &Value) -> Read<()>,
}

/// Steps by their ids; what is gone has no body.
pub type Steps<'a> = [(u64, Option<&'a Value>)];

pub trait Kept: Sized + Clone {
    #[doc(hidden)]
    fn kind() -> &'static Kind;
    #[doc(hidden)]
    fn settings(&self) -> Vec<(&'static str, Value)>;
    /// What others rest on comes before them.
    #[doc(hidden)]
    fn steps(&self) -> Vec<(u64, Value)>;
    /// Becomes another, with what is the same left as it is.
    #[doc(hidden)]
    fn become_these(&mut self, set: &BTreeMap<String, Value>, steps: &Steps) -> Read<()>;
    #[doc(hidden)]
    fn blank() -> Self;
    /// Who makes what is new from now on, and the first id that is free.
    #[doc(hidden)]
    fn made_by(&mut self, site: u32, next: u64);
}

fn by_ids(mut v: Value) -> Value {
    keyed(&mut v);
    v
}

fn tolerance(v: &Value) -> Read<f64> {
    match read_number(v)? {
        t if t > 0.0 => Ok(t),
        _ => Err("the tolerance is not above 0".into()),
    }
}

static PART: Kind = Kind {
    what: "part",
    ordered: true,
    rank: |id| (0, id),
    step: |id| format!("feature {id}"),
    check: |id, v| read_item(FeatureId(id), v, 0).map(drop),
    needs: |_, _| Vec::new(),
    setting: |name, v| match name {
        "tolerance" => tolerance(v).map(drop),
        _ => Err(format!("a part has no {name}")),
    },
};

impl Kept for History {
    fn kind() -> &'static Kind {
        &PART
    }

    fn settings(&self) -> Vec<(&'static str, Value)> {
        vec![("tolerance", number(self.tolerance))]
    }

    fn steps(&self) -> Vec<(u64, Value)> {
        let all = self.items.iter();
        all.map(|i| (i.id.0, by_ids(item_to_json(i)))).collect()
    }

    fn become_these(&mut self, set: &BTreeMap<String, Value>, steps: &Steps) -> Read<()> {
        let mut old: HashMap<u64, Item> = self.items.drain(..).map(|i| (i.id.0, i)).collect();
        if let Some(t) = set.get("tolerance") {
            self.tolerance = tolerance(t)?;
        }
        for (id, body) in steps {
            let Some(body) = body else { continue };
            let kept = old.remove(id);
            let kept = kept.filter(|i| same(&by_ids(item_to_json(i)), body));
            let item = match kept {
                Some(i) => i,
                None => {
                    self.revision += 1;
                    read_item(FeatureId(*id), body, self.revision)?
                }
            };
            self.items.push(item);
        }
        Ok(())
    }

    fn blank() -> Self {
        History::new(1.0)
    }

    fn made_by(&mut self, _: u32, next: u64) {
        self.next = next;
    }
}

/// One id for things of up to four sorts that are each numbered on their own.
fn pack(id: u64, sort: u64) -> u64 {
    let low = id & ((1 << SITE) - 1);
    id >> SITE << SITE | (low << 2 | sort)
}

fn unpack(id: u64) -> (u64, u64) {
    let low = id & ((1 << SITE) - 1);
    (id >> SITE << SITE | low >> 2, id & 3)
}

/// The ids in a list, or the one.
fn of(v: &Value, name: &str, sort: u64) -> Vec<u64> {
    let all = match v.get(name) {
        Some(Value::Array(a)) => &a[..],
        Some(v) => std::slice::from_ref(v),
        None => &[],
    };
    let all = all.iter().filter_map(|v| read_any(v).ok());
    all.map(|i| pack(i, sort)).collect()
}

static ASSEMBLY: Kind = Kind {
    what: "assembly",
    ordered: false,
    rank: |id| (id & 3, id),
    step: |id| match unpack(id) {
        (i, 0) => format!("part {i}"),
        (i, 1) => format!("mate {i}"),
        (i, _) => format!("link {i}"),
    },
    check: |id, v| match unpack(id).1 {
        0 => joined::read_component(v).map(drop),
        1 => joined::read_mate(v, None).map(drop),
        2 => joined::read_link(v, None).map(drop),
        _ => Err(format!("{id} is nothing in an assembly")),
    },
    needs: |id, v| match unpack(id).1 {
        1 => of(v, "parts", 0),
        // Each end is a mate and a travel.
        2 => ["from", "to"]
            .iter()
            .filter_map(|n| v.get(n)?.as_array()?.first())
            .filter_map(|m| Some(pack(read_any(m).ok()?, 1)))
            .collect(),
        _ => Vec::new(),
    },
    setting: |name, _| Err(format!("an assembly has no {name}")),
};

/// Gives a part as it was read its solid again, and those in it theirs.
fn carry(old: &mut Component, new: &mut Component) {
    new.part = old.part.take();
    if let (Some(a), Some(b)) = (&mut old.inner, &mut new.inner) {
        for (id, new) in b.components.iter_mut() {
            if let Some(old) = a.components.get_mut(id) {
                carry(old, new);
            }
        }
    }
}

impl Kept for Assembly {
    fn kind() -> &'static Kind {
        &ASSEMBLY
    }

    fn settings(&self) -> Vec<(&'static str, Value)> {
        Vec::new()
    }

    fn steps(&self) -> Vec<(u64, Value)> {
        let parts = self.components.iter();
        let parts = parts.map(|(i, c)| (pack(i, 0), by_ids(joined::component(c))));
        let mates = self.mates.iter();
        let mates = mates.map(|(i, m)| (pack(i, 1), joined::mate(m)));
        let links = self.links.iter();
        let links = links.map(|(i, l)| (pack(i, 2), joined::link(l)));
        parts.chain(mates).chain(links).collect()
    }

    fn become_these(&mut self, _: &BTreeMap<String, Value>, steps: &Steps) -> Read<()> {
        let mut old = std::mem::take(self);
        self.set_site(old.components.site);
        for (id, body) in steps {
            let (i, sort) = unpack(*id);
            match (sort, body) {
                (0, None) => self.components.put(i, None),
                (1, None) => self.mates.put(i, None),
                (_, None) => self.links.put(i, None),
                (0, Some(v)) => {
                    let was = old.components.take(i);
                    let c = match was {
                        Some(c) if same(&by_ids(joined::component(&c)), v) => c,
                        was => {
                            let mut c = joined::read_component(v)?;
                            if let Some(mut was) = was {
                                carry(&mut was, &mut c);
                            }
                            c
                        }
                    };
                    self.components.put(i, Some(c));
                }
                (1, Some(v)) => self.mates.put(i, Some(joined::read_mate(v, None)?)),
                (_, Some(v)) => self.links.put(i, Some(joined::read_link(v, None)?)),
            }
        }
        Ok(())
    }

    fn blank() -> Self {
        Assembly::new()
    }

    fn made_by(&mut self, site: u32, _: u64) {
        self.set_site(site);
    }
}

static SHEET: Kind = Kind {
    what: "sheet",
    ordered: false,
    rank: |id| (id & 3, id),
    step: |id| match unpack(id) {
        (i, 0) => format!("view {i}"),
        (i, _) => format!("note {i}"),
    },
    check: |id, v| match unpack(id).1 {
        0 => drawn::read_view(v).map(drop),
        1 => drawn::read_note(v, None).map(drop),
        _ => Err(format!("{id} is nothing on a sheet")),
    },
    needs: |id, v| match (unpack(id).1, v.as_object()) {
        (1, Some(o)) => o.values().flat_map(|v| of(v, "view", 0)).collect(),
        _ => Vec::new(),
    },
    setting: |name, v| {
        let mut one = drawn::settings(&Sheet::new([1.0; 2]));
        let known = one.iter_mut().find(|s| s.0 == name);
        known.ok_or_else(|| format!("a sheet has no {name}"))?.1 = v.clone();
        drawn::read_settings(&object_of(one)).map(drop)
    },
};

fn object_of(all: Vec<(&'static str, Value)>) -> Value {
    Value::Object(all.into_iter().map(|(n, v)| (n.into(), v)).collect())
}

impl Kept for Sheet {
    fn kind() -> &'static Kind {
        &SHEET
    }

    fn settings(&self) -> Vec<(&'static str, Value)> {
        drawn::settings(self)
    }

    fn steps(&self) -> Vec<(u64, Value)> {
        let views = self.views.iter().map(|(i, v)| (pack(i, 0), drawn::view(v)));
        let notes = self.notes.iter().map(|(i, n)| (pack(i, 1), drawn::note(n)));
        views.chain(notes).collect()
    }

    fn become_these(&mut self, set: &BTreeMap<String, Value>, steps: &Steps) -> Read<()> {
        let site = self.views.site;
        let set = set.iter().map(|(n, v)| (n.clone(), v.clone())).collect();
        *self = drawn::read_settings(&Value::Object(set))?;
        for (id, body) in steps {
            match unpack(*id) {
                (i, 0) => self.views.put(i, body.map(drawn::read_view).transpose()?),
                (i, _) => {
                    let n = body.map(|v| drawn::read_note(v, None)).transpose()?;
                    self.notes.put(i, n);
                }
            }
        }
        self.set_site(site);
        Ok(())
    }

    fn blank() -> Self {
        Sheet::new([1.0; 2])
    }

    fn made_by(&mut self, site: u32, _: u64) {
        self.set_site(site);
    }
}

pub(super) fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => a.to_bits() == b.to_bits(),
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
        }
        _ => false,
    }
}

/// Takes out what rests on something that is no longer there: a curve on a
/// point, a constraint on a curve, a mate on a part.
pub(super) fn mend(v: &mut Value) {
    fn keep(o: &mut HashMap<String, Value>, name: &str, sound: impl Fn(&Value) -> bool) {
        if let Some(Value::Object(all)) = o.get_mut(name) {
            all.retain(|_, v| matches!(v, Value::Bool(_)) || sound(v));
        }
    }
    fn slots<T>(
        o: &HashMap<String, Value>,
        name: &str,
        read: impl Fn(&Value) -> Read<T>,
    ) -> Slots<T> {
        let all = o.get(name).map(|v| read_slots(v, read));
        all.and_then(Result::ok).unwrap_or_default()
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(mend),
        Value::Object(o) => {
            o.values_mut().for_each(mend);
            if o.contains_key("curves") && o.contains_key("constraints") {
                let points = slots(o, "points", read_numbers::<2>);
                keep(o, "curves", |v| read_curve(v, &points).is_ok());
                let curves = slots(o, "curves", |v| read_curve(v, &points));
                keep(o, "constraints", |v| {
                    read_constraint(v, &points, &curves).is_ok()
                });
                if let Some(Value::Object(all)) = o.get_mut("construction") {
                    all.retain(|k, _| {
                        let id = k.strip_prefix('#').and_then(|k| k.parse().ok());
                        id.is_some_and(|id| curves.has(id))
                    });
                }
            }
            if o.contains_key("components") && o.contains_key("mates") {
                let parts = slots(o, "components", joined::read_component);
                let mate = |v: &Value| joined::read_mate(v, Some(&parts));
                keep(o, "mates", |v| mate(v).is_ok());
                let mates = slots(o, "mates", mate);
                keep(o, "links", |v| joined::read_link(v, Some(&mates)).is_ok());
            }
        }
        _ => {}
    }
}
