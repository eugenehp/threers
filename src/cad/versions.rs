//! A part's versions: kept, branched, compared and merged; and a part that
//! several people edit at once.

use super::kept::{mend, same, Design, Kind};
use super::save::{get, kind, object, read_bool, read_number, Read};
use super::slots::SITE;
use super::{CadError, History};
use crate::loaders::json::{self, Value};
use crate::params::Params;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::marker::PhantomData;

/// People's numbers are below this, and those of opened versions above.
const PEOPLE: u32 = 1 << 20;

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

fn whole(v: &Value) -> Read<u64> {
    let n = read_number(v)?;
    if n < 0.0 || n.fract() != 0.0 || n >= 9e15 {
        return Err(format!("{n} is not a whole number"));
    }
    Ok(n as u64)
}

fn text(v: &Value) -> Read<String> {
    let t = v.as_str().map(String::from);
    t.ok_or_else(|| format!("{} is no text", short(v)))
}

fn from_whole(n: u64) -> Value {
    Value::Number(n as f64)
}

/// A value for people to read.
fn short(v: &Value) -> String {
    let t = v.to_json();
    match t.char_indices().nth(77) {
        Some((i, _)) => format!("{}...", &t[..i]),
        None => t,
    }
}

/// A way into a value.
#[derive(Debug, Clone, PartialEq)]
enum Way {
    Member(String),
    At(usize),
}

/// A feature, a mate or a note say in a [`Doc`]. One that was removed keeps its place, for what was
/// put after it.
#[derive(Debug, Clone)]
struct Step {
    id: u64,
    gone: bool,
    body: Value,
}

/// A design and its parameters as values that can be compared.
#[derive(Debug, Clone)]
struct Doc {
    kind: &'static Kind,
    set: BTreeMap<String, Value>,
    steps: Vec<Step>,
    params: BTreeMap<String, Value>,
}

/// One thing that is done to a [`Doc`].
#[derive(Debug, Clone)]
enum Edit {
    Add {
        id: u64,
        after: Option<u64>,
        body: Value,
    },
    Remove(u64),
    Move {
        id: u64,
        after: Option<u64>,
    },
    /// A value that is null takes the member out.
    Set {
        id: u64,
        path: Vec<Way>,
        value: Value,
    },
    /// Null removes it.
    Param {
        name: String,
        value: Value,
    },
    Setting {
        name: String,
        value: Value,
    },
}

impl Doc {
    fn of<T: Design>(design: &T, params: &Params) -> Result<Doc, CadError> {
        let steps = design.steps().into_iter().map(|(id, body)| Step {
            id,
            gone: false,
            body,
        });
        let set = design.settings().into_iter();
        Ok(Doc {
            kind: T::kind(),
            set: set.map(|(n, v)| (n.into(), v)).collect(),
            steps: steps.collect(),
            params: params_of(params).map_err(CadError)?,
        })
    }

    fn alive(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|s| !s.gone)
    }

    fn step(&self, id: u64) -> Option<&Step> {
        self.alive().find(|s| s.id == id)
    }

    fn name(&self, id: u64) -> String {
        let s = self.steps.iter().find(|s| s.id == id);
        let name = s.and_then(|s| s.body.get("name")?.as_str().map(String::from));
        name.unwrap_or_else(|| (self.kind.step)(id))
    }

    fn params(&self) -> Result<Params, CadError> {
        read_params(&self.params).map_err(CadError)
    }

    /// Makes a design this one, with what is the same left as it is, so that
    /// it is not worked out again.
    fn write<T: Design>(&self, to: &mut T) -> Result<(), CadError> {
        let steps = self.steps.iter();
        let steps: Vec<_> = steps
            .map(|s| (s.id, (!s.gone).then_some(&s.body)))
            .collect();
        to.become_these(&self.set, &steps).map_err(CadError)
    }

    fn design<T: Design>(&self) -> Result<T, CadError> {
        let mut out = T::blank();
        self.write(&mut out)?;
        Ok(out)
    }

    /// Whether all is there that a step rests on.
    fn holds(&self, id: u64, body: &Value) -> bool {
        let mut needs = (self.kind.needs)(id, body).into_iter();
        needs.all(|n| self.step(n).is_some())
    }

    /// The first id of this one's that nobody has yet.
    fn next(&self, site: u32) -> u64 {
        let own = self
            .steps
            .iter()
            .map(|s| s.id)
            .filter(|i| i >> SITE == u64::from(site));
        own.max().map_or(u64::from(site) << SITE, |i| i + 1)
    }

    /// What makes this one into another.
    fn edits(&self, to: &Doc) -> Vec<Edit> {
        let mut out = Vec::new();
        for (name, value) in &to.set {
            if !self.set.get(name).is_some_and(|v| same(v, value)) {
                out.push(Edit::Setting {
                    name: name.clone(),
                    value: value.clone(),
                });
            }
        }
        let names: BTreeSet<&String> = self.params.keys().chain(to.params.keys()).collect();
        for n in names {
            let of = |d: &Doc| d.params.get(n).cloned().unwrap_or(Value::Null);
            let (a, b) = (of(self), of(to));
            if !same(&a, &b) {
                out.push(Edit::Param {
                    name: n.clone(),
                    value: b,
                });
            }
        }
        let place: HashMap<u64, usize> = self.alive().enumerate().map(|(i, s)| (s.id, i)).collect();
        // The most that can keep their order do.
        let common: Vec<(u64, usize)> = to
            .alive()
            .filter_map(|s| place.get(&s.id).map(|p| (s.id, *p)))
            .collect();
        let still = in_order(&common);
        let mut after = None;
        for s in to.alive() {
            if !place.contains_key(&s.id) {
                out.push(Edit::Add {
                    id: s.id,
                    after,
                    body: s.body.clone(),
                });
            } else if self.kind.ordered && !still.contains(&s.id) {
                out.push(Edit::Move { id: s.id, after });
            }
            after = Some(s.id);
        }
        for s in to.alive() {
            if let Some(old) = self.step(s.id) {
                let mut all = Vec::new();
                differ(&old.body, &s.body, &mut Vec::new(), &mut |path, value| {
                    all.push((path, value));
                });
                // What goes, goes last, and first what rests on the rest.
                let (gone, there): (Vec<_>, Vec<_>) =
                    all.into_iter().partition(|c| matches!(c.1, Value::Null));
                let all = there.into_iter().chain(gone.into_iter().rev());
                out.extend(all.map(|(path, value)| Edit::Set {
                    id: s.id,
                    path,
                    value,
                }));
            }
        }
        // The same again: what rests on others is after them.
        let stays: HashSet<u64> = to.alive().map(|s| s.id).collect();
        let removed = self.alive().filter(|s| !stays.contains(&s.id));
        let mut removed: Vec<Edit> = removed.map(|s| Edit::Remove(s.id)).collect();
        removed.reverse();
        out.extend(removed);
        out
    }

    /// Takes a step out of the order and puts it after another.
    fn put(&mut self, s: Step, after: Option<u64>) {
        let at = match after {
            _ if !self.kind.ordered => {
                let key = (self.kind.rank)(s.id);
                self.steps.partition_point(|t| (self.kind.rank)(t.id) < key)
            }
            None => 0,
            Some(a) => {
                let at = self.steps.iter().position(|s| s.id == a);
                at.map_or(self.steps.len(), |i| i + 1)
            }
        };
        self.steps.insert(at, s);
    }

    /// False if it cannot be done here, and then nothing is.
    fn apply(&mut self, e: &Edit) -> bool {
        match e {
            Edit::Setting { name, value } => {
                let sound = (self.kind.setting)(name, value).is_ok();
                if sound {
                    self.set.insert(name.clone(), value.clone());
                }
                sound
            }
            Edit::Param { name, value } => {
                if matches!(value, Value::Null) {
                    return self.params.remove(name).is_some();
                }
                let one = BTreeMap::from([(name.clone(), value.clone())]);
                let sound = read_params(&one).is_ok();
                if sound {
                    self.params.extend(one);
                }
                sound
            }
            Edit::Add { id, after, body } => {
                let was = self.steps.iter().position(|s| s.id == *id);
                if was.is_some_and(|i| !self.steps[i].gone) || *after == Some(*id) {
                    return false;
                }
                if (self.kind.check)(*id, body).is_err() || !self.holds(*id, body) {
                    return false;
                }
                if let Some(i) = was {
                    self.steps.remove(i);
                }
                let s = Step {
                    id: *id,
                    gone: false,
                    body: body.clone(),
                };
                self.put(s, *after);
                true
            }
            Edit::Remove(id) => {
                if self.step(*id).is_none() {
                    return false;
                }
                // With what rests on it.
                let mut out = vec![*id];
                while let Some(id) = out.pop() {
                    let needs = self.kind.needs;
                    for s in self.steps.iter_mut().filter(|s| !s.gone) {
                        if s.id == id {
                            s.gone = true;
                        } else if needs(s.id, &s.body).contains(&id) {
                            out.push(s.id);
                        }
                    }
                }
                true
            }
            Edit::Move { id, after } => {
                let i = self.steps.iter().position(|s| s.id == *id && !s.gone);
                let Some(i) = i.filter(|_| *after != Some(*id)) else {
                    return false;
                };
                let s = self.steps.remove(i);
                self.put(s, *after);
                true
            }
            Edit::Set { id, path, value } => {
                let Some(i) = self.steps.iter().position(|s| s.id == *id && !s.gone) else {
                    return false;
                };
                let mut body = self.steps[i].body.clone();
                if !set(&mut body, path, value) {
                    return false;
                }
                let check = self.kind.check;
                if check(*id, &body).is_err() {
                    if !matches!(value, Value::Null | Value::Bool(false)) {
                        return false;
                    }
                    // What somebody else put on what is now gone goes too.
                    mend(&mut body);
                    if check(*id, &body).is_err() {
                        return false;
                    }
                }
                if !self.holds(*id, &body) {
                    return false;
                }
                self.steps[i].body = body;
                true
            }
        }
    }
}

fn params_of(p: &Params) -> Read<BTreeMap<String, Value>> {
    let v = json::parse(&p.to_json())?;
    let list = get(&v, "params")?.as_array().ok_or("no list of params")?;
    list.iter()
        .map(|p| Ok((text(get(p, "name")?)?, p.clone())))
        .collect()
}

fn read_params(p: &BTreeMap<String, Value>) -> Read<Params> {
    for (name, v) in p {
        if v.get("name").and_then(Value::as_str) != Some(name) {
            return Err(format!("the parameter {name} has another name"));
        }
    }
    let all = Value::Array(p.values().cloned().collect());
    Params::from_json(&object([("params", all)]).to_json()).map_err(|e| e.to_string())
}

/// Of ids with their old places, the longest run whose places go up.
fn in_order(v: &[(u64, usize)]) -> HashSet<u64> {
    // The last of the best run of each length, and what came before each.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![usize::MAX; v.len()];
    for i in 0..v.len() {
        let k = ends.partition_point(|&e| v[e].1 < v[i].1);
        if k > 0 {
            before[i] = ends[k - 1];
        }
        if k == ends.len() {
            ends.push(i);
        } else {
            ends[k] = i;
        }
    }
    let mut out = HashSet::new();
    let mut i = ends.last().copied().unwrap_or(usize::MAX);
    while i != usize::MAX {
        out.insert(v[i].0);
        i = before[i];
    }
    out
}

/// Where two values differ, as deep down as the parts of them stand on their
/// own.
///
/// A list of another length changes with all that is beside it. So does an
/// object that is another kind. Things with ids of their own, such as a
/// sketch's points, each stand alone.
fn differ(a: &Value, b: &Value, path: &mut Vec<Way>, out: &mut dyn FnMut(Vec<Way>, Value)) {
    if same(a, b) {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let ids = x.keys().chain(y.keys()).all(|k| k.starts_with('#'));
            let other = !ids
                && (x.len() == 1 || y.len() == 1)
                && !(x.len() == y.len() && x.keys().all(|k| y.contains_key(k)));
            let longer = x.iter().any(|(k, v)| match (v, y.get(k)) {
                (Value::Array(v), Some(Value::Array(w))) => v.len() != w.len(),
                _ => false,
            });
            if !other && !longer {
                // What rests on others is after them.
                let rank = |k: &String| {
                    const LAST: [&str; 6] = [
                        "components",
                        "curves",
                        "construction",
                        "constraints",
                        "mates",
                        "links",
                    ];
                    LAST.iter().position(|l| l == k).map_or(0, |i| i + 1)
                };
                let keys = x.keys().chain(y.keys()).map(|k| (rank(k), k));
                for (_, k) in keys.collect::<BTreeSet<_>>() {
                    let of = |o: &HashMap<String, Value>| o.get(k).cloned().unwrap_or(Value::Null);
                    path.push(Way::Member(k.clone()));
                    differ(&of(x), &of(y), path, out);
                    path.pop();
                }
                return;
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            // A point is one thing.
            if x.iter().chain(y).any(|v| v.as_number().is_none()) {
                for (i, (v, w)) in x.iter().zip(y).enumerate() {
                    path.push(Way::At(i));
                    differ(v, w, path, out);
                    path.pop();
                }
                return;
            }
        }
        _ => {}
    }
    out(path.clone(), b.clone());
}

fn find<'a>(v: &'a Value, path: &[Way]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, p| match p {
        Way::Member(k) => v.get(k),
        Way::At(i) => v.as_array()?.get(*i),
    })
}

fn set(v: &mut Value, path: &[Way], to: &Value) -> bool {
    match (path, v) {
        ([], v) => {
            *v = to.clone();
            true
        }
        ([Way::Member(k)], Value::Object(o)) if matches!(to, Value::Null) => o.remove(k).is_some(),
        ([Way::Member(k)], Value::Object(o)) => {
            o.insert(k.clone(), to.clone());
            true
        }
        ([Way::Member(k), rest @ ..], Value::Object(o)) => {
            o.get_mut(k).is_some_and(|v| set(v, rest, to))
        }
        ([Way::At(i), rest @ ..], Value::Array(a)) => {
            a.get_mut(*i).is_some_and(|v| set(v, rest, to))
        }
        _ => false,
    }
}

/// A difference between two versions, for people to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    /// A feature's or a parameter's name.
    pub what: String,
    /// Which of its dimensions, as in a saved file; empty if it is all of it.
    pub place: String,
    /// `None` if it was not there.
    pub before: Option<String>,
    /// `None` if it is no longer there.
    pub after: Option<String>,
}

fn says(from: &Doc, to: &Doc, e: &Edit) -> Difference {
    let some = |v: Option<&Value>| v.filter(|v| !matches!(v, Value::Null)).map(short);
    let all = |d: &Doc, id: &u64| {
        let s = d.step(*id).map(|s| &s.body);
        some(s.map(|b| b.get("feature").unwrap_or(b)))
    };
    let (what, place, before, after) = match e {
        Edit::Setting { name, value } => {
            let old = some(from.set.get(name));
            (String::new(), name.clone(), old, some(Some(value)))
        }
        Edit::Param { name, value } => {
            let old = some(from.params.get(name));
            (name.clone(), String::new(), old, some(Some(value)))
        }
        Edit::Add { id, .. } => (to.name(*id), String::new(), None, all(to, id)),
        Edit::Remove(id) => (from.name(*id), String::new(), all(from, id), None),
        Edit::Move { id, after } => {
            let old = from
                .alive()
                .take_while(|s| s.id != *id)
                .last()
                .map(|s| s.id);
            let on = |a: Option<u64>, d: &Doc| {
                Some(a.map_or("first".into(), |a| format!("after {}", d.name(a))))
            };
            (
                from.name(*id),
                "place".into(),
                on(old, from),
                on(*after, to),
            )
        }
        Edit::Set { id, path, value } => {
            // Without the feature's kind, which says nothing.
            let inner = matches!(path.first(), Some(Way::Member(k)) if k == "feature");
            let skip = if inner { 2 } else { 0 };
            let place: Vec<String> = path
                .iter()
                .skip(skip)
                .map(|p| match p {
                    Way::Member(k) => k.clone(),
                    Way::At(i) => i.to_string(),
                })
                .collect();
            let old = from.step(*id).and_then(|s| find(&s.body, path));
            (
                from.name(*id),
                place.join("."),
                some(old),
                some(Some(value)),
            )
        }
    };
    Difference {
        what,
        place,
        before,
        after,
    }
}

/// Something that two versions changed each in its own way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub ours: Difference,
    pub theirs: Difference,
}

/// Two versions in one, as [`Versions::merge`] makes it. Where they conflict
/// it is as ours has it until [`take`](Self::take).
#[derive(Debug, Clone)]
pub struct Merge<T = History> {
    base: Doc,
    theirs_doc: Doc,
    ours: Vec<Edit>,
    /// Those that do not conflict, and those that do once they are taken.
    theirs: Vec<(Edit, bool)>,
    conflicts: Vec<(Conflict, usize)>,
    parents: [VersionId; 2],
    of: PhantomData<fn() -> T>,
}

/// What a solve found, rather than what somebody did: where a part that is
/// not fixed is, and how far a mate has turned.
fn found(doc: &Doc, e: &Edit) -> bool {
    let Edit::Set { id, path, .. } = e else {
        return false;
    };
    let name = |w: Option<&Way>| match w {
        Some(Way::Member(k)) => k.clone(),
        _ => String::new(),
    };
    let last = name(path.last());
    let own = &path[..path.len().saturating_sub(1)];
    // A part's own, or those of one in it.
    let sort = match own {
        [] => String::new(),
        [.., list, _] => name(Some(list)),
        _ => return false,
    };
    let Some(whole) = doc.step(*id).and_then(|s| find(&s.body, own)) else {
        return false;
    };
    match last.as_str() {
        "turn" => doc.kind.what == "assembly" && (sort.is_empty() || sort == "mates"),
        "origin" | "rotation" => {
            let part = sort.is_empty() || sort == "components";
            part && matches!(whole.get("fixed"), Some(Value::Bool(false)))
        }
        _ => false,
    }
}

/// What a change puts a step on that it was not on before.
fn leans(base: &Doc, to: &Doc, e: &Edit) -> Vec<u64> {
    let (Edit::Add { id, .. } | Edit::Set { id, .. }) = e else {
        return Vec::new();
    };
    let of = |d: &Doc| {
        let s = d.step(*id);
        s.map_or(Vec::new(), |s| (d.kind.needs)(*id, &s.body))
    };
    let old = of(base);
    of(to).into_iter().filter(|n| !old.contains(n)).collect()
}

impl<T: Design> Merge<T> {
    fn new(base: Doc, ours: &Doc, theirs: &Doc, parents: [VersionId; 2]) -> Merge<T> {
        let (a, b) = (base.edits(ours), base.edits(theirs));
        let mut out = Merge {
            theirs_doc: theirs.clone(),
            ours: a,
            theirs: Vec::new(),
            conflicts: Vec::new(),
            parents,
            base,
            of: PhantomData,
        };
        let mut told = HashSet::new();
        for e in b {
            match out
                .ours
                .iter()
                .map(|o| {
                    let on = |r: &Edit, d: &Doc, e: &Edit| match r {
                        Edit::Remove(id) => leans(&out.base, d, e).contains(id),
                        _ => false,
                    };
                    if on(o, theirs, &e) || on(&e, ours, o) {
                        return (o, Clash::Yes);
                    }
                    match clash(o, &e) {
                        // Each found their own: the next solve finds it again.
                        Clash::Yes if found(ours, o) && found(theirs, &e) => (o, Clash::Same),
                        c => (o, c),
                    }
                })
                .find(|c| c.1 != Clash::No)
            {
                Some((_, Clash::Same)) => {}
                Some((o, _)) => {
                    // A feature that one removed is one conflict however much
                    // the other did to it.
                    let whole = matches!(o, Edit::Remove(_)) || matches!(e, Edit::Remove(_));
                    if let Some(id) = touched(&e).filter(|_| whole)
                        && !told.insert(id)
                    {
                        continue;
                    }
                    let c = Conflict {
                        ours: says(&out.base, ours, o),
                        theirs: says(&out.base, theirs, &e),
                    };
                    out.conflicts.push((c, out.theirs.len()));
                    out.theirs.push((e, false));
                }
                None => out.theirs.push((e, true)),
            }
        }
        out
    }

    /// What is to be decided.
    pub fn conflicts(&self) -> impl Iterator<Item = &Conflict> {
        self.conflicts.iter().map(|c| &c.0)
    }

    /// Settles a conflict by its number: theirs or ours.
    pub fn take(&mut self, conflict: usize, theirs: bool) {
        if let Some((_, i)) = self.conflicts.get(conflict) {
            self.theirs[*i].1 = theirs;
        }
    }

    /// The part with the changes of both. It may still not be one that can be
    /// made, if one rests on something that the other removed: the next
    /// [`rebuild`](History::rebuild) says so.
    pub fn design(&self) -> Result<(T, Params), CadError> {
        let doc = self.doc()?;
        Ok((doc.design()?, doc.params()?))
    }

    /// Puts a step that ours had removed back where theirs has it, and what
    /// it rests on.
    fn bring_back(&self, doc: &mut Doc, id: u64) -> bool {
        if doc.step(id).is_some() {
            return true;
        }
        let Some(s) = self.theirs_doc.step(id) else {
            return false;
        };
        for n in (doc.kind.needs)(id, &s.body) {
            self.bring_back(doc, n);
        }
        let all = self.theirs_doc.alive();
        let after = all.take_while(|t| t.id != id).last().map(|t| t.id);
        doc.apply(&Edit::Add {
            id,
            after,
            body: s.body.clone(),
        })
    }

    fn doc(&self) -> Result<Doc, CadError> {
        let mut doc = self.base.clone();
        for e in &self.ours {
            doc.apply(e);
        }
        for (e, _) in self.theirs.iter().filter(|e| e.1) {
            let back = touched(e).filter(|id| {
                let gone = doc.step(*id).is_none();
                gone && !matches!(e, Edit::Add { .. } | Edit::Remove(_))
            });
            for n in leans(&self.base, &self.theirs_doc, e) {
                self.bring_back(&mut doc, n);
            }
            let done = match back {
                // Ours had removed it.
                Some(id) => self.bring_back(&mut doc, id),
                None => doc.apply(e),
            };
            if !done {
                let d = says(&self.base, &self.theirs_doc, e);
                return fail(format!(
                    "the other's change of {} {} does not fit",
                    d.what, d.place
                ));
            }
        }
        Ok(doc)
    }
}

#[derive(PartialEq)]
enum Clash {
    No,
    Same,
    Yes,
}

fn touched(e: &Edit) -> Option<u64> {
    match e {
        Edit::Add { id, .. } | Edit::Remove(id) | Edit::Move { id, .. } | Edit::Set { id, .. } => {
            Some(*id)
        }
        Edit::Param { .. } | Edit::Setting { .. } => None,
    }
}

fn clash(a: &Edit, b: &Edit) -> Clash {
    let equal = |same: bool| if same { Clash::Same } else { Clash::Yes };
    match (a, b) {
        (Edit::Setting { name: a, value: v }, Edit::Setting { name: b, value: w }) if a == b => {
            equal(same(v, w))
        }
        (Edit::Param { name: a, value: v }, Edit::Param { name: b, value: w }) if a == b => {
            equal(same(v, w))
        }
        _ if touched(a).is_none() || touched(a) != touched(b) => Clash::No,
        (Edit::Remove(_), Edit::Remove(_)) => Clash::Same,
        (Edit::Remove(_), _) | (_, Edit::Remove(_)) => Clash::Yes,
        (Edit::Add { body: a, .. }, Edit::Add { body: b, .. }) => equal(same(a, b)),
        (Edit::Move { after: a, .. }, Edit::Move { after: b, .. }) => equal(a == b),
        (
            Edit::Set {
                path: p, value: v, ..
            },
            Edit::Set {
                path: q, value: w, ..
            },
        ) => {
            if p == q {
                equal(same(v, w))
            } else if p.starts_with(q) || q.starts_with(p) {
                Clash::Yes
            } else {
                Clash::No
            }
        }
        _ => Clash::No,
    }
}

/// A version in [`Versions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VersionId(usize);

#[derive(Debug, Clone)]
struct Version {
    /// What it was made from: two, if it is a merge.
    parents: Vec<VersionId>,
    by: String,
    note: String,
    doc: Doc,
}

/// Every version that was saved of a part, or of an [`Assembly`] or a
/// [`Sheet`], on one branch or several.
///
/// [`Assembly`]: super::Assembly
/// [`Sheet`]: super::Sheet
///
/// ```
/// use threers::cad::{Feature, Frame, History, Sketch, Versions};
/// use threers::Params;
///
/// let mut s = Sketch::new();
/// s.polygon(&[[0.0, 0.0], [3.0, 0.0], [3.0, 2.0], [0.0, 2.0]]);
/// let mut part = History::new(1e-3);
/// let outline = part.add("outline", Feature::sketch(s, Frame::XY));
/// let block = part.add("block", Feature::extrude(outline, "height"));
/// let mut params = Params::new();
/// params.set("height", 1.0)?;
///
/// let mut all = Versions::new(&part, &params, "Ann", "the block")?;
/// let first = all.head("main").unwrap();
/// all.branch("light", first)?;
///
/// // One makes it higher, and the other thinner at the top.
/// let (part, mut params) = all.open(first)?;
/// params.set("height", 2.0)?;
/// all.save("main", first, &part, &params, "Ann", "higher")?;
/// let (mut part, params) = all.open(first)?;
/// if let Some(Feature::Extrude { draft, .. }) = part.edit(block) {
///     *draft = 0.1.into();
/// }
/// let light = all.save("light", first, &part, &params, "Ben", "tapered")?;
///
/// // Both, as nothing was changed by both.
/// let merge = all.merge("main", light)?;
/// assert_eq!(merge.conflicts().count(), 0);
/// let both = all.save_merge("main", &merge, "Ann", "with the taper")?;
/// let (mut part, mut params) = all.open(both)?;
/// params.update(0.0)?;
/// assert_eq!(part.rebuild(&params)?.body.faces().len(), 6);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct Versions<T = History> {
    all: Vec<Version>,
    branches: BTreeMap<String, VersionId>,
    /// How often one was opened: each time new features get their own ids.
    opened: u32,
    of: PhantomData<fn() -> T>,
}

impl<T: Design> Versions<T> {
    /// The first version, on a branch `main`.
    pub fn new(design: &T, params: &Params, by: &str, note: &str) -> Result<Versions<T>, CadError> {
        let first = Version {
            parents: Vec::new(),
            by: by.into(),
            note: note.into(),
            doc: Doc::of(design, params)?,
        };
        Ok(Versions {
            all: vec![first],
            branches: BTreeMap::from([("main".into(), VersionId(0))]),
            opened: 0,
            of: PhantomData,
        })
    }

    fn get(&self, id: VersionId) -> Result<&Version, CadError> {
        let none = || CadError(format!("there is no version {}", id.0));
        self.all.get(id.0).ok_or_else(none)
    }

    /// Every version, the oldest first.
    pub fn versions(&self) -> impl Iterator<Item = VersionId> {
        (0..self.all.len()).map(VersionId)
    }

    /// Who saved a version, and what they said of it.
    pub fn note(&self, id: VersionId) -> Option<(&str, &str)> {
        let v = self.all.get(id.0)?;
        Some((&v.by, &v.note))
    }

    /// What a version was made from: none for the first, two for a merge.
    pub fn parents(&self, id: VersionId) -> &[VersionId] {
        self.all.get(id.0).map_or(&[], |v| &v.parents)
    }

    pub fn branches(&self) -> impl Iterator<Item = (&str, VersionId)> {
        self.branches.iter().map(|(n, v)| (n.as_str(), *v))
    }

    /// The last version on a branch.
    pub fn head(&self, branch: &str) -> Option<VersionId> {
        self.branches.get(branch).copied()
    }

    /// Starts a branch at a version.
    pub fn branch(&mut self, name: &str, from: VersionId) -> Result<(), CadError> {
        self.get(from)?;
        if self.branches.contains_key(name) {
            return fail(format!("there is a branch {name} already"));
        }
        self.branches.insert(name.into(), from);
        Ok(())
    }

    /// A version to work on. The parameters are to be updated before the
    /// first rebuild.
    pub fn open(&mut self, id: VersionId) -> Result<(T, Params), CadError> {
        let doc = &self.get(id)?.doc;
        let mut out: T = doc.design()?;
        let params = doc.params()?;
        if self.opened >= PEOPLE {
            return fail("it was opened too often");
        }
        let site = PEOPLE + self.opened;
        out.made_by(site, doc.next(site));
        self.opened += 1;
        Ok((out, params))
    }

    /// Puts a version on a branch. `from` is the one that was opened: if
    /// another was saved there since, this is an error, and this one belongs
    /// on a branch of its own, to be merged.
    pub fn save(
        &mut self,
        branch: &str,
        from: VersionId,
        design: &T,
        params: &Params,
        by: &str,
        note: &str,
    ) -> Result<VersionId, CadError> {
        let doc = Doc::of(design, params)?;
        self.put(branch, vec![from], doc, by, note)
    }

    fn put(
        &mut self,
        branch: &str,
        parents: Vec<VersionId>,
        doc: Doc,
        by: &str,
        note: &str,
    ) -> Result<VersionId, CadError> {
        match self.head(branch) {
            None => return fail(format!("there is no branch {branch}")),
            Some(h) if Some(&h) != parents.first() => {
                return fail(format!("{branch} has had another version since"));
            }
            Some(_) => {}
        }
        let id = VersionId(self.all.len());
        self.all.push(Version {
            parents,
            by: by.into(),
            note: note.into(),
            doc,
        });
        self.branches.insert(branch.into(), id);
        Ok(id)
    }

    /// What became different from one version to another.
    pub fn compare(&self, from: VersionId, to: VersionId) -> Result<Vec<Difference>, CadError> {
        let (a, b) = (&self.get(from)?.doc, &self.get(to)?.doc);
        Ok(a.edits(b).iter().map(|e| says(a, b, e)).collect())
    }

    fn ancestors(&self, of: VersionId) -> BTreeSet<VersionId> {
        let mut out = BTreeSet::new();
        let mut todo = vec![of];
        while let Some(v) = todo.pop() {
            if out.insert(v) {
                todo.extend(self.parents(v));
            }
        }
        out
    }

    /// Brings what was changed up to a version into a branch, since the last
    /// version that both come from. Nothing is saved yet.
    pub fn merge(&self, into: &str, other: VersionId) -> Result<Merge<T>, CadError> {
        let Some(head) = self.head(into) else {
            return fail(format!("there is no branch {into}"));
        };
        let theirs = self.get(other)?;
        let (a, b) = (self.ancestors(head), self.ancestors(other));
        // A later one is never an ancestor of an earlier one.
        let Some(base) = a.intersection(&b).last() else {
            return fail("they come from no common version");
        };
        let base = self.get(*base)?.doc.clone();
        let ours = &self.get(head)?.doc;
        Ok(Merge::new(base, ours, &theirs.doc, [head, other]))
    }

    /// Saves a merge, with its conflicts as they were settled, on the branch
    /// it was made for.
    pub fn save_merge(
        &mut self,
        branch: &str,
        merge: &Merge<T>,
        by: &str,
        note: &str,
    ) -> Result<VersionId, CadError> {
        for p in merge.parents {
            self.get(p)?;
        }
        self.put(branch, merge.parents.to_vec(), merge.doc()?, by, note)
    }

    /// All of it as JSON.
    pub fn to_json(&self) -> String {
        let all = self.all.iter().map(|v| {
            let parents = v.parents.iter().map(|p| from_whole(p.0 as u64));
            object([
                ("parents", Value::Array(parents.collect())),
                ("by", Value::string(&v.by)),
                ("note", Value::string(&v.note)),
                (v.doc.kind.what, doc_to_json(&v.doc)),
            ])
        });
        let heads = self.branches.iter();
        let heads = heads.map(|(n, v)| (n.clone(), from_whole(v.0 as u64)));
        object([
            ("version", Value::Number(1.0)),
            ("opened", from_whole(self.opened.into())),
            ("branches", Value::Object(heads.collect())),
            ("versions", Value::Array(all.collect())),
        ])
        .to_json()
    }

    /// Reads what [`to_json`](Self::to_json) writes.
    pub fn from_json(src: &str) -> Result<Versions<T>, CadError> {
        read_versions(src).map_err(CadError)
    }
}

fn read_versions<T: Design>(src: &str) -> Read<Versions<T>> {
    let v = json::parse(src)?;
    first_version(&v)?;
    let list = get(&v, "versions")?
        .as_array()
        .ok_or("no list of versions")?;
    let mut all: Vec<Version> = Vec::new();
    for v in list {
        let parents = get(v, "parents")?.as_array().ok_or("no list of parents")?;
        let before = |p: &Value| -> Read<VersionId> {
            let p = whole(p)?;
            if p >= all.len() as u64 {
                return Err(format!("version {} comes from a later one", all.len()));
            }
            Ok(VersionId(p as usize))
        };
        let parents = parents.iter().map(before).collect::<Read<_>>()?;
        all.push(Version {
            parents,
            by: text(get(v, "by")?)?,
            note: text(get(v, "note")?)?,
            doc: read_doc(get(v, T::kind().what)?, T::kind())?,
        });
    }
    let mut branches = BTreeMap::new();
    for (name, v) in get(&v, "branches")?.as_object().ok_or("no branches")? {
        let id = whole(v)?;
        if id >= all.len() as u64 {
            return Err(format!("the branch {name} has no version"));
        }
        branches.insert(name.clone(), VersionId(id as usize));
    }
    Ok(Versions {
        all,
        branches,
        opened: whole(get(&v, "opened")?)?.min(PEOPLE.into()) as u32,
        of: PhantomData,
    })
}

fn first_version(v: &Value) -> Read<()> {
    match whole(get(v, "version")?)? {
        1 => Ok(()),
        n => Err(format!("version {n} is not one that is read here")),
    }
}

fn doc_to_json(d: &Doc) -> Value {
    let steps = d.steps.iter().map(|s| {
        object([
            ("id", from_whole(s.id)),
            (
                "gone",
                if s.gone {
                    Value::Bool(true)
                } else {
                    Value::Null
                },
            ),
            ("step", s.body.clone()),
        ])
    });
    object([
        ("of", Value::string(d.kind.what)),
        ("set", Value::Object(d.set.clone().into_iter().collect())),
        ("steps", Value::Array(steps.collect())),
        ("params", Value::Array(d.params.values().cloned().collect())),
    ])
}

fn read_doc(v: &Value, kind: &'static Kind) -> Read<Doc> {
    let of = text(get(v, "of")?)?;
    if of != kind.what {
        return Err(format!("this is of a {of}, not of a {}", kind.what));
    }
    let set = get(v, "set")?.as_object().ok_or("no settings")?;
    for (n, v) in set {
        (kind.setting)(n, v)?;
    }
    let set = set.iter().map(|(n, v)| (n.clone(), v.clone())).collect();
    let mut ids = HashSet::new();
    let mut steps = Vec::new();
    for s in get(v, "steps")?.as_array().ok_or("no list of steps")? {
        let (id, body) = (whole(get(s, "id")?)?, get(s, "step")?);
        if !ids.insert(id) {
            return Err(format!("the id {id} is there twice"));
        }
        (kind.check)(id, body)?;
        steps.push(Step {
            id,
            gone: s.get("gone").map_or(Ok(false), read_bool)?,
            body: body.clone(),
        });
    }
    let list = get(v, "params")?.as_array().ok_or("no list of params")?;
    let params: BTreeMap<String, Value> = list
        .iter()
        .map(|p| Ok((text(get(p, "name")?)?, p.clone())))
        .collect::<Read<_>>()?;
    read_params(&params)?;
    if !kind.ordered {
        steps.sort_by_key(|s: &Step| (kind.rank)(s.id));
    }
    let out = Doc {
        kind,
        set,
        steps,
        params,
    };
    let loose = out.alive().find(|s| !out.holds(s.id, &s.body));
    if let Some(s) = loose {
        let name = out.name(s.id);
        return Err(format!("{name} is on something that is not there"));
    }
    Ok(out)
}

/// Something that one of several did to a [`Shared`] part, to be sent to the
/// others.
#[derive(Debug, Clone)]
pub struct Change {
    site: u32,
    /// Its number among that one's own.
    nth: u64,
    /// Above that of every change that was known when it was made.
    stamp: u64,
    edit: Edit,
}

impl Change {
    fn key(&self) -> (u64, u32, u64) {
        (self.stamp, self.site, self.nth)
    }

    /// Whose it is, and its number among theirs.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn own(&self) -> (u32, u64) {
        (self.site, self.nth)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn read(v: &Value) -> Result<Change, CadError> {
        read_change(v).map_err(CadError)
    }

    /// Who did it, by their number.
    pub fn by(&self) -> u32 {
        self.site
    }

    pub fn to_json(&self) -> String {
        self.value().to_json()
    }

    /// Reads what [`to_json`](Self::to_json) writes.
    pub fn from_json(src: &str) -> Result<Change, CadError> {
        let v = json::parse(src).map_err(|e| CadError(e.into()))?;
        read_change(&v).map_err(CadError)
    }

    pub(super) fn value(&self) -> Value {
        let after = |a: &Option<u64>| a.map_or(Value::Null, from_whole);
        let edit = match &self.edit {
            Edit::Setting { name, value } => {
                let p = [("name", Value::string(name)), ("value", value.clone())];
                ("setting", object(p))
            }
            Edit::Param { name, value } => {
                let p = [("name", Value::string(name)), ("value", value.clone())];
                ("param", object(p))
            }
            Edit::Add { id, after: a, body } => (
                "add",
                object([
                    ("id", from_whole(*id)),
                    ("after", after(a)),
                    ("step", body.clone()),
                ]),
            ),
            Edit::Remove(id) => ("remove", from_whole(*id)),
            Edit::Move { id, after: a } => (
                "move",
                object([("id", from_whole(*id)), ("after", after(a))]),
            ),
            Edit::Set { id, path, value } => {
                let path = path.iter().map(|p| match p {
                    Way::Member(k) => Value::string(k),
                    Way::At(i) => from_whole(*i as u64),
                });
                (
                    "set",
                    object([
                        ("id", from_whole(*id)),
                        ("path", Value::Array(path.collect())),
                        ("value", value.clone()),
                    ]),
                )
            }
        };
        object([
            ("by", from_whole(self.site.into())),
            ("nth", from_whole(self.nth)),
            ("stamp", from_whole(self.stamp)),
            ("edit", object([edit])),
        ])
    }
}

fn read_change(v: &Value) -> Read<Change> {
    let site = whole(get(v, "by")?)?;
    if site >= u64::from(PEOPLE) {
        return Err(format!("{site} is nobody's number"));
    }
    let (name, e) = kind(get(v, "edit")?)?;
    let id = || whole(get(e, "id")?);
    let after = || e.get("after").map(whole).transpose();
    let value = |k: &str| e.get(k).cloned().unwrap_or(Value::Null);
    let edit = match name {
        "setting" => Edit::Setting {
            name: text(get(e, "name")?)?,
            value: value("value"),
        },
        "param" => Edit::Param {
            name: text(get(e, "name")?)?,
            value: value("value"),
        },
        "add" => Edit::Add {
            id: id()?,
            after: after()?,
            body: value("step"),
        },
        "remove" => Edit::Remove(whole(e)?),
        "move" => Edit::Move {
            id: id()?,
            after: after()?,
        },
        "set" => {
            let path = get(e, "path")?.as_array().ok_or("no path")?;
            let path = path.iter().map(|p| match p {
                Value::String(k) => Ok(Way::Member(k.clone())),
                p => Ok(Way::At(whole(p)? as usize)),
            });
            Edit::Set {
                id: id()?,
                path: path.collect::<Read<_>>()?,
                value: value("value"),
            }
        }
        other => return Err(format!("{other} is no change that is known here")),
    };
    Ok(Change {
        site: site as u32,
        nth: whole(get(v, "nth")?)?,
        stamp: whole(get(v, "stamp")?)?,
        edit,
    })
}

/// How many of each one's changes somebody has, from
/// [`Shared::seen`] to [`Shared::since`].
pub type Seen = BTreeMap<u32, u64>;

/// A part that several people edit at once, each on their own machine; or an
/// [`Assembly`](super::Assembly), or a [`Sheet`](super::Sheet).
///
/// Each edits [`design`](Self::design) and [`params`](Self::params) as they
/// like, sends out what [`changes`](Self::changes) gives, and passes what
/// comes in to [`receive`](Self::receive). Whoever has the same changes has
/// the same part, in whatever order and however often those came. How they get
/// from one to another is up to the program; [`Meeting`](super::Meeting) does
/// it over a network.
///
/// Of two changes to the same dimension at the same time one is kept, the same
/// one everywhere; changes to different ones are both kept. A feature that
/// somebody removed stays removed whatever others do to it meanwhile, and so
/// does what they put on it: a mate on a part, say.
///
/// A part that somebody adds to an assembly is there for the others without
/// its solid, until each gives it one with
/// [`set_part`](super::Assembly::set_part).
///
/// ```
/// use threers::cad::{Feature, Frame, History, Shared, Sketch};
/// use threers::Params;
///
/// let mut s = Sketch::new();
/// s.polygon(&[[0.0, 0.0], [3.0, 0.0], [3.0, 2.0], [0.0, 2.0]]);
/// let mut part = History::new(1e-3);
/// let outline = part.add("outline", Feature::sketch(s, Frame::XY));
/// let block = part.add("block", Feature::extrude(outline, 1.0));
///
/// let mut ann = Shared::new(1, &part, &Params::new())?;
/// let mut ben = Shared::<History>::join(2, &ann.to_json())?;
///
/// if let Some(Feature::Extrude { to, .. }) = ann.design.edit(block) {
///     *to = 2.0.into();
/// }
/// if let Some(Feature::Extrude { draft, .. }) = ben.design.edit(block) {
///     *draft = 0.1.into();
/// }
/// let (from_ann, from_ben) = (ann.changes()?, ben.changes()?);
/// ann.receive(&from_ben)?;
/// ben.receive(&from_ann)?;
/// for s in [&ann, &ben] {
///     let Some(Feature::Extrude { to, draft, .. }) = s.design.feature(block) else { panic!() };
///     assert_eq!((to, draft), (&2.0.into(), &0.1.into()));
/// }
/// # Ok::<(), threers::cad::CadError>(())
/// ```
#[derive(Debug, Clone)]
pub struct Shared<T = History> {
    /// To be edited.
    pub design: T,
    /// To be edited, and updated before a rebuild.
    pub params: Params,
    site: u32,
    start: Doc,
    /// All changes in the order in which they are done, the same everywhere.
    log: Vec<Change>,
    known: HashSet<(u32, u64)>,
    /// What they make of the start.
    now: Doc,
    sent: u64,
}

impl<T: Design> Shared<T> {
    /// Starts to share a part. Each who takes part has a number of their own,
    /// below 2²⁰, that nobody had before.
    pub fn new(site: u32, design: &T, params: &Params) -> Result<Shared<T>, CadError> {
        Shared::start(site, Doc::of(design, params)?, Vec::new())
    }

    /// Joins with what [`to_json`](Self::to_json) of another gave.
    pub fn join(site: u32, src: &str) -> Result<Shared<T>, CadError> {
        let read = || -> Read<(Doc, Vec<Change>)> {
            let v = json::parse(src)?;
            first_version(&v)?;
            let log = get(&v, "changes")?.as_array().ok_or("no list of changes")?;
            let log = log.iter().map(read_change).collect::<Read<_>>()?;
            Ok((read_doc(get(&v, "start")?, T::kind())?, log))
        };
        let (start, log) = read().map_err(CadError)?;
        if log.iter().any(|c| c.site == site) {
            return fail(format!("somebody has the number {site} already"));
        }
        Shared::start(site, start, log)
    }

    fn start(site: u32, start: Doc, log: Vec<Change>) -> Result<Shared<T>, CadError> {
        if site == 0 || site >= PEOPLE {
            return fail("numbers are from 1 to below 1048576");
        }
        let mut design: T = start.design()?;
        design.made_by(site, start.next(site));
        let mut out = Shared {
            design,
            params: start.params()?,
            site,
            now: start.clone(),
            start,
            log: Vec::new(),
            known: HashSet::new(),
            sent: 0,
        };
        out.receive(&log)?;
        Ok(out)
    }

    /// The start and every change since, for somebody who joins.
    pub fn to_json(&self) -> String {
        object([
            ("version", Value::Number(1.0)),
            ("start", doc_to_json(&self.start)),
            (
                "changes",
                Value::Array(self.log.iter().map(Change::value).collect()),
            ),
        ])
        .to_json()
    }

    /// Takes note of what was edited here.
    fn note(&mut self) -> Result<(), CadError> {
        let doc = Doc::of(&self.design, &self.params)?;
        let mut stamp = self.log.last().map_or(0, |c| c.stamp);
        let mut nth = self.log.iter().filter(|c| c.site == self.site).count() as u64;
        for edit in self.now.edits(&doc) {
            if !self.now.apply(&edit) {
                let d = says(&self.now, &doc, &edit);
                return fail(format!("{} {} cannot be shared as it is", d.what, d.place));
            }
            stamp += 1;
            self.known.insert((self.site, nth));
            self.log.push(Change {
                site: self.site,
                nth,
                stamp,
                edit,
            });
            nth += 1;
        }
        Ok(())
    }

    /// What was edited here since this was last asked, for all others.
    pub fn changes(&mut self) -> Result<Vec<Change>, CadError> {
        self.note()?;
        let own = self.log.iter().filter(|c| c.site == self.site);
        let new: Vec<Change> = own.filter(|c| c.nth >= self.sent).cloned().collect();
        self.sent += new.len() as u64;
        Ok(new)
    }

    /// Does what others did, and returns how many of the changes were new.
    /// What was edited here and not yet sent is kept. If the parameters are
    /// others now they are to be updated before the next rebuild, which makes
    /// again only what is to be made again.
    pub fn receive(&mut self, changes: &[Change]) -> Result<usize, CadError> {
        self.note()?;
        let last = self.log.last().map(Change::key);
        let mut first = None;
        let before = self.log.len();
        for c in changes {
            if c.site >= PEOPLE || !self.known.insert((c.site, c.nth)) {
                continue;
            }
            first = Some(first.map_or(c.key(), |f: (u64, u32, u64)| f.min(c.key())));
            self.log.push(c.clone());
        }
        let Some(first) = first else {
            return Ok(0);
        };
        self.log.sort_by_key(Change::key);
        // From the start again, unless all are later than what there was.
        // One that cannot be done does nothing, here as everywhere.
        let from = if last.is_none_or(|l| first > l) {
            before
        } else {
            self.now = self.start.clone();
            0
        };
        for c in &self.log[from..] {
            self.now.apply(&c.edit);
        }
        self.now.write(&mut self.design)?;
        let own = params_of(&self.params).map_err(CadError)?;
        let equal = own.len() == self.now.params.len()
            && own
                .iter()
                .zip(&self.now.params)
                .all(|(a, b)| a.0 == b.0 && same(a.1, b.1));
        if !equal {
            self.params = self.now.params()?;
        }
        Ok(self.log.len() - before)
    }

    /// Of whose changes there are how many here, without a gap.
    pub fn seen(&self) -> Seen {
        let mut out = Seen::new();
        for &(site, _) in &self.known {
            out.entry(site).or_insert(0);
        }
        for (site, n) in &mut out {
            while self.known.contains(&(*site, *n)) {
                *n += 1;
            }
        }
        out
    }

    /// What somebody lacks who has `seen`: for one who was away.
    pub fn since(&self, seen: &Seen) -> Vec<Change> {
        let lacks = |c: &&Change| c.nth >= seen.get(&c.site).copied().unwrap_or(0);
        self.log.iter().filter(lacks).cloned().collect()
    }
}
