//! Bindings for `crate::three_shim::curves`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use super::shapes::WebShapeCurvePath;
use crate::curves::shapes::Vec2d;
use crate::three_shim::curves::{shape_curve_of, CurveFields};

/// A JS curve object read through `Reflect`.
struct JsCurve<'a>(&'a JsValue);

use crate::three_shim::curves::{shape_curve_json, CurveJsonValue};

impl JsCurve<'_> {
    fn get(&self, key: &str) -> JsValue {
        js_sys::Reflect::get(self.0, &key.into()).unwrap_or(JsValue::UNDEFINED)
    }
}

/// `v.x`, `v.y`, `NaN` where they are not numbers (as a wasm `f64` takes them).
fn xy(v: &JsValue) -> Vec2d {
    let n = |k: &str| {
        js_sys::Reflect::get(v, &k.into())
            .ok()
            .and_then(|x| x.as_f64())
            .unwrap_or(f64::NAN)
    };
    Vec2d::new(n("x"), n("y"))
}

impl CurveFields for JsCurve<'_> {
    fn defined(&self, key: &str) -> bool {
        !self.get(key).is_undefined()
    }
    fn truthy(&self, key: &str) -> bool {
        self.get(key).is_truthy()
    }
    fn number(&self, key: &str) -> Option<f64> {
        let v = self.get(key);
        (!v.is_null_or_undefined()).then(|| v.as_f64().unwrap_or(f64::NAN))
    }
    fn vec2(&self, key: &str) -> Vec2d {
        xy(&self.get(key))
    }
    fn points_is_array(&self) -> bool {
        js_sys::Array::is_array(&self.get("points"))
    }
    fn points(&self) -> Vec<Vec2d> {
        self.get("points")
            .dyn_into::<js_sys::Array>()
            .map(|a| a.iter().map(|p| xy(&p)).collect())
            .unwrap_or_default()
    }
}

#[wasm_bindgen]
impl WebShapeCurvePath {
    /// `CurvePath.add(curve)` for any of the 2D curves three.js's `Path` is
    /// made of, read off the object's fields; a `TypeError` for anything else.
    #[wasm_bindgen(js_name = addCurveObject)]
    pub fn add_curve_object(&mut self, curve: &JsValue) -> Result<(), JsValue> {
        let c = shape_curve_of(&JsCurve(curve)).ok_or_else(|| {
            let ty = JsCurve(curve).get("type");
            let name = if ty.is_null_or_undefined() {
                curve
            } else {
                &ty
            };
            let name = name.as_string().unwrap_or_else(|| format!("{name:?}"));
            JsValue::from(js_sys::TypeError::new(&format!(
                "Path.add: unsupported curve {name}"
            )))
        })?;
        self.inner.add(c);
        Ok(())
    }

    /// A path through `points`, flattened `[x0, y0, …]`: `new Path(points)`.
    #[wasm_bindgen(js_name = fromPoints)]
    pub fn from_points(points: &[f64]) -> WebShapeCurvePath {
        let mut w = WebShapeCurvePath::new();
        w.set_from_points(points);
        w
    }

    /// Curve `i` as three.js's `toJSON` writes it (see [`shape_curve_json`]):
    /// `{ type, …fields }`, vectors as `[x, y]`.
    #[wasm_bindgen(js_name = curveJson)]
    pub fn curve_json(&self, i: usize) -> JsValue {
        let Some(c) = self.inner.curves.get(i) else {
            return JsValue::UNDEFINED;
        };
        let (ty, fields) = shape_curve_json(c);
        let xy = |v: &Vec2d| JsValue::from(js_sys::Array::of2(&v.x.into(), &v.y.into()));
        let out = js_sys::Object::new();
        let set = |k: &str, v: JsValue| {
            js_sys::Reflect::set(&out, &k.into(), &v).ok();
        };
        set("type", ty.into());
        for (k, v) in fields {
            set(
                k,
                match v {
                    CurveJsonValue::Number(n) => n.into(),
                    CurveJsonValue::Bool(b) => b.into(),
                    CurveJsonValue::Vector(v) => xy(&v),
                    CurveJsonValue::Points(ps) => {
                        ps.iter().map(xy).collect::<js_sys::Array>().into()
                    }
                },
            );
        }
        out.into()
    }
}
