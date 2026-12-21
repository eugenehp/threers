//! Bindings for `crate::three_shim::animation`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.
#![allow(non_snake_case)]

use super::animation::{WebAnimClip, WebAnimTrack};
use crate::animation::three::TrackValues;
use crate::three_shim::animation::*;
use js_sys::{Array, Float32Array, Float64Array, Function, Reflect, Uint8Array};
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

#[wasm_bindgen]
extern "C" {
    /// JS `String(v)`.
    #[wasm_bindgen(js_name = String)]
    fn js_string(v: &JsValue) -> String;
}

fn get(o: &JsValue, key: &str) -> JsValue {
    if o.is_object() || o.is_function() {
        Reflect::get(o, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

/// The method name `setInterpolation` takes for a constant, or undefined.
#[wasm_bindgen]
pub fn animInterpolantFactoryName(interpolation: f64) -> Option<String> {
    interpolant_factory_name(interpolation).map(str::to_owned)
}

/// `getInterpolation` from which factory method `createInterpolant` is.
#[wasm_bindgen]
pub fn animInterpolationOf(discrete: bool, linear: bool, smooth: bool) -> Option<u32> {
    interpolation_of(discrete, linear, smooth)
}

#[wasm_bindgen]
pub fn animValueSize(n_values: f64, n_times: f64) -> f64 {
    value_size(n_values, n_times)
}

/// `TrackModifier._encode`: descriptors as `[kinds: Uint8Array, params:
/// Float64Array]`, unknown kinds left out.
#[wasm_bindgen]
pub fn animEncodeTrackModifiers(modifiers: &JsValue) -> Array {
    let (mut kinds, mut params) = (Vec::new(), Vec::new());
    for m in Array::from(modifiers).iter() {
        let kind = get(&m, "kind").as_string().unwrap_or_default();
        let Some((code, fields)) = modifier_fields(&kind) else {
            continue;
        };
        kinds.push(code);
        for f in fields {
            params.push(if f.is_empty() {
                0.0
            } else {
                get(&m, f).as_f64().unwrap_or(f64::NAN)
            });
        }
    }
    Array::of2(
        &Uint8Array::from(&kinds[..]),
        &Float64Array::from(&params[..]),
    )
}

/// The index of the first of `items` whose `key` is `=== want`, or -1.
#[wasm_bindgen]
pub fn animFindIndexBy(items: &JsValue, key: &str, want: &JsValue) -> i32 {
    let values: Vec<JsValue> = Array::from(items).iter().map(|o| get(&o, key)).collect();
    find_by(&values, want).map_or(-1, |i| i as i32)
}

/// Some item's `item[key]` is not `===` `want` (a track overriding a method).
#[wasm_bindgen]
pub fn animAnyUnlike(items: &JsValue, key: &str, want: &JsValue) -> bool {
    let values: Vec<JsValue> = Array::from(items).iter().map(|o| get(&o, key)).collect();
    find_unlike(&values, want).is_some()
}

/// `AnimationUtils.sortedArray`: the source index of each result slot.
#[wasm_bindgen]
pub fn animSortedSourceIndices(n_values: usize, stride: usize, order: &[u32]) -> Vec<u32> {
    sorted_source_indices(n_values, stride, order)
}

/// `AnimationUtils.flattenJSON`: pushes the times and values of the keys that
/// have `prop`, from the first such key, as three.js does (arrays spread,
/// objects through their `toArray`, anything else as is).
#[wasm_bindgen]
pub fn animFlattenJSON(
    keys: &JsValue,
    times: &Array,
    values: &Array,
    prop: &str,
) -> Result<(), JsValue> {
    let keys = Array::from(keys);
    let mut spread = None;
    for key in keys.iter() {
        let value = get(&key, prop);
        if value.is_undefined() {
            continue;
        }
        let to_array = get(&value, "toArray");
        let first = *spread.get_or_insert(if Array::is_array(&value) {
            0
        } else if to_array.is_function() {
            1
        } else {
            2
        });
        times.push(&get(&key, "time"));
        match first {
            0 => Array::from(&value).iter().for_each(|v| {
                values.push(&v);
            }),
            1 => {
                let f: Function = to_array.unchecked_into();
                f.call2(&value, values, &JsValue::from(values.length()))?;
            }
            _ => {
                values.push(&value);
            }
        }
    }
    Ok(())
}

/// The action ids JS holds that the mixer no longer caches.
#[wasm_bindgen]
pub fn animUncachedIds(held: &[f64], cached: &[f64]) -> Vec<f64> {
    uncached_ids(held, cached)
}

thread_local! {
    static ANIM_NEXT_KEY: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
}

/// A new number for an object the mixers address (each numbered once).
#[wasm_bindgen]
pub fn animNewNodeKey() -> u32 {
    ANIM_NEXT_KEY.with(|k| {
        let key = k.get();
        k.set(key + 1);
        key
    })
}

/// The properties `PropertyBinding.bind` follows for `objectName` from a
/// node with `facts` (see `NodeFacts`); empty when it cannot bind.
#[wasm_bindgen]
pub fn animObjectPath(object_name: &str, facts: &[u8]) -> Vec<String> {
    object_path(object_name, NodeFacts::of(facts)).unwrap_or_default()
}

/// The error three.js reports when `animObjectPath` is empty.
#[wasm_bindgen]
pub fn animObjectError(object_name: &str, facts: &[u8]) -> Option<String> {
    object_path(object_name, NodeFacts::of(facts))
        .err()
        .map(str::to_string)
}

#[wasm_bindgen]
pub fn animVersionKey(
    has_needs_update: bool,
    has_matrix_world_needs_update: bool,
) -> Option<String> {
    version_key(has_needs_update, has_matrix_world_needs_update).map(str::to_string)
}

#[wasm_bindgen]
pub fn animCopyCount(a: f64, b: f64) -> f64 {
    copy_count(a, b)
}

#[wasm_bindgen]
pub fn animArrayWidth(len: f64) -> f64 {
    array_width(len)
}

/// `takeAnimationWrites()`'s records as `[targets, starts, counts]`.
#[wasm_bindgen]
pub fn animWriteRecords(w: &[f64]) -> Array {
    let (t, s, c) = write_records(w);
    Array::of3(
        &Float64Array::from(&t[..]),
        &js_sys::Uint32Array::from(&s[..]),
        &js_sys::Uint32Array::from(&c[..]),
    )
}

/// `[a, b, a, b, …]` as `[[a…], [b…]]`.
#[wasm_bindgen]
pub fn animSplitPairs(list: &Array) -> Array {
    let items: Vec<JsValue> = list.iter().collect();
    let (a, b) = split_pairs(&items);
    Array::of2(
        &a.into_iter().collect::<Array>(),
        &b.into_iter().collect::<Array>(),
    )
}

/// Whether arrays `a` and `b` hold the same items (`===`), one by one.
#[wasm_bindgen]
pub fn animSameItems(a: &Array, b: &Array) -> bool {
    same_items(&a.iter().collect::<Vec<_>>(), &b.iter().collect::<Vec<_>>())
}

#[wasm_bindgen]
impl WebAnimTrack {
    /// A track from a JS track's arrays: `values` numbers for numeric types
    /// (any array-like, coerced as `Number`), truthiness for `bool`, `String`
    /// for `string`.
    #[wasm_bindgen(js_name = fromJs)]
    pub fn from_js(
        type_name: &str,
        name: &str,
        times: Vec<f32>,
        values: &JsValue,
        interpolation: u32,
    ) -> Result<WebAnimTrack, JsValue> {
        let (mut floats, mut bools, mut strings) = (None, None, None);
        match TrackStorage::of(type_name) {
            TrackStorage::Numeric => floats = Some(Float32Array::new(values).to_vec()),
            TrackStorage::Bool => {
                bools = Some(
                    Array::from(values)
                        .iter()
                        .map(|v| v.is_truthy() as u8)
                        .collect(),
                )
            }
            TrackStorage::String => {
                strings = Some(Array::from(values).iter().map(|v| js_string(&v)).collect())
            }
        }
        WebAnimTrack::new(
            type_name,
            name,
            times,
            floats,
            bools,
            strings,
            interpolation,
        )
    }

    /// The values as the JS track class keeps them: a `Float32Array`, or an
    /// array of booleans or strings.
    #[wasm_bindgen(getter, js_name = jsValues)]
    pub fn js_values(&self) -> JsValue {
        match &self.inner.values {
            TrackValues::Bool(b) => b
                .iter()
                .map(|&x| JsValue::from_bool(x))
                .collect::<Array>()
                .into(),
            TrackValues::String(s) => s
                .iter()
                .map(|x| JsValue::from_str(x))
                .collect::<Array>()
                .into(),
            _ => Float32Array::from(&self.values()[..]).into(),
        }
    }
}

#[wasm_bindgen]
impl WebAnimClip {
    /// `AnimationClip.trim`: every track trimmed to `[0, duration]`.
    #[wasm_bindgen(js_name = trimTracks)]
    pub fn trim_tracks(&mut self) {
        Arc::make_mut(&mut self.inner).trim();
    }
    /// `AnimationClip.optimize`.
    #[wasm_bindgen(js_name = optimizeTracks)]
    pub fn optimize_tracks(&mut self) {
        Arc::make_mut(&mut self.inner).optimize();
    }
    /// `AnimationClip.validate`.
    #[wasm_bindgen(js_name = validateTracks)]
    pub fn validate_tracks(&self) -> bool {
        self.inner.validate()
    }
}
