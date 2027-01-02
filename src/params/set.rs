use std::collections::HashMap;

use super::expr::{component_index, Expr, RESERVED};
use super::keys::Keys;
use super::layers::KeyLayers;
use super::value::ParamValue;
use crate::rigging::PoseDriver;

/// How many calls deep `value_at` may lead, from parameter to parameter: a
/// chain of over a hundred short expressions, and within a browser's stack.
const MAX_DEPTH: usize = 1000;
/// How many values one update may work out: each `value_at` at a time of its
/// own is another, and a few that read each other several times over soon
/// make more than there is time for.
const MAX_VALUES: usize = 1 << 18;

/// What went wrong, and with which parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamError {
    pub param: String,
    pub message: String,
}

impl std::fmt::Display for ParamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.param, self.message)
    }
}
impl std::error::Error for ParamError {}

/// Where a parameter's value comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamSource<'a> {
    Constant(ParamValue),
    Keys(&'a Keys),
    /// The expression as it was written.
    Expression(&'a str),
    /// Keys with layers over them.
    Layers(&'a KeyLayers),
    /// One value of a pose driver, which reads other parameters as its
    /// pose.
    Driver {
        driver: &'a PoseDriver,
        /// The parameters whose numbers, in order, are the pose.
        inputs: &'a [String],
        /// Which of the driver's values this parameter is.
        output: usize,
    },
}

#[derive(Debug, Clone)]
enum Source {
    Constant(ParamValue),
    Keys(Keys),
    Expression {
        text: String,
        expr: Expr,
    },
    Layers(KeyLayers),
    Driver {
        driver: Box<PoseDriver>,
        inputs: Vec<String>,
        output: usize,
    },
}

/// What a name in an expression stands for.
#[derive(Debug, Clone, Copy)]
struct Resolved {
    param: usize,
    component: Option<usize>,
}

#[derive(Debug, Clone)]
struct Param {
    name: String,
    source: Source,
    range: Option<(f64, f64)>,
    /// `None` until something has been worked out.
    value: Option<ParamValue>,
    /// The value at the end of the last update.
    settled: Option<ParamValue>,
    changed: bool,
    /// The expression's names, resolved by [`Params::plan`].
    refs: Vec<Resolved>,
}

/// Named parameters (see the [module docs](super)).
///
/// They keep the order they were first set in, which is the order a panel
/// lists them in.
#[derive(Debug, Clone, Default)]
pub struct Params {
    params: Vec<Param>,
    index: HashMap<String, usize>,
    time: f64,
    /// The order to evaluate in, what each depends on first. `None` after a
    /// name or an expression changes.
    order: Option<Vec<usize>>,
    /// Problems found when the order was made.
    broken: HashMap<usize, String>,
    errors: Vec<ParamError>,
    revision: u64,
}

fn check_name(name: &str) -> Result<(), String> {
    let part = |p: &str| {
        let mut c = p.chars();
        c.next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if !name.split('.').all(part) {
        return Err(
            "a name is letters, digits and _, not starting with a digit, in parts joined by dots"
                .into(),
        );
    }
    if RESERVED.contains(&name) {
        return Err("the name has a meaning in expressions".into());
    }
    Ok(())
}

impl Params {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives a parameter a constant value, in place of whatever it had.
    /// [`get`](Self::get) reads it at once; what depends on it follows at
    /// the next [`update`](Self::update).
    pub fn set(&mut self, name: &str, value: impl Into<ParamValue>) -> Result<(), ParamError> {
        let value = value.into();
        if !value.is_finite() {
            return Err(error(name, "the value is not finite"));
        }
        let i = self.put(name, Source::Constant(value))?;
        self.params[i].value = Some(self.clamped(i, value));
        Ok(())
    }

    /// Gives a parameter keyframes, sampled at each update's time.
    pub fn set_keys(&mut self, name: &str, keys: Keys) -> Result<(), ParamError> {
        keys.check().map_err(|m| error(name, m))?;
        self.put(name, Source::Keys(keys)).map(|_| ())
    }

    /// Gives a parameter keyframes with layers over them
    /// ([`KeyLayers`]), sampled at each update's time: an animation, and
    /// changes laid on it that can be turned down or muted.
    pub fn set_layers(&mut self, name: &str, layers: KeyLayers) -> Result<(), ParamError> {
        // A layer may be empty, waiting for its keys; not all of them.
        let check = |keys: &Keys| match keys.is_empty() {
            true => Ok(()),
            false => keys.check().map_err(|m| error(name, m)),
        };
        check(&layers.base)?;
        for layer in layers.layers() {
            check(&layer.keys)?;
            layer.weight_keys.as_ref().map_or(Ok(()), check)?;
        }
        if layers.base.is_empty() && layers.layers().iter().all(|l| l.keys.is_empty()) {
            return Err(error(name, "there are no keys"));
        }
        self.put(name, Source::Layers(layers)).map(|_| ())
    }

    /// Makes a parameter one value of a pose driver
    /// ([`PoseDriver`]), worked out from other
    /// parameters: a corrective shape's weight from an elbow's angle, a
    /// muscle's bulge from a shoulder's rotation.
    ///
    /// `inputs` name the parameters that make up the pose, as an
    /// expression would (`elbow`, `arm.x`); their numbers are taken in
    /// order, one for a number, three for a vector or a color, four for a
    /// rotation, and must come to as many as the driver's poses have.
    /// `output` is which of the driver's values this parameter is. A name
    /// may be defined later: one that never is, or that leads back here, is
    /// an error of [`update`](Self::update).
    pub fn set_driver(
        &mut self,
        name: &str,
        driver: PoseDriver,
        inputs: &[&str],
        output: usize,
    ) -> Result<(), ParamError> {
        if output >= driver.sizes().1 {
            return Err(error(
                name,
                format!(
                    "the driver has {} values, and no {output}",
                    driver.sizes().1
                ),
            ));
        }
        for input in inputs {
            check_name(input).map_err(|m| error(name, format!("{input:?}: {m}")))?;
        }
        let source = Source::Driver {
            driver: Box::new(driver),
            inputs: inputs.iter().map(|s| s.to_string()).collect(),
            output,
        };
        self.put(name, source).map(|_| ())
    }

    /// Gives a parameter an expression. A mistake in its grammar is an error
    /// here; a name it reads may be defined later, so one that never is, or
    /// that leads back here, is an error of [`update`](Self::update).
    pub fn set_expr(&mut self, name: &str, text: &str) -> Result<(), ParamError> {
        let expr = Expr::parse(text).map_err(|m| error(name, m))?;
        let text = text.to_string();
        self.put(name, Source::Expression { text, expr })
            .map(|_| ())
    }

    /// Holds a parameter (every component of it) between two numbers,
    /// wherever its value comes from. A panel's slider can run between them
    /// too. Rotations and bools have no range and ignore it.
    pub fn set_range(&mut self, name: &str, min: f64, max: f64) -> Result<(), ParamError> {
        if min.is_nan() || max.is_nan() || min > max {
            return Err(error(name, format!("{min} to {max} is not a range")));
        }
        let i = self.find(name)?;
        self.params[i].range = Some((min, max));
        if let Source::Constant(v) = self.params[i].source {
            self.params[i].value = Some(self.clamped(i, v));
        }
        Ok(())
    }

    pub fn range(&self, name: &str) -> Option<(f64, f64)> {
        self.params[*self.index.get(name)?].range
    }

    /// Removes a parameter; whether there was one.
    pub fn remove(&mut self, name: &str) -> bool {
        let Some(i) = self.index.remove(name) else {
            return false;
        };
        self.params.remove(i);
        for at in self.index.values_mut() {
            *at -= (*at > i) as usize;
        }
        self.order = None;
        self.revision += 1;
        true
    }

    /// A parameter's value as of the last update (or as last
    /// [`set`](Self::set)). `None` for a name there is not, or whose value
    /// could never be worked out.
    pub fn get(&self, name: &str) -> Option<ParamValue> {
        self.params[*self.index.get(name)?].value
    }

    /// The value as a number (see [`ParamValue::as_number`]).
    pub fn number(&self, name: &str) -> Option<f64> {
        self.get(name)?.as_number()
    }

    /// Where a parameter's value comes from.
    pub fn source(&self, name: &str) -> Option<ParamSource<'_>> {
        Some(match &self.params[*self.index.get(name)?].source {
            Source::Constant(v) => ParamSource::Constant(*v),
            Source::Keys(k) => ParamSource::Keys(k),
            Source::Expression { text, .. } => ParamSource::Expression(text),
            Source::Layers(l) => ParamSource::Layers(l),
            Source::Driver {
                driver,
                inputs,
                output,
            } => ParamSource::Driver {
                driver,
                inputs,
                output: *output,
            },
        })
    }

    /// The names, in the order they were first set.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.params.iter().map(|p| p.name.as_str())
    }

    pub fn len(&self) -> usize {
        self.params.len()
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }

    /// The time of the last update, in seconds.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Works every parameter out at `time` seconds.
    ///
    /// One that fails (it reads a name there is not, depends on itself, or
    /// comes to infinity) keeps the last value it had, and so does what
    /// depends on it; the rest are updated all the same. The first failure
    /// is returned and [`errors`](Self::errors) lists them all.
    pub fn update(&mut self, time: f64) -> Result<(), ParamError> {
        if !time.is_finite() {
            return Err(error("time", "the time is not finite"));
        }
        self.time = time;
        if self.order.is_none() {
            self.plan();
        }
        let order = self.order.take().unwrap_or_default();
        let mut run = Run::default();
        let mut results = Vec::with_capacity(order.len());
        for &i in &order {
            results.push((i, self.value_at(i, time, 0, &mut run)));
        }
        self.order = Some(order);
        self.errors.clear();
        for (i, r) in results {
            match r {
                Ok(v) => self.params[i].value = Some(v),
                Err(m) => self.errors.push(error(&self.params[i].name, m)),
            }
        }
        let mut any = false;
        for p in &mut self.params {
            p.changed = p.value != p.settled;
            p.settled = p.value;
            any |= p.changed;
        }
        self.revision += any as u64;
        self.errors.first().map_or(Ok(()), |e| Err(e.clone()))
    }

    /// What an expression over these parameters comes to, at the time of the
    /// last update, without making it a parameter itself.
    pub fn evaluate(&self, text: &str) -> Result<ParamValue, ParamError> {
        let fail = |m: String| error(text, m);
        let expr = Expr::parse(text).map_err(fail)?;
        let planned;
        let set = if self.order.is_some() {
            self
        } else {
            let mut copy = self.clone();
            copy.plan();
            planned = copy;
            &planned
        };
        let refs: Vec<Resolved> = expr
            .refs
            .iter()
            .map(|n| {
                set.resolve(n)
                    .ok_or_else(|| fail(format!("there is no parameter {n:?}")))
            })
            .collect::<Result<_, _>>()?;
        let mut run = Run::default();
        let v = expr
            .eval(self.time, &mut |r, t| {
                set.read(refs[r], t, expr.height, &mut run)
            })
            .map_err(fail)?;
        if v.is_finite() {
            Ok(v)
        } else {
            Err(fail("it does not come to a finite number".into()))
        }
    }

    /// Everything that failed in the last update.
    pub fn errors(&self) -> &[ParamError] {
        &self.errors
    }

    /// Whether the last update changed a parameter's value.
    pub fn changed(&self, name: &str) -> bool {
        self.index
            .get(name)
            .is_some_and(|&i| self.params[i].changed)
    }

    /// A number that goes up when an update changes any value: for work,
    /// such as rebuilding a solid, to be done only then.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The numbers and bools as `.scad` variables, dots written as `_`, for
    /// [`parse_scad_overriding`](crate::openscad::scad::parse_scad_overriding).
    /// Other types have no place there and are left out: give a model the
    /// components it needs as numbers.
    #[cfg(feature = "openscad")]
    pub fn scad_variables(&self) -> Vec<(String, f64)> {
        self.params
            .iter()
            .filter_map(|p| Some((p.name.replace('.', "_"), p.value?.as_number()?)))
            .collect()
    }

    /// A `.scad` program with these parameters as its variables, whatever it
    /// sets them to itself.
    #[cfg(feature = "openscad")]
    pub fn build_scad(&self, src: &str) -> Result<crate::openscad::Solid, String> {
        let vars = self.scad_variables();
        let vars: Vec<(&str, f64)> = vars.iter().map(|(n, v)| (n.as_str(), *v)).collect();
        crate::openscad::scad::parse_scad_overriding(src, &vars)
    }

    fn find(&self, name: &str) -> Result<usize, ParamError> {
        self.index
            .get(name)
            .copied()
            .ok_or_else(|| error(name, "there is no such parameter"))
    }

    fn put(&mut self, name: &str, source: Source) -> Result<usize, ParamError> {
        if let Some(&i) = self.index.get(name) {
            // A constant given another value, a slider's drag, leaves the
            // order as it is.
            let both = matches!(source, Source::Constant(_))
                && matches!(self.params[i].source, Source::Constant(_));
            if !both {
                self.order = None;
            }
            self.params[i].source = source;
            return Ok(i);
        }
        check_name(name).map_err(|m| error(name, m))?;
        let i = self.params.len();
        self.params.push(Param {
            name: name.to_string(),
            source,
            range: None,
            value: None,
            settled: None,
            changed: false,
            refs: Vec::new(),
        });
        self.index.insert(name.to_string(), i);
        self.order = None;
        Ok(i)
    }

    fn clamped(&self, i: usize, v: ParamValue) -> ParamValue {
        match (self.params[i].range, v) {
            (None, _) | (_, ParamValue::Bool(_) | ParamValue::Rotation(_)) => v,
            (Some((min, max)), _) => {
                let mut c = [0.0; 4];
                for (c, x) in c.iter_mut().zip(v.components()) {
                    *c = x.clamp(min, max);
                }
                v.with_components(&c)
            }
        }
    }

    fn resolve(&self, name: &str) -> Option<Resolved> {
        if let Some(&param) = self.index.get(name) {
            return Some(Resolved {
                param,
                component: None,
            });
        }
        let (base, last) = name.rsplit_once('.')?;
        Some(Resolved {
            param: *self.index.get(base)?,
            component: Some(component_index(last)?),
        })
    }

    /// Resolves names, and orders the parameters so that each comes after
    /// what it reads, finding the ones that read themselves.
    fn plan(&mut self) {
        self.broken.clear();
        for i in 0..self.params.len() {
            let mut refs = Vec::new();
            let names: &[String] = match &self.params[i].source {
                Source::Expression { expr, .. } => &expr.refs,
                Source::Driver { inputs, .. } => inputs,
                _ => &[],
            };
            {
                for name in names {
                    match self.resolve(name) {
                        Some(r) => refs.push(r),
                        None => {
                            self.broken
                                .insert(i, format!("there is no parameter {name:?}"));
                            refs.clear();
                            break;
                        }
                    }
                }
            }
            self.params[i].refs = refs;
        }
        // Depth first, on a stack of our own: a chain can be any length.
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            New,
            Open,
            Done,
        }
        let mut mark = vec![Mark::New; self.params.len()];
        let mut order = Vec::with_capacity(self.params.len());
        for root in 0..self.params.len() {
            if mark[root] != Mark::New {
                continue;
            }
            mark[root] = Mark::Open;
            let mut path = vec![(root, 0)];
            while let Some((i, next)) = path.last_mut() {
                let i = *i;
                let Some(r) = self.params[i].refs.get(*next) else {
                    mark[i] = Mark::Done;
                    order.push(i);
                    path.pop();
                    continue;
                };
                let to = r.param;
                *next += 1;
                match mark[to] {
                    Mark::New => {
                        mark[to] = Mark::Open;
                        path.push((to, 0));
                    }
                    Mark::Done => {}
                    Mark::Open => {
                        let from = path.iter().position(|p| p.0 == to).unwrap_or(0);
                        let mut ring: Vec<&str> = path[from..]
                            .iter()
                            .map(|p| self.params[p.0].name.as_str())
                            .collect();
                        ring.push(&self.params[to].name);
                        let message = format!("it depends on itself: {}", ring.join(" → "));
                        for p in &path[from..] {
                            self.broken.entry(p.0).or_insert_with(|| message.clone());
                        }
                    }
                }
            }
        }
        self.order = Some(order);
    }

    fn read(
        &self,
        to: Resolved,
        time: f64,
        depth: usize,
        run: &mut Run,
    ) -> Result<ParamValue, String> {
        let name = &self.params[to.param].name;
        let v = self
            .value_at(to.param, time, depth, run)
            .map_err(|_| format!("{name:?}, which it reads, failed"))?;
        match to.component {
            None => Ok(v),
            Some(c) => v
                .component(c)
                .map(Into::into)
                .ok_or_else(|| format!("{name:?} is a {}, without that component", v.kind())),
        }
    }

    /// Parameter `i` at `time`, each worked out once an update.
    fn value_at(
        &self,
        i: usize,
        time: f64,
        depth: usize,
        run: &mut Run,
    ) -> Result<ParamValue, String> {
        let key = (i, time.to_bits());
        if let Some(done) = run.done.get(&key) {
            return done.clone();
        }
        let p = &self.params[i];
        let r = match &p.source {
            Source::Constant(v) => Ok(*v),
            Source::Keys(k) => k.sample(time).ok_or_else(|| "there are no keys".into()),
            Source::Layers(l) => l.sample(time).ok_or_else(|| "there are no keys".into()),
            Source::Driver { driver, output, .. } => {
                if let Some(m) = self.broken.get(&i) {
                    Err(m.clone())
                } else if depth + 4 > MAX_DEPTH {
                    Err("it leads through too many parameters".into())
                } else {
                    let mut pose = Vec::new();
                    let mut failed = None;
                    for &r in &p.refs {
                        match self.read(r, time, depth + 4, run) {
                            Ok(ParamValue::Bool(b)) => pose.push(b as u8 as f64),
                            Ok(v) => pose.extend_from_slice(v.components()),
                            Err(m) => {
                                failed = Some(m);
                                break;
                            }
                        }
                    }
                    let want = driver.sizes().0;
                    match failed {
                        Some(m) => Err(m),
                        None if pose.len() != want => Err(format!(
                            "the driver's poses are {want} numbers, and it reads {}",
                            pose.len()
                        )),
                        None => Ok(driver.eval(&pose)[*output].into()),
                    }
                }
            }
            Source::Expression { expr, .. } => {
                if let Some(m) = self.broken.get(&i) {
                    Err(m.clone())
                } else if depth + expr.height > MAX_DEPTH {
                    Err("value_at leads through too many parameters".into())
                } else if run.done.len() >= MAX_VALUES + self.params.len() {
                    Err("value_at asks for too many values".into())
                } else {
                    let depth = depth + expr.height + 4;
                    expr.eval(time, &mut |r, t| self.read(p.refs[r], t, depth, run))
                }
            }
        }
        .and_then(|v| {
            if v.is_finite() {
                Ok(self.clamped(i, v))
            } else {
                Err("it does not come to a finite number".into())
            }
        });
        run.done.insert(key, r.clone());
        r
    }
}

/// One update's results, by parameter and time.
#[derive(Default)]
struct Run {
    done: HashMap<(usize, u64), Result<ParamValue, String>>,
}

pub(super) fn error(param: &str, message: impl Into<String>) -> ParamError {
    ParamError {
        param: param.to_string(),
        message: message.into(),
    }
}
