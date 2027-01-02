//! How fields are evaluated: each node once, only where it is needed.
//!
//! A field is a tree of [`Arc`]s, and a node tree that feeds one node's
//! output into several inputs shares the node below each of them — `n × n`,
//! or a noise read by both a selection and an offset. Evaluated naively, a
//! node read four times runs four times. Here an evaluation keeps a *scope*
//! for its context: before anything runs it counts how often each node will
//! be asked for, keeps the values of nodes asked for more than once, and
//! hands the last asker the values themselves rather than a copy.
//!
//! A node is known by what it is, not where it lives: its kind, its settings
//! and the addresses of its inputs. Cloning a field copies the outer node and
//! shares its inputs, so two clones of one node are the same node. An
//! address in a key always belongs to an `Arc` of a root being evaluated,
//! alive for the whole scope, so no other field can reuse it meanwhile.
//!
//! Switch and Index Switch evaluate only the branches some element takes;
//! when the branches depend on nothing but their own element (`pointwise`)
//! each runs on just the elements that take it, through a `Subset` of the
//! context. A subset's scope reads values its parent scope already has.
//!
//! Code that evaluates several fields on one context — a selection and an
//! offset — shares one scope with [`scope`] or [`Field::evaluate_many`].

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::field::{Field, FieldContext};
use super::functions::Function;
use super::geometry::{Column, Value};
use crate::math::Vector3;

/// A node's identity within one scope.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    /// A tag for the kind, then its settings and its inputs' addresses.
    Node([u64; 7]),
    /// The same, for nodes with lists among their settings.
    Long(Vec<u64>),
    Attribute(String),
}

fn ptr<T: ?Sized>(a: &Arc<T>) -> u64 {
    Arc::as_ptr(a) as *const () as usize as u64
}

fn bits(x: f32) -> u64 {
    x.to_bits() as u64
}

fn key(f: &Field) -> Option<Key> {
    // Each tag has one length, so the zero padding is unambiguous.
    let k = |w: &[u64]| {
        let mut a = [0; 7];
        a[..w.len()].copy_from_slice(w);
        Some(Key::Node(a))
    };
    match f {
        Field::Position => k(&[1]),
        Field::Normal => k(&[2]),
        Field::Index => k(&[3]),
        Field::Id => k(&[4]),
        Field::Attribute(name) => Some(Key::Attribute(name.clone())),
        Field::Unary(op, a) => k(&[6, *op as u64, ptr(a)]),
        Field::Binary(op, a, b) => k(&[7, *op as u64, ptr(a), ptr(b)]),
        Field::Compare(op, a, b) => k(&[8, *op as u64, ptr(a), ptr(b)]),
        Field::Switch(c, a, b) => k(&[9, ptr(c), ptr(a), ptr(b)]),
        Field::Mix(t, a, b) => k(&[10, ptr(t), ptr(a), ptr(b)]),
        Field::MapRange(v, a, b, c, d) => k(&[11, ptr(v), bits(*a), bits(*b), bits(*c), bits(*d)]),
        Field::Combine(x, y, z) => k(&[12, ptr(x), ptr(y), ptr(z)]),
        Field::Separate(v, axis) => k(&[13, ptr(v), *axis as u64]),
        Field::Random {
            kind,
            min,
            max,
            seed,
        } => k(&[14, *kind as u64, bits(*min), bits(*max), *seed as u64]),
        Field::Noise(p, scale) => k(&[15, ptr(p), bits(*scale)]),
        Field::AlignToVector(v) => k(&[16, ptr(v)]),
        Field::Texture {
            kind,
            vector,
            scale,
            param,
            output,
        } => k(&[
            17,
            *kind as u64,
            ptr(vector),
            bits(*scale),
            bits(*param),
            *output as u64,
        ]),
        Field::ColorRamp(f, stops) => {
            let mut w = vec![18, ptr(f)];
            for (t, c) in stops {
                w.push(bits(*t));
                w.extend(c.iter().map(|x| bits(*x)));
            }
            Some(Key::Long(w))
        }
        Field::FloatCurve(f, points) => {
            let mut w = vec![19, ptr(f)];
            for (x, y) in points {
                w.extend([bits(*x), bits(*y)]);
            }
            Some(Key::Long(w))
        }
        Field::VectorRotate {
            mode,
            vector,
            center,
            axis,
            angle,
        } => k(&[
            20,
            *mode as u64,
            ptr(vector),
            ptr(center),
            ptr(axis),
            ptr(angle),
        ]),
        Field::Hash(v, seed) => k(&[21, ptr(v), *seed as u64]),
        Field::AtIndex { value, index } => k(&[22, ptr(value), ptr(index)]),
        Field::Function(f) => k(&[23, ptr(f)]),
        Field::Topology(t) => k(&[24, ptr(t)]),
        Field::Input(kind) => k(&[25, *kind as u64]),
        Field::Layers(list, output) => k(&[26, ptr(list), *output as u64]),
        _ => None,
    }
}

/// The inputs a node evaluates on its own context. Inputs it evaluates
/// elsewhere (another domain, another geometry) are left out: they get
/// scopes of their own.
fn children(f: &Field, visit: &mut dyn FnMut(&Field)) {
    match f {
        Field::Unary(_, a)
        | Field::Separate(a, _)
        | Field::MapRange(a, ..)
        | Field::Noise(a, _)
        | Field::AlignToVector(a)
        | Field::ColorRamp(a, _)
        | Field::FloatCurve(a, _)
        | Field::Hash(a, _)
        | Field::Texture { vector: a, .. } => visit(a),
        Field::Binary(_, a, b)
        | Field::Compare(_, a, b)
        | Field::AtIndex { value: a, index: b } => {
            visit(a);
            visit(b);
        }
        Field::Switch(a, b, c) | Field::Mix(a, b, c) | Field::Combine(a, b, c) => {
            visit(a);
            visit(b);
            visit(c);
        }
        Field::VectorRotate {
            vector,
            center,
            axis,
            angle,
            ..
        } => {
            for x in [vector, center, axis, angle] {
                visit(x);
            }
        }
        Field::Random { .. } => visit(&Field::Id),
        Field::Function(f) => function_inputs(f, visit),
        _ => {}
    }
}

fn function_inputs(f: &Function, visit: &mut dyn FnMut(&Field)) {
    let all: Vec<&Arc<Field>> = match f {
        Function::Noise {
            vector,
            scale,
            detail,
            roughness,
            lacunarity,
            offset,
            gain,
            distortion,
            ..
        } => {
            vec![
                vector, scale, detail, roughness, lacunarity, offset, gain, distortion,
            ]
        }
        Function::WhiteNoise { vector, .. } => vec![vector],
        Function::Voronoi {
            vector,
            scale,
            detail,
            roughness,
            lacunarity,
            smoothness,
            exponent,
            randomness,
            ..
        } => {
            vec![
                vector, scale, detail, roughness, lacunarity, smoothness, exponent, randomness,
            ]
        }
        Function::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            ..
        } => vec![value, from_min, from_max, to_min, to_max, steps],
        Function::Compare {
            a,
            b,
            c,
            angle,
            epsilon,
            ..
        } => vec![a, b, c, angle, epsilon],
        Function::Mix { factor, a, b, .. } => vec![factor, a, b],
        Function::CombineColor { a, b, c, .. } => vec![a, b, c],
        Function::SeparateColor { color, .. } => vec![color],
        Function::FloatToInt { value, .. } => vec![value],
        Function::Bool { a, b, .. } => vec![a, b],
        Function::IndexSwitch { index, items } => std::iter::once(index).chain(items).collect(),
        Function::Rotation { inputs, .. } => inputs.iter().collect(),
    };
    for x in all {
        visit(x);
    }
}

/// Whether a field's value at an element depends only on that element —
/// its position, normal, index, id and attributes — so it can be evaluated
/// on any subset of the elements.
pub(super) fn pointwise(f: &Field) -> bool {
    fn walk(f: &Field, seen: &mut HashSet<Key>) -> bool {
        let leaf = matches!(
            f,
            Field::Constant(_)
                | Field::Position
                | Field::Normal
                | Field::Index
                | Field::Id
                | Field::Attribute(_)
                | Field::Falloff { .. }
        );
        let inner = matches!(
            f,
            Field::Unary(..)
                | Field::Binary(..)
                | Field::Compare(..)
                | Field::Switch(..)
                | Field::Mix(..)
                | Field::MapRange(..)
                | Field::Combine(..)
                | Field::Separate(..)
                | Field::Random { .. }
                | Field::Noise(..)
                | Field::AlignToVector(_)
                | Field::Texture { .. }
                | Field::ColorRamp(..)
                | Field::FloatCurve(..)
                | Field::VectorRotate { .. }
                | Field::Hash(..)
                | Field::Function(_)
        );
        if leaf {
            return true;
        }
        if !inner {
            return false;
        }
        // A node met before was found pointwise, or the walk had stopped.
        if let Some(k) = key(f)
            && !seen.insert(k)
        {
            return true;
        }
        let mut ok = true;
        children(f, &mut |c| ok = ok && walk(c, seen));
        ok
    }
    walk(f, &mut HashSet::new())
}

/// One element nobody reads from.
struct Alone {
    size: usize,
}

impl FieldContext for Alone {
    fn size(&self) -> usize {
        self.size
    }
    fn position(&self) -> Vec<Vector3> {
        vec![Vector3::ZERO; self.size]
    }
    fn normal(&self) -> Vec<Vector3> {
        vec![Vector3::ZERO; self.size]
    }
    fn attribute(&self, _: &str) -> Option<Column> {
        None
    }
}

/// A field's value where it reads nothing of the element it is evaluated
/// on, and so is the same everywhere: arithmetic on constants, or another
/// geometry sampled at a constant place. `None` for one that varies.
pub(super) fn uniform(f: &Field) -> Option<Value> {
    fn walk(f: &Field, seen: &mut HashSet<Key>) -> bool {
        // A node met before was found uniform, or the walk had stopped.
        if let Some(k) = key(f)
            && !seen.insert(k)
        {
            return true;
        }
        match f {
            Field::Constant(_) => true,
            Field::Unary(..)
            | Field::Binary(..)
            | Field::Compare(..)
            | Field::Switch(..)
            | Field::Mix(..)
            | Field::MapRange(..)
            | Field::Combine(..)
            | Field::Separate(..)
            | Field::Noise(..)
            | Field::AlignToVector(_)
            | Field::Texture { .. }
            | Field::ColorRamp(..)
            | Field::FloatCurve(..)
            | Field::VectorRotate { .. }
            | Field::Hash(..)
            | Field::Function(_) => {
                let mut ok = true;
                children(f, &mut |c| ok = ok && walk(c, seen));
                ok
            }
            // `value` is evaluated on the geometry sampled.
            Field::SampleIndex { index: at, .. }
            | Field::SampleNearest { position: at, .. }
            | Field::Proximity { position: at, .. }
            | Field::SampleVolume { position: at, .. }
            | Field::Image { uv: at, .. } => walk(at, seen),
            Field::Raycast {
                position,
                direction,
                ..
            } => walk(position, seen) && walk(direction, seen),
            Field::SampleCurve { at, curve, .. } => walk(at, seen) && walk(curve, seen),
            _ => false,
        }
    }
    if let Field::Constant(v) = f {
        return Some(*v);
    }
    if !walk(f, &mut HashSet::new()) {
        return None;
    }
    evaluate(f, &Alone { size: 1 }).first().copied()
}

struct Entry {
    /// Askers still to come.
    remaining: usize,
    value: Option<Vec<Value>>,
}

struct Scope {
    /// The context's address and size: a context is alive (borrowed) for
    /// its whole scope, so no other context shares both meanwhile.
    ctx: usize,
    size: usize,
    entries: HashMap<Key, Entry>,
    /// A subset's parent scope (its place on the stack) and which of the
    /// parent's elements the subset holds.
    parent: Option<(usize, Arc<[usize]>)>,
}

thread_local! {
    static SCOPES: RefCell<Vec<Scope>> = const { RefCell::new(Vec::new()) };
}

fn address(ctx: &dyn FieldContext) -> usize {
    ctx as *const dyn FieldContext as *const () as usize
}

/// Pops its scope however the evaluation ends.
struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        SCOPES.with(|s| s.borrow_mut().pop());
    }
}

/// Below this many elements, recomputing a shared node costs less than
/// counting the nodes; the scope is still opened, so the evaluations inside
/// it do not each count again.
const COUNT_MIN: usize = 64;

thread_local! {
    /// Evaluating as it was before scopes: every node each time it is
    /// asked for, every branch of a switch.
    static REFERENCE: Cell<bool> = const { Cell::new(false) };
}

/// Turns the reference evaluator on or off for evaluations on this thread:
/// each node evaluated every time it is read and every branch of a switch,
/// as fields were before. For tests and benchmarks that check the evaluator
/// against it; results are the same either way.
#[doc(hidden)]
pub fn set_reference(on: bool) {
    REFERENCE.with(|r| r.set(on));
}

fn reference() -> bool {
    REFERENCE.with(|r| r.get())
}

fn open<R>(
    ctx: &dyn FieldContext,
    roots: &[&Field],
    parent: Option<(usize, Arc<[usize]>)>,
    run: impl FnOnce() -> R,
) -> R {
    fn count(f: &Field, counts: &mut HashMap<Key, usize>) {
        match key(f) {
            Some(k) => {
                let c = counts.entry(k).or_insert(0);
                *c += 1;
                // A node kept runs once, and so asks its inputs once.
                if *c == 1 {
                    children(f, &mut |x| count(x, counts));
                }
            }
            None => children(f, &mut |x| count(x, counts)),
        }
    }
    let mut entries = HashMap::new();
    if ctx.size() >= COUNT_MIN || parent.is_some() {
        let mut counts = HashMap::new();
        for r in roots {
            count(r, &mut counts);
        }
        entries = counts
            .into_iter()
            .filter(|(_, c)| *c > 1)
            .map(|(k, c)| {
                (
                    k,
                    Entry {
                        remaining: c,
                        value: None,
                    },
                )
            })
            .collect();
    }
    SCOPES.with(|s| {
        s.borrow_mut().push(Scope {
            ctx: address(ctx),
            size: ctx.size(),
            entries,
            parent,
        })
    });
    let _guard = Guard;
    run()
}

/// Runs `run` in a scope over `ctx` for the fields `roots`: nodes the roots
/// share are evaluated once between them, however `run` asks for them.
pub fn scope<R>(ctx: &dyn FieldContext, roots: &[&Field], run: impl FnOnce() -> R) -> R {
    open(ctx, roots, None, run)
}

enum Lookup {
    Hit(Vec<Value>),
    /// Not kept: evaluate it.
    Compute,
    /// Kept but not yet evaluated: evaluate it and keep the values.
    Keep(Key),
}

/// [`Field::evaluate`]: through the current scope when it is `ctx`'s, in a
/// new one when it is not.
pub(super) fn evaluate(f: &Field, ctx: &dyn FieldContext) -> Vec<Value> {
    if reference() {
        return f.compute(ctx);
    }
    let (id, n) = (address(ctx), ctx.size());
    let lookup = SCOPES.with(|s| {
        let mut s = s.borrow_mut();
        let top = match s.last() {
            Some(t) if t.ctx == id && t.size == n => s.len() - 1,
            _ => return None,
        };
        if s[top].entries.is_empty() && s[top].parent.is_none() {
            return Some(Lookup::Compute);
        }
        let Some(k) = key(f) else {
            return Some(Lookup::Compute);
        };
        if let Some(e) = s[top].entries.get_mut(&k) {
            e.remaining = e.remaining.saturating_sub(1);
            match &e.value {
                None => return Some(Lookup::Keep(k)),
                Some(v) if e.remaining > 0 => return Some(Lookup::Hit(v.clone())),
                // The last asker takes the values themselves.
                Some(_) => {
                    return Some(Lookup::Hit(
                        s[top]
                            .entries
                            .remove(&k)
                            .and_then(|e| e.value)
                            .unwrap_or_default(),
                    ))
                }
            }
        }
        if let Some((p, indices)) = s[top].parent.clone()
            && let Some(v) = s[p].entries.get(&k).and_then(|e| e.value.as_ref())
        {
            return Some(Lookup::Hit(indices.iter().map(|&i| v[i]).collect()));
        }
        Some(Lookup::Compute)
    });
    match lookup {
        None => open(ctx, &[f], None, || evaluate(f, ctx)),
        Some(Lookup::Hit(v)) => v,
        Some(Lookup::Compute) => f.compute(ctx),
        Some(Lookup::Keep(k)) => {
            let v = f.compute(ctx);
            SCOPES.with(|s| {
                let mut s = s.borrow_mut();
                if let Some(e) = s.last_mut().and_then(|t| t.entries.get_mut(&k))
                    && e.remaining > 0
                {
                    e.value = Some(v.clone());
                }
            });
            v
        }
    }
}

/// From this many elements, noise, textures and rotations spread over
/// threads…
#[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
const PARALLEL_HEAVY: usize = 4096;
/// …and arithmetic, which is mostly memory traffic, from this many.
#[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
const PARALLEL_LIGHT: usize = 1 << 16;

/// `f` of each of `n` elements, in order: spread over threads, with the
/// `parallel` feature and off wasm, when there are enough elements to pay
/// for it — `heavy` per-element work (noise, textures) sooner than light.
pub(super) fn map(n: usize, heavy: bool, f: impl Fn(usize) -> Value + Sync + Send) -> Vec<Value> {
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    if n >= if heavy {
        PARALLEL_HEAVY
    } else {
        PARALLEL_LIGHT
    } && !reference()
    {
        use rayon::prelude::*;
        return (0..n).into_par_iter().with_min_len(1024).map(f).collect();
    }
    let _ = heavy;
    (0..n).map(f).collect()
}

/// Some of a context's elements, as a context of their own.
pub(super) struct Subset<'a> {
    parent: &'a dyn FieldContext,
    indices: &'a [usize],
    leaves: &'a Leaves,
}

/// The parent's positions and normals, found once for all its subsets.
#[derive(Default)]
pub(super) struct Leaves {
    position: OnceCell<Vec<Vector3>>,
    normal: OnceCell<Vec<Vector3>>,
}

impl FieldContext for Subset<'_> {
    fn size(&self) -> usize {
        self.indices.len()
    }
    fn position(&self) -> Vec<Vector3> {
        let all = self.leaves.position.get_or_init(|| self.parent.position());
        self.indices.iter().map(|&i| all[i]).collect()
    }
    fn normal(&self) -> Vec<Vector3> {
        let all = self.leaves.normal.get_or_init(|| self.parent.normal());
        self.indices.iter().map(|&i| all[i]).collect()
    }
    fn attribute(&self, name: &str) -> Option<Column> {
        self.parent.attribute(name).map(|c| c.gather(self.indices))
    }
    fn index(&self) -> Option<Vec<i32>> {
        let parent = self.parent.index();
        Some(
            self.indices
                .iter()
                .map(|&i| parent.as_ref().map_or(i as i32, |p| p[i]))
                .collect(),
        )
    }
}

/// Below this many elements, splitting a Switch's branches by element costs
/// more than evaluating both.
const SPLIT_MIN: usize = 256;

/// Switch and Index Switch: element `i` takes `branches[pick[i]]`, or
/// `fallback` past the end. Branches no element takes are not evaluated;
/// pointwise branches are evaluated only on the elements that take them.
pub(super) fn select(
    ctx: &dyn FieldContext,
    pick: &[usize],
    branches: &[&Field],
    fallback: &dyn Fn(Option<Value>) -> Value,
) -> Vec<Value> {
    let n = pick.len();
    if reference() {
        let all: Vec<Vec<Value>> = branches.iter().map(|b| b.evaluate(ctx)).collect();
        let z = fallback(all.first().and_then(|v| v.first()).copied());
        return (0..n)
            .map(|i| all.get(pick[i]).map_or(z, |v| v[i]))
            .collect();
    }
    if n == 0 {
        return Vec::new();
    }
    let first = pick[0];
    if pick.iter().all(|&k| k == first) {
        return match branches.get(first) {
            Some(b) => b.evaluate(ctx),
            None => {
                let z = fallback(branches.first().map(|b| one_value(ctx, b)));
                vec![z; n]
            }
        };
    }
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); branches.len()];
    let mut outside = false;
    for (i, &k) in pick.iter().enumerate() {
        match groups.get_mut(k) {
            Some(g) => g.push(i),
            None => outside = true,
        }
    }
    let used: Vec<usize> = (0..branches.len())
        .filter(|&k| !groups[k].is_empty())
        .collect();
    let split = n >= SPLIT_MIN && used.iter().all(|&k| pointwise(branches[k]));
    let mut out: Vec<Value> = Vec::new();
    let mut first_of: Option<Value> = None;
    if split {
        let leaves = Leaves::default();
        let parent = SCOPES.with(|s| {
            let s = s.borrow();
            match s.last() {
                Some(t) if t.ctx == address(ctx) && t.size == n => Some(s.len() - 1),
                _ => None,
            }
        });
        for &k in &used {
            let indices: Arc<[usize]> = groups[k].clone().into();
            let sub = Subset {
                parent: ctx,
                indices: &indices,
                leaves: &leaves,
            };
            let values = open(
                &sub,
                &[branches[k]],
                parent.map(|p| (p, indices.clone())),
                || branches[k].evaluate(&sub),
            );
            if out.is_empty() {
                out = vec![values[0]; n];
            }
            if k == 0 {
                first_of = Some(values[0]);
            }
            for (j, &i) in indices.iter().enumerate() {
                out[i] = values[j];
            }
        }
    } else {
        for &k in &used {
            let values = branches[k].evaluate(ctx);
            if out.is_empty() {
                out = vec![values[0]; n];
            }
            if k == 0 {
                first_of = Some(values[0]);
            }
            for &i in &groups[k] {
                out[i] = values[i];
            }
        }
    }
    if outside {
        let first_of = first_of.or_else(|| branches.first().map(|b| one_value(ctx, b)));
        let z = fallback(first_of);
        for (i, &k) in pick.iter().enumerate() {
            if k >= branches.len() {
                if out.is_empty() {
                    out = vec![z; n];
                }
                out[i] = z;
            }
        }
    }
    out
}

/// `f`'s value at the first element: alone when it is pointwise, else with
/// the rest.
fn one_value(ctx: &dyn FieldContext, f: &Field) -> Value {
    if pointwise(f) {
        let leaves = Leaves::default();
        let sub = Subset {
            parent: ctx,
            indices: &[0],
            leaves: &leaves,
        };
        f.evaluate(&sub)[0]
    } else {
        f.evaluate(ctx)[0]
    }
}

impl Field {
    /// Several fields on one context, sharing the nodes they have in
    /// common: each is evaluated once between them.
    pub fn evaluate_many(fields: &[&Field], ctx: &dyn FieldContext) -> Vec<Vec<Value>> {
        scope(ctx, fields, || {
            fields.iter().map(|f| f.evaluate(ctx)).collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry_nodes::field::MeshContext;
    use crate::geometry_nodes::functions::Function;
    use crate::geometry_nodes::sample::AccumulateMode;
    use crate::geometry_nodes::{nodes, Binary, Compare, Domain, Unary};

    /// A field DAG from a seed: nodes drawn from a pool that keeps every
    /// node made, so later ones share earlier ones — as clones, the way node
    /// trees share them, or as the same `Arc` under several nodes, the way
    /// Rust code can — with switches over pointwise and non-pointwise
    /// branches among them.
    fn random_fields(seed: u64) -> (Vec<Field>, Vec<Arc<Field>>) {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move |k: usize| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s % k as u64) as usize
        };
        let mut pool = vec![
            Field::Position,
            Field::Normal,
            Field::Index,
            Field::Id,
            Field::attribute("w"),
            Field::random_float(-1.0, 1.0, 3),
            Field::from(0.5),
        ];
        let mut shared: Vec<Arc<Field>> = pool.iter().cloned().map(Arc::new).collect();
        for _ in 0..40 {
            let n = pool.len();
            let [i, j] = [next(n), next(n)];
            let [a, b, c, d] = [i, j, next(n), next(n)].map(|i| pool[i].clone());
            let op = [
                Binary::Add,
                Binary::Multiply,
                Binary::Subtract,
                Binary::Maximum,
            ][next(4)];
            let f = match next(12) {
                0 => Field::binary(op, a, b),
                // Few first inputs, so nodes that differ only in the second
                // are common.
                11 => Field::Binary(op, shared[i % 2].clone(), shared[j].clone()),
                1 => Field::unary(
                    [Unary::Sin, Unary::Abs, Unary::Fract, Unary::Length][next(4)],
                    a,
                ),
                2 => Field::compare(Compare::Greater, a, b),
                3 => Field::switch(a.gt(c), b, d),
                4 => Field::Mix(Arc::new(a), Arc::new(b), Arc::new(c)),
                5 => Field::combine(a, b, c),
                6 => Field::noise(a, 1.7),
                7 => Field::function(Function::IndexSwitch {
                    index: Arc::new(Field::unary(Unary::Truncate, a.mul(3.0))),
                    items: vec![Arc::new(b), Arc::new(c), Arc::new(d)],
                }),
                8 => Field::AtIndex {
                    value: Arc::new(a),
                    index: Arc::new(Field::Index.add(1)),
                },
                9 => Field::Accumulate {
                    value: Arc::new(a.x()),
                    group: None,
                    mode: AccumulateMode::Leading,
                },
                _ => Field::Hash(Arc::new(a), 9),
            };
            shared.push(Arc::new(f.clone()));
            pool.push(f);
        }
        (pool, shared)
    }

    fn bits(v: &[Value]) -> Vec<[u32; 4]> {
        v.iter()
            .map(|v| match *v {
                Value::Float(x) => [0, x.to_bits(), 0, 0],
                Value::Int(i) => [1, i as u32, 0, 0],
                Value::Bool(b) => [2, b as u32, 0, 0],
                Value::Vector(p) => [3, p.x.to_bits(), p.y.to_bits(), p.z.to_bits()],
                Value::Color(c) => [
                    4,
                    c[0].to_bits() ^ c[3].to_bits(),
                    c[1].to_bits(),
                    c[2].to_bits(),
                ],
                Value::Rotation(q) => [
                    5,
                    q.x.to_bits() ^ q.w.to_bits(),
                    q.y.to_bits(),
                    q.z.to_bits(),
                ],
            })
            .collect()
    }

    /// The scoped evaluator gives the reference's values bit for bit, on
    /// meshes above and below the sizes where it counts and splits.
    #[test]
    fn scoped_matches_reference() {
        for (seed, side) in (0..60).flat_map(|s| [(s, 4u32), (s, 24)]) {
            let mut g = nodes::mesh_grid(2.0, 2.0, side, side);
            let m = g.mesh.as_mut().unwrap();
            let w: Vec<f32> = (0..m.positions.len())
                .map(|i| ((i * 7919) % 13) as f32 / 13.0)
                .collect();
            m.point_attributes
                .insert("w".into(), Column::Float(w.into()));
            let ctx = MeshContext {
                mesh: m,
                domain: Domain::Point,
            };
            let (pool, shared) = random_fields(seed);
            let roots: Vec<&Field> = pool.iter().rev().take(6).collect();
            set_reference(true);
            let want: Vec<_> = roots.iter().map(|f| bits(&f.evaluate(&ctx))).collect();
            // Nodes with one key are one node: the same values. (On the
            // small mesh: the reference evaluates every node of every one.)
            let mut by_key: HashMap<Key, Vec<[u32; 4]>> = HashMap::new();
            for f in pool
                .iter()
                .chain(shared.iter().map(|a| &**a))
                .filter(|_| side == 4)
            {
                if let Some(k) = key(f) {
                    let v = bits(&f.evaluate(&ctx));
                    assert_eq!(
                        *by_key.entry(k).or_insert_with(|| v.clone()),
                        v,
                        "seed {seed}: two nodes share a key"
                    );
                }
            }
            set_reference(false);
            let one: Vec<_> = roots.iter().map(|f| bits(&f.evaluate(&ctx))).collect();
            let many: Vec<_> = Field::evaluate_many(&roots, &ctx)
                .iter()
                .map(|v| bits(v))
                .collect();
            assert_eq!(one, want, "seed {seed}, {side}²: one at a time");
            assert_eq!(many, want, "seed {seed}, {side}²: together");
        }
    }

    /// A node read three times is kept for three askers; a node built
    /// afresh with the same settings is another node.
    #[test]
    fn shared_node_kept_for_each_asker() {
        let g = nodes::mesh_grid(2.0, 2.0, 16, 16);
        let ctx = MeshContext {
            mesh: g.mesh.as_ref().unwrap(),
            domain: Domain::Point,
        };
        let n = Field::noise(Field::Position, 2.0);
        let f = n.clone().mul(n.clone()).add(n.clone());
        let remaining = |k: &Key| {
            SCOPES.with(|s| {
                s.borrow()
                    .last()
                    .and_then(|t| t.entries.get(k))
                    .map(|e| e.remaining)
            })
        };
        scope(&ctx, &[&f], || {
            assert_eq!(remaining(&key(&n).unwrap()), Some(3));
            assert_eq!(
                remaining(&key(&Field::noise(Field::Position, 2.0)).unwrap()),
                None
            );
            // Each read hands one asker the values; the last takes them.
            f.evaluate(&ctx);
            assert_eq!(remaining(&key(&n).unwrap()), None);
        });
    }
}
