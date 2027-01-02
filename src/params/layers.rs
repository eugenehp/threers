//! Keys over keys: a change laid on an animation without touching it.

use super::keys::Keys;
use super::value::ParamValue;

/// What a layer does to what is under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayerMode {
    /// Takes its place.
    #[default]
    Override,
    /// Is added to it: numbers, vectors and colors summed, a rotation
    /// applied after it. A layer's keys are then offsets: nothing is zero,
    /// or no turn.
    Add,
}

/// One layer of a [`KeyLayers`].
#[derive(Debug, Clone, PartialEq)]
pub struct KeyLayer {
    pub name: String,
    pub keys: Keys,
    pub mode: LayerMode,
    /// How much of it is applied, 0 to 1.
    pub weight: f64,
    /// The weight over time, in place of `weight`: numbers, 0 to 1.
    pub weight_keys: Option<Keys>,
    /// Left out, as if it were not there.
    pub muted: bool,
}

impl KeyLayer {
    pub fn new(name: impl Into<String>, keys: Keys, mode: LayerMode) -> KeyLayer {
        KeyLayer {
            name: name.into(),
            keys,
            mode,
            weight: 1.0,
            weight_keys: None,
            muted: false,
        }
    }

    fn weight_at(&self, time: f64) -> f64 {
        let w = (self.weight_keys.as_ref())
            .and_then(|k| k.sample(time))
            .and_then(|v| v.components().first().copied())
            .unwrap_or(self.weight);
        if w.is_finite() {
            w.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// One value's keys with layers over them, applied from the first up.
///
/// A walk from motion capture stays as it is; a layer that adds a lean, or
/// one that takes a hand off to a door handle for a second, lies over it
/// and can be turned down, keyed in and out, muted or thrown away.
///
/// ```
/// use threers::params::{KeyLayer, KeyLayers, Keys, LayerMode};
///
/// let walk = Keys::new().key(0.0, 0.0).key(2.0, 10.0);
/// let mut layers = KeyLayers::new(walk);
/// layers.push(KeyLayer::new("hop", Keys::new().key(0.0, 0.0).key(1.0, 3.0).key(2.0, 0.0), LayerMode::Add));
/// assert_eq!(layers.sample(1.0), Some(8.0.into()));
/// layers.layers_mut()[0].weight = 0.5;
/// assert_eq!(layers.sample(1.0), Some(6.5.into()));
/// // As plain keys again, to give to `Params::set_keys`.
/// let flat = layers.flatten(0.0, 2.0, 30.0).reduced(1e-9);
/// assert_eq!(flat.keys().len(), 3);
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyLayers {
    pub base: Keys,
    layers: Vec<KeyLayer>,
}

impl KeyLayers {
    pub fn new(base: Keys) -> KeyLayers {
        KeyLayers {
            base,
            layers: Vec::new(),
        }
    }

    /// Adds a layer over those there, and returns its number.
    pub fn push(&mut self, layer: KeyLayer) -> usize {
        self.layers.push(layer);
        self.layers.len() - 1
    }

    pub fn remove(&mut self, layer: usize) -> Option<KeyLayer> {
        (layer < self.layers.len()).then(|| self.layers.remove(layer))
    }

    pub fn layers(&self) -> &[KeyLayer] {
        &self.layers
    }

    pub fn layers_mut(&mut self) -> &mut [KeyLayer] {
        &mut self.layers
    }

    /// The value at `time`. A layer without keys, or whose values are of
    /// another type than what is under it, is passed over; with no base
    /// keys the first layer that has any is what the rest lie on.
    pub fn sample(&self, time: f64) -> Option<ParamValue> {
        let mut now = self.base.sample(time);
        for layer in self.layers.iter().filter(|l| !l.muted) {
            let Some(over) = layer.keys.sample(time) else {
                continue;
            };
            let w = layer.weight_at(time);
            now = match now {
                None => Some(over),
                Some(under) => Some(match layer.mode {
                    LayerMode::Override => match under {
                        // A yes or no cannot be part one and part another.
                        ParamValue::Bool(_) => under.mix(&over, if w >= 0.5 { 1.0 } else { 0.0 }),
                        _ => under.mix(&over, w),
                    }
                    .unwrap_or(under),
                    LayerMode::Add => add(&under, &over, w).unwrap_or(under),
                }),
            };
        }
        now
    }

    /// Everything as one set of plain keys, read off at `rate` a second.
    /// Thin them with [`Keys::reduced`].
    pub fn flatten(&self, from: f64, to: f64, rate: f64) -> Keys {
        let mut out = Keys::bake(from, to, rate, |t| self.sample(t));
        (out.before, out.after) = (self.base.before, self.base.after);
        out
    }
}

fn add(under: &ParamValue, over: &ParamValue, w: f64) -> Option<ParamValue> {
    match (under, over) {
        (ParamValue::Bool(_), ParamValue::Bool(_)) => Some(if w >= 0.5 { *over } else { *under }),
        (ParamValue::Rotation(a), ParamValue::Rotation(_)) => {
            let none = ParamValue::Rotation([0.0, 0.0, 0.0, 1.0]);
            let ParamValue::Rotation(b) = none.mix(over, w)? else {
                return None;
            };
            // `b` after `a`.
            let [ax, ay, az, aw] = *a;
            let [bx, by, bz, bw] = b;
            Some(ParamValue::Rotation(super::value::normalized([
                bw * ax + bx * aw + by * az - bz * ay,
                bw * ay - bx * az + by * aw + bz * ax,
                bw * az + bx * ay - by * ax + bz * aw,
                bw * aw - bx * ax - by * ay - bz * az,
            ])))
        }
        _ if std::mem::discriminant(under) == std::mem::discriminant(over) => {
            let (a, b) = (under.components(), over.components());
            let mut c = [0.0; 4];
            for i in 0..a.len() {
                c[i] = a[i] + b[i] * w;
            }
            Some(under.with_components(&c))
        }
        _ => None,
    }
}
