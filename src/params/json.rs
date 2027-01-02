//! A parameter set as JSON.

use super::keys::{Ease, Extrapolate, Key, Keys};
use super::layers::{KeyLayer, KeyLayers, LayerMode};
use super::set::{error, ParamError, ParamSource, Params};
use super::value::ParamValue;
use crate::easing::Easing;
use crate::loaders::json::{self, Value};

/// Each type but numbers and bools is an object with one member, its name.
pub(super) fn value_to_json(v: ParamValue) -> Value {
    match v {
        ParamValue::Number(n) => Value::Number(n),
        ParamValue::Bool(b) => Value::Bool(b),
        _ => Value::object([(
            v.kind(),
            Value::Array(v.components().iter().map(|&c| Value::Number(c)).collect()),
        )]),
    }
}

pub(super) fn value_from_json(v: &Value) -> Result<ParamValue, String> {
    match v {
        Value::Number(n) => return Ok((*n).into()),
        Value::Bool(b) => return Ok((*b).into()),
        _ => {}
    }
    let of = |name: &str, n: usize| -> Option<Vec<f64>> {
        let c: Vec<f64> = v
            .get(name)?
            .as_array()?
            .iter()
            .map(Value::as_number)
            .collect::<Option<_>>()?;
        (c.len() == n).then_some(c)
    };
    if let Some(c) = of("vector", 3) {
        return Ok(ParamValue::Vector([c[0], c[1], c[2]]));
    }
    if let Some(c) = of("color", 3) {
        return Ok(ParamValue::Color([c[0], c[1], c[2]]));
    }
    if let Some(c) = of("rotation", 4) {
        return Ok(ParamValue::Rotation([c[0], c[1], c[2], c[3]]));
    }
    Err("a value is a number, a bool, or {\"vector\"}, {\"color\"} or {\"rotation\"} with its numbers".into())
}

pub(super) fn ease_to_json(e: Ease) -> Value {
    match e {
        Ease::Hold => Value::string("Hold"),
        Ease::Linear => Value::string("Linear"),
        Ease::Smooth => Value::string("Smooth"),
        Ease::Bezier(a, b, c, d) => Value::Array([a, b, c, d].map(Value::Number).to_vec()),
        Ease::Curve(e) => Value::string(format!("Curve.{e:?}")),
    }
}

fn ease_from_json(v: &Value) -> Result<Ease, String> {
    if let Some(a) = v.as_array() {
        let n: Vec<f64> = a.iter().filter_map(Value::as_number).collect();
        if let ([a, b, c, d], 4) = (&n[..], a.len()) {
            return Ok(Ease::Bezier(*a, *b, *c, *d));
        }
    }
    let named = |s: &str| {
        Some(match s {
            "Hold" => Ease::Hold,
            "Linear" => Ease::Linear,
            "Smooth" => Ease::Smooth,
            _ => {
                let curve = s.strip_prefix("Curve.")?;
                Ease::Curve(
                    Easing::ALL
                        .into_iter()
                        .find(|e| format!("{e:?}") == curve)?,
                )
            }
        })
    };
    v.as_str()
        .and_then(named)
        .ok_or_else(|| format!("{} is not an ease", v.to_json()))
}

const EXTRAPOLATE: [Extrapolate; 4] = [
    Extrapolate::Hold,
    Extrapolate::Repeat,
    Extrapolate::PingPong,
    Extrapolate::Offset,
];

fn extrapolate_from_json(v: Option<&Value>) -> Result<Extrapolate, String> {
    let Some(v) = v else {
        return Ok(Extrapolate::Hold);
    };
    EXTRAPOLATE
        .into_iter()
        .find(|e| v.as_str() == Some(&format!("{e:?}")))
        .ok_or_else(|| format!("{} is not a way to extrapolate", v.to_json()))
}

pub(super) fn keys_from_json(p: &Value, list: &Value) -> Result<Keys, String> {
    let mut keys = Keys::new()
        .before(extrapolate_from_json(p.get("before"))?)
        .after(extrapolate_from_json(p.get("after"))?);
    for k in list.as_array().ok_or("\"keys\" is not a list")? {
        keys.insert(Key {
            time: k
                .get("time")
                .and_then(Value::as_number)
                .ok_or("a key has no time")?,
            value: value_from_json(k.get("value").ok_or("a key has no value")?)?,
            ease: k.get("ease").map_or(Ok(Ease::Linear), ease_from_json)?,
        });
    }
    Ok(keys)
}

/// `keys`, and `before` and `after` where they are not held, put in `o`.
fn keys_to_json(k: &Keys, o: &mut std::collections::HashMap<String, Value>) {
    let keys = k.keys().iter().map(|k| {
        Value::object([
            ("time", Value::Number(k.time)),
            ("value", value_to_json(k.value)),
            ("ease", ease_to_json(k.ease)),
        ])
    });
    o.insert("keys".into(), Value::Array(keys.collect()));
    for (side, how) in [("before", k.before), ("after", k.after)] {
        if how != Extrapolate::Hold {
            o.insert(side.into(), Value::string(format!("{how:?}")));
        }
    }
}

fn keys_object(k: &Keys) -> Value {
    let mut v = Value::object([]);
    keys_to_json(k, v.as_object_mut().expect("made as an object"));
    v
}

fn keys_of(v: &Value) -> Result<Keys, String> {
    keys_from_json(v, v.get("keys").ok_or("there are no \"keys\"")?)
}

fn layers_to_json(l: &KeyLayers) -> Value {
    let over = l.layers().iter().map(|layer| {
        let mut v = keys_object(&layer.keys);
        let o = v.as_object_mut().expect("made as an object");
        o.insert("name".into(), Value::string(layer.name.clone()));
        o.insert("mode".into(), Value::string(format!("{:?}", layer.mode)));
        o.insert("weight".into(), Value::Number(layer.weight));
        if layer.muted {
            o.insert("muted".into(), Value::Bool(true));
        }
        if let Some(w) = &layer.weight_keys {
            o.insert("weight_keys".into(), keys_object(w));
        }
        v
    });
    Value::object([
        ("base", keys_object(&l.base)),
        ("over", Value::Array(over.collect())),
    ])
}

fn layers_from_json(v: &Value) -> Result<KeyLayers, String> {
    let mut out = KeyLayers::new(keys_of(
        v.get("base").ok_or("the layers have no \"base\"")?,
    )?);
    let over = v.get("over").and_then(Value::as_array);
    for layer in over.ok_or("the layers have no list \"over\"")? {
        let mode = match layer.get("mode").and_then(Value::as_str) {
            Some("Override") => LayerMode::Override,
            Some("Add") => LayerMode::Add,
            _ => return Err("a layer's mode is \"Override\" or \"Add\"".into()),
        };
        let name = layer.get("name").and_then(Value::as_str).unwrap_or("");
        let mut made = KeyLayer::new(name, keys_of(layer)?, mode);
        made.weight = (layer.get("weight").and_then(Value::as_number))
            .filter(|w| w.is_finite())
            .ok_or("a layer has no weight")?;
        made.muted = layer.get("muted").and_then(Value::as_bool).unwrap_or(false);
        made.weight_keys = layer.get("weight_keys").map(keys_of).transpose()?;
        out.push(made);
    }
    Ok(out)
}

impl Params {
    /// The set as JSON: `{"params": [...]}`, each with its `name`, one of
    /// `value`, `keys`, `expr`, `layers` or `driver`, and its `range` if it
    /// has one.
    pub fn to_json(&self) -> String {
        let list = self.names().map(|name| {
            let mut p = Value::object([("name", Value::string(name))]);
            let o = p.as_object_mut().expect("made as an object");
            match self.source(name) {
                Some(ParamSource::Constant(v)) => {
                    o.insert("value".into(), value_to_json(v));
                }
                Some(ParamSource::Expression(e)) => {
                    o.insert("expr".into(), Value::string(e));
                }
                Some(ParamSource::Keys(k)) => keys_to_json(k, o),
                Some(ParamSource::Layers(l)) => {
                    o.insert("layers".into(), layers_to_json(l));
                }
                Some(ParamSource::Driver {
                    driver,
                    inputs,
                    output,
                }) => {
                    let mut d = crate::rigging::driver_to_json("", driver);
                    let members = d.as_object_mut().expect("made as an object");
                    members.remove("name");
                    let inputs = inputs.iter().map(|i| Value::string(i.clone()));
                    members.insert("inputs".into(), Value::Array(inputs.collect()));
                    members.insert("output".into(), Value::Number(output as f64));
                    o.insert("driver".into(), d);
                }
                None => {}
            }
            if let Some((min, max)) = self.range(name) {
                // An open side is null: JSON has no infinity.
                let end = |v: f64| {
                    if v.is_finite() {
                        Value::Number(v)
                    } else {
                        Value::Null
                    }
                };
                o.insert("range".into(), Value::Array(vec![end(min), end(max)]));
            }
            p
        });
        Value::object([("params", Value::Array(list.collect()))]).to_json()
    }

    /// Reads what [`to_json`](Self::to_json) writes. Values are worked out
    /// at the next [`update`](Self::update).
    pub fn from_json(src: &str) -> Result<Self, ParamError> {
        let v = json::parse(src).map_err(|e| error("json", e))?;
        let list = v
            .get("params")
            .and_then(Value::as_array)
            .ok_or_else(|| error("json", "there is no list of \"params\""))?;
        let mut out = Params::new();
        for p in list {
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| error("json", "a parameter has no name"))?;
            if out.source(name).is_some() {
                return Err(error(name, "it is there twice"));
            }
            if let Some(v) = p.get("value") {
                out.set(name, value_from_json(v).map_err(|m| error(name, m))?)?;
            } else if let Some(list) = p.get("keys") {
                out.set_keys(name, keys_from_json(p, list).map_err(|m| error(name, m))?)?;
            } else if let Some(e) = p.get("expr").and_then(Value::as_str) {
                out.set_expr(name, e)?;
            } else if let Some(l) = p.get("layers") {
                out.set_layers(name, layers_from_json(l).map_err(|m| error(name, m))?)?;
            } else if let Some(d) = p.get("driver") {
                let (_, driver) =
                    crate::rigging::driver_from_json(d).map_err(|e| error(name, e.0))?;
                let inputs: Option<Vec<&str>> = (d.get("inputs").and_then(Value::as_array))
                    .and_then(|all| all.iter().map(Value::as_str).collect());
                let output = (d.get("output").and_then(Value::as_number))
                    .filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n < 1e9);
                let (Some(inputs), Some(output)) = (inputs, output) else {
                    return Err(error(name, "its driver has no inputs, or no output"));
                };
                out.set_driver(name, driver, &inputs, output as usize)?;
            } else {
                return Err(error(name, "it has no value, keys, expr, layers or driver"));
            }
            if let Some(r) = p.get("range") {
                let end = |i: usize, open: f64| match r.as_array()?.get(i)? {
                    Value::Null => Some(open),
                    v => v.as_number(),
                };
                let (Some(min), Some(max)) = (end(0, f64::NEG_INFINITY), end(1, f64::INFINITY))
                else {
                    return Err(error(name, "its range is not two numbers"));
                };
                out.set_range(name, min, max)?;
            }
        }
        Ok(out)
    }
}
