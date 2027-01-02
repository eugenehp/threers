use super::set::{error, ParamError, Params};
use super::target::{no_component, one_number, split_component, ParamTarget};
use super::value::ParamValue;
use std::collections::HashMap;

/// One parameter and the property it drives.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub param: String,
    pub path: String,
    /// What this link last wrote.
    applied: Option<ParamValue>,
}

/// Which parameters drive which properties of one [`ParamTarget`].
///
/// [`apply`](Self::apply) writes a property when its parameter's value has
/// changed since it last did, so a still parameter costs nothing (a
/// material is not uploaded again) and what something else writes to the
/// property stands until the parameter next moves. Keep one `ParamLinks`
/// for each target: a scene's, a camera's, a modifier's.
#[derive(Debug, Clone, Default)]
pub struct ParamLinks {
    links: Vec<Link>,
    /// The Euler angles last written to a rotation one component at a time,
    /// and what the target then read back: `(written, read)`.
    angles: HashMap<String, (ParamValue, ParamValue)>,
    errors: Vec<ParamError>,
}

impl ParamLinks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drives `path` by `param`. A path has one parameter: any other that
    /// drove it no longer does. One parameter may drive any number of paths.
    pub fn link(&mut self, param: impl Into<String>, path: impl Into<String>) -> &mut Self {
        let (param, path) = (param.into(), path.into());
        self.unlink(&path);
        self.links.push(Link {
            param,
            path,
            applied: None,
        });
        self
    }

    /// Leaves `path` as it is from now on; whether anything drove it.
    pub fn unlink(&mut self, path: &str) -> bool {
        let before = self.links.len();
        self.links.retain(|l| l.path != path);
        self.links.len() < before
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// The parameter that drives `path`.
    pub fn driver(&self, path: &str) -> Option<&str> {
        self.links
            .iter()
            .find(|l| l.path == path)
            .map(|l| l.param.as_str())
    }

    /// Writes every link again at the next [`apply`](Self::apply), as for a
    /// target that was loaded afresh.
    pub fn reset(&mut self) {
        for l in &mut self.links {
            l.applied = None;
        }
        self.angles.clear();
    }

    /// Writes what has changed, and gives how many properties that was.
    ///
    /// A link that fails (no such parameter, no such property, or a value
    /// of a type the property cannot take) is tried again next time, and
    /// the rest are written all the same. The first failure is returned and
    /// [`errors`](Self::errors) lists them all, each under
    /// `parameter -> path`.
    pub fn apply<T: ParamTarget + ?Sized>(
        &mut self,
        params: &Params,
        target: &mut T,
    ) -> Result<usize, ParamError> {
        self.errors.clear();
        let mut written = 0;
        for l in &mut self.links {
            let r = match params.get(&l.param) {
                None => Err("the parameter has no value".into()),
                Some(v) if l.applied == Some(v) => continue,
                Some(v) => write(&mut self.angles, target, &l.path, v).map(|()| v),
            };
            match r {
                Ok(v) => {
                    l.applied = Some(v);
                    written += 1;
                }
                Err(m) => self
                    .errors
                    .push(error(&format!("{} -> {}", l.param, l.path), m)),
            }
        }
        self.errors.first().map_or(Ok(written), |e| Err(e.clone()))
    }

    /// Everything that failed in the last [`apply`](Self::apply).
    pub fn errors(&self) -> &[ParamError] {
        &self.errors
    }
}

/// [`ParamTarget::set_param`], but for one angle of a `rotation`: the other
/// two are the ones last written, unless something else has turned the
/// object since. Read back from its quaternion they would be another set of
/// angles for the same rotation once the turn passes a quarter.
fn write<T: ParamTarget + ?Sized>(
    angles: &mut HashMap<String, (ParamValue, ParamValue)>,
    target: &mut T,
    path: &str,
    value: ParamValue,
) -> Result<(), String> {
    let Some((base, i)) = split_component(path)
        .filter(|(base, _)| *base == "rotation" || base.ends_with(".rotation"))
    else {
        return target.set_param(path, value);
    };
    let now = target.read_param(base)?;
    let from = match angles.get(base) {
        Some((written, read)) if *read == now => *written,
        _ => now,
    };
    let whole = from
        .with_component(i, one_number(value)?)
        .ok_or_else(|| no_component(base))?;
    target.write_param(base, whole)?;
    let read = target.read_param(base)?;
    angles.insert(base.to_string(), (whole, read));
    Ok(())
}
