//! Wedges: the same few assets cooked once for each of many settings.
//!
//! A simulation has a viscosity, a render of it has a sample count, and the
//! question is what the picture looks like at five of one and three of the
//! other. Declared by hand that is fifteen of each asset; and a careless
//! fifteen simulations, when there are only five different ones.
//!
//! A [Wedge] is that declaration made for you. It has **axes** — a name and
//! the values to try — and **stages**, each an asset to cook for every
//! variation, which says which axes it *takes* and which stages it comes
//! after. A stage is cooked once for each distinct setting of the axes it
//! depends on, its own and those of the stages before it, so the simulation
//! above is declared five times and shared by the three renders of each.
//!
//! Declaring a wedge only adds assets to a [Cooker]: cooking, caching and
//! packing are the cooker's as ever. So a wedge cooked again cooks nothing,
//! one more value on an axis cooks only what that value is new to, and a
//! changed source recooks from that stage on.
//!
//! ```
//! use threers_cook::{CookCache, Cooker, FnImporter, Pack, PackConfig, Wedge, WedgeStage};
//!
//! let mut cooker = Cooker::new(PackConfig::default());
//! // Stand-ins: a "simulation" that writes its viscosity, and a "render"
//! // that writes its samples after what it was given.
//! cooker.register(FnImporter::new("sim", 1, |input| {
//!     Ok(format!("flow at {}", input.params["viscosity"]).into_bytes())
//! }))?;
//! cooker.register(FnImporter::new("render", 1, |input| {
//!     let mut out = input.dependencies.values().next().unwrap().to_vec();
//!     out.extend_from_slice(format!(", {} samples", input.params["samples"]).as_bytes());
//!     Ok(out)
//! }))?;
//!
//! let wedge = Wedge::new("pour")
//!     .axis("viscosity", ["0.1", "1", "10"])
//!     .axis("samples", ["16", "64"])
//!     .stage(WedgeStage::new("sim", "sim", Vec::new()).takes("viscosity"))
//!     .stage(WedgeStage::new("frame", "render", Vec::new()).takes("samples").after("sim"));
//! let plan = wedge.declare(&mut cooker)?;
//! assert_eq!(plan.variants.len(), 6);
//!
//! let mut cache = CookCache::new();
//! let out = cooker.cook(&mut cache)?;
//! // Three simulations, not six, and a frame for each of the six.
//! assert_eq!(out.cooked.len(), 3 + 6);
//!
//! let mut pack = Pack::from_bytes(&out.pack)?;
//! let which = plan.find(&[("viscosity", "10"), ("samples", "64")])[0];
//! let frame = pack.read(plan.path(which, "frame").unwrap())?;
//! assert_eq!(frame, b"flow at 10, 64 samples");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::cook::{AssetDecl, CookOutput, Cooker};
use crate::error::CookError;
use crate::hash::Hash256;

/// The most variations a wedge declares unless told otherwise
/// ([Wedge::limit]): a typing mistake in a range should be an error, not a
/// million simulations.
pub const DEFAULT_VARIANT_LIMIT: usize = 10_000;

/// A setting's values in a path may be this long before a hash of them is
/// used instead.
const SLUG_LEN: usize = 120;

/// One asset cooked for every variation that differs in an axis it depends
/// on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WedgeStage {
    name: String,
    importer: String,
    source: Vec<u8>,
    params: BTreeMap<String, String>,
    takes: BTreeSet<String>,
    after: BTreeSet<String>,
    outside: BTreeSet<String>,
}

impl WedgeStage {
    /// A stage called `name`, cooked from `source` by the importer called
    /// `importer`.
    pub fn new(name: &str, importer: &str, source: Vec<u8>) -> Self {
        Self {
            name: name.to_owned(),
            importer: importer.to_owned(),
            source,
            params: BTreeMap::new(),
            takes: BTreeSet::new(),
            after: BTreeSet::new(),
            outside: BTreeSet::new(),
        }
    }

    /// Sets a parameter that is the same in every variation.
    pub fn param(mut self, name: &str, value: &str) -> Self {
        self.params.insert(name.to_owned(), value.to_owned());
        self
    }

    /// Hands the stage the value of `axis` as a parameter of that name, and
    /// has it cooked anew for each value.
    pub fn takes(mut self, axis: &str) -> Self {
        self.takes.insert(axis.to_owned());
        self
    }

    /// Makes the stage depend on the stage called `stage`, in the same
    /// variation: it is given that stage's cooked bytes, and is cooked anew
    /// for each setting that stage is.
    pub fn after(mut self, stage: &str) -> Self {
        self.after.insert(stage.to_owned());
        self
    }

    /// Makes the stage depend on an asset that is not part of the wedge,
    /// declared in the cooker at `path`.
    pub fn depends_on(mut self, path: &str) -> Self {
        self.outside.insert(path.to_owned());
        self
    }

    /// The stage's name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Gather {
    name: String,
    importer: String,
    stage: String,
    params: BTreeMap<String, String>,
}

/// Axes and the stages cooked along them. See the [module](self).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wedge {
    name: String,
    axes: Vec<(String, Vec<String>)>,
    stages: Vec<WedgeStage>,
    gathers: Vec<Gather>,
    zipped: bool,
    limit: usize,
}

/// What is wrong with a wedge.
#[derive(Debug)]
#[non_exhaustive]
pub enum WedgeError {
    /// A wedge, axis, stage or gathering has no name, or one with a `/` in
    /// it.
    BadName { name: String },
    /// An axis has no values: there would be no variations at all.
    EmptyAxis { axis: String },
    /// Two axes have one name.
    DuplicateAxis { axis: String },
    /// Two stages or gatherings have one name.
    DuplicateStage { stage: String },
    /// A stage takes an axis the wedge does not have.
    UnknownAxis { stage: String, axis: String },
    /// A stage comes after, or a gathering gathers, a stage the wedge does
    /// not have.
    UnknownStage { stage: String, wanted: String },
    /// Stages come after each other in a ring. Each comes after the next,
    /// and the last after the first.
    Cycle { cycle: Vec<String> },
    /// A zipped wedge's axes are not all as long as each other.
    UnevenAxes {
        axis: String,
        len: usize,
        other: String,
        other_len: usize,
    },
    /// The axes multiply out to more variations than the wedge's limit.
    TooManyVariants { count: u128, limit: usize },
    /// The cooker would not take a declaration.
    Cook(CookError),
}

impl fmt::Display for WedgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadName { name } => {
                write!(f, "{name:?} is not a name: it is empty or has a '/' in it")
            }
            Self::EmptyAxis { axis } => write!(f, "axis {axis:?} has no values"),
            Self::DuplicateAxis { axis } => write!(f, "axis {axis:?} was given twice"),
            Self::DuplicateStage { stage } => write!(f, "stage {stage:?} was given twice"),
            Self::UnknownAxis { stage, axis } => {
                write!(f, "stage {stage:?} takes axis {axis:?}, which the wedge does not have")
            }
            Self::UnknownStage { stage, wanted } => {
                write!(f, "{stage:?} wants stage {wanted:?}, which the wedge does not have")
            }
            Self::Cycle { cycle } => {
                write!(f, "stages come after each other in a cycle: ")?;
                for stage in cycle {
                    write!(f, "{stage} -> ")?;
                }
                write!(f, "{}", cycle.first().map_or("", String::as_str))
            }
            Self::UnevenAxes {
                axis,
                len,
                other,
                other_len,
            } => write!(
                f,
                "a zipped wedge pairs its axes value by value, but {axis:?} has {len} and {other:?} has {other_len}"
            ),
            Self::TooManyVariants { count, limit } => {
                write!(f, "the axes make {count} variations, over the limit of {limit}")
            }
            Self::Cook(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for WedgeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Cook(e) => Some(e),
            _ => None,
        }
    }
}

impl From<CookError> for WedgeError {
    fn from(e: CookError) -> Self {
        Self::Cook(e)
    }
}

/// One variation: a value for each axis, and where each stage's asset for
/// it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WedgeVariant {
    /// The value of each axis.
    pub values: BTreeMap<String, String>,
    /// The path of each stage's asset. Variations that agree on all a
    /// stage depends on have the same path for it.
    pub paths: BTreeMap<String, String>,
}

/// What a wedge declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WedgePlan {
    /// The wedge's name: every path it declared starts with it and a `/`.
    pub name: String,
    /// The variations, the last axis changing fastest.
    pub variants: Vec<WedgeVariant>,
    /// The path of each gathering.
    pub gathered: BTreeMap<String, String>,
    /// Every path the wedge declared.
    pub assets: BTreeSet<String>,
}

impl WedgePlan {
    /// The path of a stage's asset in a variation.
    pub fn path(&self, variant: usize, stage: &str) -> Option<&str> {
        self.variants
            .get(variant)?
            .paths
            .get(stage)
            .map(String::as_str)
    }

    /// The variations in which every axis named has the value given, in
    /// order.
    pub fn find(&self, values: &[(&str, &str)]) -> Vec<usize> {
        (0..self.variants.len())
            .filter(|&i| {
                values.iter().all(|(axis, value)| {
                    self.variants[i].values.get(*axis).map(String::as_str) == Some(*value)
                })
            })
            .collect()
    }

    /// The wedge's assets a cook ran an importer for, in the order they
    /// ran.
    pub fn cooked<'a>(&self, output: &'a CookOutput) -> Vec<&'a str> {
        let mine = |p: &&String| self.assets.contains(p.as_str());
        output
            .cooked
            .iter()
            .filter(mine)
            .map(String::as_str)
            .collect()
    }

    /// The wedge's assets a cook took from the cache.
    pub fn reused<'a>(&self, output: &'a CookOutput) -> Vec<&'a str> {
        let mine = |p: &&String| self.assets.contains(p.as_str());
        output
            .reused
            .iter()
            .filter(mine)
            .map(String::as_str)
            .collect()
    }

    /// Takes everything the wedge declared back out of a cooker.
    pub fn withdraw(&self, cooker: &mut Cooker) {
        for path in &self.assets {
            cooker.remove(path);
        }
    }
}

fn check_name(name: &str) -> Result<(), WedgeError> {
    if name.is_empty() || name.contains('/') {
        return Err(WedgeError::BadName {
            name: name.to_owned(),
        });
    }
    Ok(())
}

/// `count` numbers from `from` to `to`, both included, each written as
/// shortly as says which number it is.
fn spread(from: f64, to: f64, count: usize) -> Vec<String> {
    (0..count)
        .map(|i| {
            let t = if count > 1 {
                i as f64 / (count - 1) as f64
            } else {
                0.0
            };
            let x = from + (to - from) * t;
            // Twelve figures: 0.1 + 0.2 is 0.3 here.
            let rounded: f64 = format!("{x:.11e}").parse().unwrap_or(x);
            let rounded = if rounded == 0.0 { 0.0 } else { rounded };
            format!("{rounded}")
        })
        .collect()
}

impl Wedge {
    /// A wedge called `name`: its assets are declared under `name/`.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            axes: Vec::new(),
            stages: Vec::new(),
            gathers: Vec::new(),
            zipped: false,
            limit: DEFAULT_VARIANT_LIMIT,
        }
    }

    /// Adds an axis: a parameter and the values to try for it.
    pub fn axis<V: ToString>(mut self, name: &str, values: impl IntoIterator<Item = V>) -> Self {
        let values = values.into_iter().map(|v| v.to_string()).collect();
        self.axes.push((name.to_owned(), values));
        self
    }

    /// Adds an axis of `count` numbers evenly from `from` to `to`, both
    /// included.
    pub fn range(self, name: &str, from: f64, to: f64, count: usize) -> Self {
        self.axis(name, spread(from, to, count))
    }

    /// Adds an axis of the whole numbers from `first`, `count` of them: the
    /// seeds of a random variation, or the frames of a sequence.
    pub fn count(self, name: &str, first: i64, count: usize) -> Self {
        self.axis(name, (0..count as i64).map(|i| first + i))
    }

    /// Adds a stage.
    pub fn stage(mut self, stage: WedgeStage) -> Self {
        self.stages.push(stage);
        self
    }

    /// Adds a gathering: one asset at `name`, cooked by `importer` from
    /// every variation's `stage` — a contact sheet, a table of
    /// measurements, the pick of the best. Its importer is given each of
    /// those assets as a dependency, and for each a parameter named by the
    /// asset's path whose value is its setting, as `axis=value` pairs
    /// joined by commas.
    pub fn gather(mut self, name: &str, importer: &str, stage: &str) -> Self {
        self.gathers.push(Gather {
            name: name.to_owned(),
            importer: importer.to_owned(),
            stage: stage.to_owned(),
            params: BTreeMap::new(),
        });
        self
    }

    /// Pairs the axes value by value instead of trying every combination:
    /// the first of each, then the second of each. They must all be as long
    /// as each other.
    pub fn zipped(mut self) -> Self {
        self.zipped = true;
        self
    }

    /// Sets the most variations [declare](Self::declare) will make.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// The wedge's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How many variations there are.
    pub fn variant_count(&self) -> Result<usize, WedgeError> {
        self.check()?;
        let count: u128 = if self.axes.is_empty() {
            1
        } else if self.zipped {
            self.axes[0].1.len() as u128
        } else {
            self.axes
                .iter()
                .fold(1u128, |n, (_, v)| n.saturating_mul(v.len() as u128))
        };
        if count > self.limit as u128 {
            return Err(WedgeError::TooManyVariants {
                count,
                limit: self.limit,
            });
        }
        Ok(count as usize)
    }

    fn check(&self) -> Result<(), WedgeError> {
        check_name(&self.name)?;
        let mut seen = BTreeSet::new();
        for (axis, values) in &self.axes {
            check_name(axis)?;
            if !seen.insert(axis.as_str()) {
                return Err(WedgeError::DuplicateAxis { axis: axis.clone() });
            }
            if values.is_empty() {
                return Err(WedgeError::EmptyAxis { axis: axis.clone() });
            }
        }
        if self.zipped
            && let Some((first, values)) = self.axes.first()
        {
            for (axis, other) in &self.axes[1..] {
                if other.len() != values.len() {
                    return Err(WedgeError::UnevenAxes {
                        axis: axis.clone(),
                        len: other.len(),
                        other: first.clone(),
                        other_len: values.len(),
                    });
                }
            }
        }
        let mut names = BTreeSet::new();
        for name in self
            .stages
            .iter()
            .map(|s| &s.name)
            .chain(self.gathers.iter().map(|g| &g.name))
        {
            check_name(name)?;
            if !names.insert(name.as_str()) {
                return Err(WedgeError::DuplicateStage {
                    stage: name.clone(),
                });
            }
        }
        let stages: BTreeSet<&str> = self.stages.iter().map(|s| s.name.as_str()).collect();
        for stage in &self.stages {
            for axis in &stage.takes {
                if !seen.contains(axis.as_str()) {
                    return Err(WedgeError::UnknownAxis {
                        stage: stage.name.clone(),
                        axis: axis.clone(),
                    });
                }
            }
            for wanted in &stage.after {
                if !stages.contains(wanted.as_str()) {
                    return Err(WedgeError::UnknownStage {
                        stage: stage.name.clone(),
                        wanted: wanted.clone(),
                    });
                }
            }
        }
        for gather in &self.gathers {
            if !stages.contains(gather.stage.as_str()) {
                return Err(WedgeError::UnknownStage {
                    stage: gather.name.clone(),
                    wanted: gather.stage.clone(),
                });
            }
        }
        Ok(())
    }

    /// For each stage, every axis it depends on: its own and those of the
    /// stages it comes after, however far back.
    fn reach(&self) -> Result<BTreeMap<&str, BTreeSet<&str>>, WedgeError> {
        let by_name: BTreeMap<&str, &WedgeStage> =
            self.stages.iter().map(|s| (s.name.as_str(), s)).collect();
        let mut done: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        // Depth first, with the way down kept to name a cycle by.
        fn visit<'a>(
            name: &'a str,
            by_name: &BTreeMap<&'a str, &'a WedgeStage>,
            done: &mut BTreeMap<&'a str, BTreeSet<&'a str>>,
            path: &mut Vec<&'a str>,
        ) -> Result<(), WedgeError> {
            if done.contains_key(name) {
                return Ok(());
            }
            if let Some(at) = path.iter().position(|p| *p == name) {
                return Err(WedgeError::Cycle {
                    cycle: path[at..].iter().map(|s| (*s).to_owned()).collect(),
                });
            }
            path.push(name);
            let stage = by_name[name];
            let mut axes: BTreeSet<&str> = stage.takes.iter().map(String::as_str).collect();
            for before in &stage.after {
                visit(before, by_name, done, path)?;
                axes.extend(done[before.as_str()].iter().copied());
            }
            path.pop();
            done.insert(name, axes);
            Ok(())
        }
        for stage in &self.stages {
            visit(&stage.name, &by_name, &mut done, &mut Vec::new())?;
        }
        Ok(done)
    }

    /// Where a stage's asset goes for one setting of the axes it depends
    /// on.
    fn stage_path(&self, stage: &str, setting: &[(&str, &str)]) -> String {
        if setting.is_empty() {
            return format!("{}/{stage}", self.name);
        }
        let slug = describe(setting);
        // A '/' in a value would make two settings look like one nested in
        // the other, and a long one a path too long to keep.
        if slug.len() > SLUG_LEN || slug.contains('/') {
            let hash = Hash256::of(slug.as_bytes()).to_string();
            return format!("{}/{stage}/{}", self.name, &hash[..24]);
        }
        format!("{}/{stage}/{slug}", self.name)
    }

    /// Declares the wedge's assets in `cooker`, in place of whatever is
    /// declared under the wedge's name already — so a wedge that has
    /// changed is declared again over its old self, and what the two have
    /// in common is not cooked again.
    ///
    /// On an error nothing is declared, and what was there is left.
    pub fn declare(&self, cooker: &mut Cooker) -> Result<WedgePlan, WedgeError> {
        let count = self.variant_count()?;
        let reach = self.reach()?;
        let mut plan = WedgePlan {
            name: self.name.clone(),
            variants: Vec::with_capacity(count),
            gathered: BTreeMap::new(),
            assets: BTreeSet::new(),
        };
        let mut decls: BTreeMap<String, AssetDecl> = BTreeMap::new();
        // The setting of each path, for the gatherings.
        let mut settings: BTreeMap<String, String> = BTreeMap::new();
        for index in 0..count {
            // Which value of each axis: the last changes fastest.
            let mut picked: BTreeMap<&str, &str> = BTreeMap::new();
            let mut left = index;
            for (axis, values) in self.axes.iter().rev() {
                let which = if self.zipped {
                    index
                } else {
                    let w = left % values.len();
                    left /= values.len();
                    w
                };
                picked.insert(axis.as_str(), values[which].as_str());
            }
            let setting_of = |stage: &str| -> Vec<(&str, &str)> {
                reach[stage].iter().map(|a| (*a, picked[a])).collect()
            };
            let mut paths = BTreeMap::new();
            for stage in &self.stages {
                let setting = setting_of(&stage.name);
                let path = self.stage_path(&stage.name, &setting);
                paths.insert(stage.name.clone(), path.clone());
                if decls.contains_key(&path) {
                    continue;
                }
                let mut decl = AssetDecl::new(&path, &stage.importer, stage.source.clone());
                for (name, value) in &stage.params {
                    decl = decl.param(name, value);
                }
                for axis in &stage.takes {
                    decl = decl.param(axis, picked[axis.as_str()]);
                }
                for before in &stage.after {
                    decl = decl.depends_on(&self.stage_path(before, &setting_of(before)));
                }
                for outside in &stage.outside {
                    decl = decl.depends_on(outside);
                }
                settings.insert(path.clone(), describe(&setting));
                decls.insert(path, decl);
            }
            plan.variants.push(WedgeVariant {
                values: picked
                    .iter()
                    .map(|(a, v)| ((*a).to_owned(), (*v).to_owned()))
                    .collect(),
                paths,
            });
        }
        for gather in &self.gathers {
            let path = format!("{}/{}", self.name, gather.name);
            let mut decl = AssetDecl::new(&path, &gather.importer, Vec::new());
            for (name, value) in &gather.params {
                decl = decl.param(name, value);
            }
            let from: BTreeSet<&String> = plan
                .variants
                .iter()
                .map(|v| &v.paths[&gather.stage])
                .collect();
            for source in from {
                decl = decl.depends_on(source).param(source, &settings[source]);
            }
            plan.gathered.insert(gather.name.clone(), path.clone());
            decls.insert(path, decl);
        }
        // Nothing has touched the cooker yet: from here on nothing fails.
        let prefix = format!("{}/", self.name);
        let old: Vec<String> = cooker
            .paths()
            .filter(|p| p.starts_with(&prefix))
            .map(str::to_owned)
            .collect();
        for path in old {
            cooker.remove(&path);
        }
        for (path, decl) in decls {
            plan.assets.insert(path);
            cooker.replace(decl);
        }
        Ok(plan)
    }
}

/// A setting written out: `axis=value` pairs joined by commas.
fn describe(setting: &[(&str, &str)]) -> String {
    let parts: Vec<String> = setting.iter().map(|(a, v)| format!("{a}={v}")).collect();
    parts.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_written_shortly() {
        assert_eq!(spread(0.0, 1.0, 5), ["0", "0.25", "0.5", "0.75", "1"]);
        assert_eq!(spread(0.1, 0.5, 5), ["0.1", "0.2", "0.3", "0.4", "0.5"]);
        assert_eq!(spread(2.0, 2.0, 1), ["2"]);
        assert_eq!(spread(1.0, -1.0, 3), ["1", "0", "-1"]);
        assert!(spread(0.0, 1.0, 0).is_empty());
    }
}
