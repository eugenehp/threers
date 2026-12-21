//! `<frame scale massscale scaling>` (MuJoCo's `mjCGauge`): what a frame
//! holds resized at compile time, as a change of the units of length and
//! mass (`similar`) or of geometry and inertia alone (`geometry`). Applied
//! here to each element's attributes once its defaults are resolved, as
//! MuJoCo applies it to the spec's values, the products written back in
//! full precision.
//!
//! Uniform scales only; three different factors are refused.

use super::RobotLoadError;
use std::collections::HashMap;

type Attrs = HashMap<String, String>;

/// The attribute that carries an element's frames' gauges, outermost first.
pub(super) const GAUGE: &str = "frame:gauge";

/// A uniform gauge: the factors of shape-class lengths and masses, and of
/// force-class ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Gauge {
    pub shape: f64,
    pub length: f64,
    pub mass: f64,
    pub inertia: f64,
}

impl Default for Gauge {
    fn default() -> Self {
        Gauge {
            shape: 1.0,
            length: 1.0,
            mass: 1.0,
            inertia: 1.0,
        }
    }
}

impl Gauge {
    /// `mjCGauge::Of` for a frame's attributes; none for a frame that
    /// scales nothing.
    pub fn of_frame(a: &Attrs) -> Result<Option<Gauge>, RobotLoadError> {
        let bad = |w: &str| RobotLoadError::Invalid(w.to_string());
        let scale = match a.get("scale") {
            Some(s) => {
                let v: Vec<f64> = s
                    .split_whitespace()
                    .map(|t| t.parse::<f64>())
                    .collect::<Result<_, _>>()
                    .map_err(|_| bad("frame scale must be numbers"))?;
                match v[..] {
                    [s] => [s; 3],
                    [x, y, z] => [x, y, z],
                    _ => return Err(bad("frame scale must have 1 or 3 values")),
                }
            }
            None => [1.0; 3],
        };
        if scale.iter().any(|s| !s.is_finite() || *s <= 0.0) {
            return Err(bad("frame scale must be finite and positive"));
        }
        let massscale = match a.get("massscale") {
            Some(m) => m
                .trim()
                .parse::<f64>()
                .map_err(|_| bad("frame massscale must be a number"))?,
            None => 0.0,
        };
        if !massscale.is_finite() || massscale < 0.0 {
            return Err(bad("frame massscale must be finite and non-negative"));
        }
        let geometry = match a.get("scaling").map(String::as_str) {
            None | Some("similar") => false,
            Some("geometry") => true,
            Some(o) => return Err(bad(&format!("unknown frame scaling {o:?}"))),
        };
        if scale == [1.0; 3] && massscale == 0.0 {
            return Ok(None);
        }
        if !(scale[0] == scale[1] && scale[1] == scale[2]) {
            return Err(bad(
                "<frame scale> with three different factors is not modelled",
            ));
        }
        let shape = scale[0];
        let inertia = if massscale > 0.0 {
            massscale
        } else {
            scale[0] * scale[1] * scale[2]
        };
        let (length, mass) = if geometry {
            (1.0, 1.0)
        } else {
            (shape, inertia)
        };
        Ok(Some(Gauge {
            shape,
            length,
            mass,
            inertia,
        }))
    }

    /// `operator*`: this, the enclosing one, after `other`.
    pub fn then(self, o: Gauge) -> Gauge {
        Gauge {
            shape: self.shape * o.shape,
            length: self.length * o.length,
            mass: self.mass * o.mass,
            inertia: self.inertia * o.inertia,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.shape == 1.0 && self.length == 1.0 && self.mass == 1.0 && self.inertia == 1.0
    }

    /// `Shape`: a shape-class quantity of dimension `L^a M^b`.
    pub fn shape(&self, a: f64, b: f64) -> f64 {
        self.shape.powf(a) * self.inertia.powf(b)
    }

    /// `Force`: a force-class quantity of dimension `L^a M^b`.
    pub fn force(&self, a: f64, b: f64) -> f64 {
        self.length.powf(a) * self.mass.powf(b)
    }

    /// The chain an element carries, composed from the outermost.
    pub fn of_element(a: &Attrs) -> Gauge {
        fold(&chain_of(a))
    }

    /// Its numbers for the chain, after the frame's identity.
    pub fn text(&self, id: usize) -> String {
        format!(
            "{id} {} {} {} {}",
            self.shape, self.length, self.mass, self.inertia
        )
    }
}

/// The scaled frames around an element, outermost first, each with its
/// identity.
pub(super) fn chain_of(a: &Attrs) -> Vec<(usize, Gauge)> {
    let Some(chain) = a.get(GAUGE) else {
        return Vec::new();
    };
    let v: Vec<f64> = chain
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    v.chunks_exact(5)
        .map(|c| {
            (
                c[0] as usize,
                Gauge {
                    shape: c[1],
                    length: c[2],
                    mass: c[3],
                    inertia: c[4],
                },
            )
        })
        .collect()
}

/// A chain's gauge (`ContentGauge`, from the outermost frame in).
pub(super) fn fold(chain: &[(usize, Gauge)]) -> Gauge {
    chain.iter().fold(Gauge::default(), |g, (_, f)| g.then(*f))
}

/// `LowestContainerGauge`: the gauge of the frames around all the chains.
pub(super) fn lowest(chains: &[&[(usize, Gauge)]]) -> Gauge {
    let Some(first) = chains.first() else {
        return Gauge::default();
    };
    let n = first
        .iter()
        .enumerate()
        .take_while(|(k, (id, _))| chains.iter().all(|c| c.get(*k).is_some_and(|x| x.0 == *id)))
        .count();
    fold(&first[..n])
}

impl Gauge {}

/// Multiply entries of a list attribute (all of them, or those `which`),
/// from `default` when it is not given.
fn scale_list(a: &mut Attrs, key: &str, which: Option<&[usize]>, f: f64, default: Option<&str>) {
    let Some(text) = a.get(key).cloned().or(default.map(String::from)) else {
        return;
    };
    let mut v: Vec<f64> = text
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    for (i, x) in v.iter_mut().enumerate() {
        if which.is_none_or(|w| w.contains(&i)) {
            *x *= f;
        }
    }
    a.insert(
        key.into(),
        v.iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(" "),
    );
}

/// Divide entries of a list attribute.
fn divide_list(a: &mut Attrs, key: &str, which: &[usize], f: f64, default: &str) {
    let text = a.get(key).cloned().unwrap_or_else(|| default.into());
    let mut v: Vec<f64> = text
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    for (i, x) in v.iter_mut().enumerate() {
        if which.contains(&i) {
            *x /= f;
        }
    }
    a.insert(
        key.into(),
        v.iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(" "),
    );
}

/// `mjGEOMINFO`: how many size numbers a shape has.
fn size_count(ty: &str) -> usize {
    match ty {
        "sphere" => 1,
        "capsule" | "cylinder" => 2,
        "hfield" | "mesh" | "sdf" => 0,
        _ => 3,
    }
}

const SOLIMP: &str = "0.9 0.95 0.001 0.5 2";

/// `ScaleDofForces`: springs, dampers, armature and forces of a dof whose
/// coordinate is `L^q`.
fn dof_forces(a: &mut Attrs, g: &Gauge, q: f64, keys: [&str; 5]) {
    let p = 2.0 - q;
    for key in [keys[0], keys[1]] {
        if let Some(text) = a.get(key).cloned() {
            let v: Vec<String> = text
                .split_whitespace()
                .filter_map(|t| t.parse::<f64>().ok())
                .enumerate()
                .map(|(n, x)| (x * g.force(p - (n as f64 + 1.0) * q, 1.0)).to_string())
                .collect();
            a.insert(key.into(), v.join(" "));
        }
    }
    scale_list(a, keys[2], None, g.force(p - q, 1.0), None);
    scale_list(a, keys[3], None, g.force(p, 1.0), None);
    scale_list(a, keys[4], None, g.force(p, 1.0), None);
}

/// The element's attributes under its gauge (`ApplyGauge` of each kind).
pub(super) fn apply(tag: &str, a: &mut Attrs) {
    let g = Gauge::of_element(a);
    if g.is_identity() {
        return;
    }
    let s = g.shape(1.0, 0.0);
    match tag {
        "joint" => {
            scale_list(a, "pos", None, g.shape, None);
            let ty = a.get("type").map(String::as_str).unwrap_or("hinge");
            if ty == "free" {
                return;
            }
            let slide = ty == "slide";
            let (q, fq) = if slide { (1.0, g.shape) } else { (0.0, 1.0) };
            for k in ["range", "ref", "springref", "margin"] {
                scale_list(a, k, None, fq, None);
            }
            for k in ["solimplimit", "solimpfriction"] {
                scale_list(a, k, Some(&[2]), fq, Some(SOLIMP));
            }
            dof_forces(
                a,
                &g,
                q,
                [
                    "stiffness",
                    "damping",
                    "armature",
                    "frictionloss",
                    "actuatorfrcrange",
                ],
            );
        }
        "geom" => {
            let ty = a.get("type").cloned().unwrap_or_else(|| "sphere".into());
            scale_list(a, "pos", None, g.shape, None);
            scale_list(a, "surfacevel", Some(&[0, 1, 2]), g.shape, None);
            let n = size_count(&ty);
            scale_list(a, "size", Some(&(0..n).collect::<Vec<_>>()), g.shape, None);
            scale_list(a, "fromto", None, g.shape, None);
            scale_list(a, "friction", Some(&[1, 2]), s, Some("1 0.005 0.0001"));
            scale_list(a, "margin", None, s, None);
            scale_list(a, "gap", None, s, None);
            scale_list(a, "solimp", Some(&[2]), s, Some(SOLIMP));
            scale_list(a, "mass", None, g.shape(0.0, 1.0), None);
            let shell = a.get("shellinertia").is_some_and(|v| v == "true");
            let fd = if shell {
                g.shape(-2.0, 1.0)
            } else {
                g.shape(-3.0, 1.0)
            };
            scale_list(a, "density", None, fd, Some("1000"));
            scale_list(a, "adhesion", None, g.force(1.0, 1.0), None);
        }
        "site" => {
            let ty = a.get("type").cloned().unwrap_or_else(|| "sphere".into());
            let n = size_count(&ty);
            scale_list(
                a,
                "size",
                Some(&(0..n).collect::<Vec<_>>()),
                g.shape,
                Some("0.005 0.005 0.005"),
            );
            scale_list(a, "pos", None, g.shape, None);
            scale_list(a, "fromto", None, g.shape, None);
        }
        "camera" => {
            scale_list(a, "pos", None, g.shape, None);
            scale_list(a, "ipd", None, s, Some("0.068"));
            for k in ["sensorsize", "focal", "principal"] {
                scale_list(a, k, None, s, None);
            }
        }
        "light" => {
            scale_list(a, "pos", None, g.shape, None);
            scale_list(a, "bulbradius", None, s, Some("0.02"));
            scale_list(a, "range", None, s, Some("10"));
            divide_list(a, "attenuation", &[1], s, "1 0 0");
            divide_list(a, "attenuation", &[2], s * s, "1 0 0");
        }
        "body" | "frame" => scale_list(a, "pos", None, g.shape, None),
        "inertial" => {
            scale_list(a, "pos", None, g.shape, None);
            scale_list(a, "mass", None, g.shape(0.0, 1.0), None);
            scale_list(a, "diaginertia", None, g.shape(2.0, 1.0), None);
            scale_list(a, "fullinertia", None, g.shape(2.0, 1.0), None);
        }
        _ => {}
    }
}

/// Scale a list attribute's entries (from `default` if absent).
pub(super) fn scale(
    a: &mut Attrs,
    key: &str,
    which: Option<&[usize]>,
    f: f64,
    default: Option<&str>,
) {
    scale_list(a, key, which, f, default);
}

/// A dof's springs, dampers, armature and forces (`ScaleDofForces`).
pub(super) fn scale_dof_forces(a: &mut Attrs, g: &Gauge, q: f64) {
    dof_forces(
        a,
        g,
        q,
        [
            "stiffness",
            "damping",
            "armature",
            "frictionloss",
            "actuatorfrcrange",
        ],
    );
}

pub(super) const DEFAULT_SOLIMP: &str = SOLIMP;

/// The factor of a sensor's cutoff and noise: `f` by its kind for an object
/// whose gauge is `g` and coordinate `L^q` scales by `fq`
/// (`mjCSensor::ApplyGauge`); the cutoff of a normal goes by length.
pub(super) fn sensor_factors(kind: &str, g: &Gauge, q: f64, fq: f64, enclosed: bool) -> (f64, f64) {
    let f = match kind {
        "touch" | "force" => g.force(1.0, 1.0),
        "torque" | "subtreeangmom" => g.force(2.0, 1.0),
        "accelerometer" | "velocimeter" | "rangefinder" | "distance" | "fromto" | "framepos"
        | "framelinvel" | "framelinacc" | "subtreecom" | "subtreelinvel" => g.shape(1.0, 0.0),
        "insidesite" if enclosed => g.shape(1.0, 0.0),
        "jointpos" | "jointvel" | "jointlimitpos" | "jointlimitvel" | "tendonpos" | "tendonvel"
        | "tendonlimitpos" | "tendonlimitvel" | "actuatorpos" | "actuatorvel" => fq,
        "actuatorfrc" | "jointactuatorfrc" | "jointlimitfrc" | "tendonactuatorfrc"
        | "tendonlimitfrc" => g.force(2.0 - q, 1.0),
        _ => 1.0,
    };
    let cutoff = if kind == "normal" {
        g.shape(1.0, 0.0)
    } else {
        f
    };
    (cutoff, f)
}

/// The mean of two gauges (`mjCGauge::Mean`).
pub(super) fn mean(a: &Gauge, b: &Gauge) -> Gauge {
    Gauge {
        shape: (a.shape * b.shape).sqrt(),
        length: (a.length * b.length).sqrt(),
        mass: (a.mass * b.mass).sqrt(),
        inertia: (a.inertia * b.inertia).sqrt(),
    }
}
