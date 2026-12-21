//! Bindings split out of `wasm.rs` by area (see the `mod` list there):
//! geometry node trees ([`crate::geometry_nodes`]) evaluated from their
//! JSON, for the shim's `GeometryNodesGeometry`.

use super::*;
use crate::geometry_nodes::NodeTree;

#[wasm_bindgen]
impl WebGeometry {
    /// A geometry node tree, as `NodeTree::from_json` reads it, evaluated
    /// and realised into one geometry (instances made real, corners split
    /// where face attributes need it). Throws the tree's error — a missing
    /// node, an unknown type, a cycle — with the node it came from.
    #[wasm_bindgen(js_name = geometryNodes)]
    pub fn geometry_nodes(json: &str) -> Result<WebGeometry, JsValue> {
        let tree = NodeTree::from_json(json).map_err(|e| JsValue::from_str(&e))?;
        let geometry = tree.evaluate().map_err(|e| JsValue::from_str(&e))?;
        Ok(WebGeometry {
            inner: Arc::new(geometry.to_buffer_geometry()),
        })
    }
}

/// A geometry node tree run frame by frame: its Simulation zones keep
/// their state between [`step`](Self::step)s.
#[wasm_bindgen]
pub struct WebGeometryNodesSimulator {
    inner: crate::geometry_nodes::Simulator,
}

#[wasm_bindgen]
impl WebGeometryNodesSimulator {
    #[wasm_bindgen(constructor)]
    pub fn new(json: &str) -> Result<WebGeometryNodesSimulator, JsValue> {
        let tree = NodeTree::from_json(json).map_err(|e| JsValue::from_str(&e))?;
        Ok(Self {
            inner: tree.simulator(),
        })
    }

    /// One frame `dt` seconds on; the tree's result, realised.
    pub fn step(&mut self, dt: f32) -> Result<WebGeometry, JsValue> {
        let g = self.inner.step(dt).map_err(|e| JsValue::from_str(&e))?;
        Ok(WebGeometry {
            inner: Arc::new(g.to_buffer_geometry()),
        })
    }

    /// The result now, without stepping.
    pub fn current(&self) -> Result<WebGeometry, JsValue> {
        let g = self.inner.current().map_err(|e| JsValue::from_str(&e))?;
        Ok(WebGeometry {
            inner: Arc::new(g.to_buffer_geometry()),
        })
    }

    pub fn reset(&mut self) {
        self.inner.reset();
    }

    pub fn frame(&self) -> i32 {
        self.inner.frame()
    }
}
