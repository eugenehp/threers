//! The geometry node editor ([`NodeEditor`]) in a browser: the same
//! editor as the desktop example and the iOS app, painted onto the page's
//! 2D canvas by threers-ui's canvas painter, the page passing it pointer,
//! wheel and key events. `web/geometry-nodes/rust-editor.html` hosts it;
//! the web build needs `UI=1` (the `ui` feature).

use super::*;
use crate::geometry_nodes::editor::{Mods, DEMO};
use crate::geometry_nodes::{NodeEditor, NodeTree};
use crate::ui::canvas::CanvasPainter;
use crate::ui::Ui;

#[wasm_bindgen]
pub struct WebNodeEditor {
    inner: NodeEditor,
}

fn mods(shift: bool, ctrl: bool, alt: bool, meta: bool) -> Mods {
    Mods {
        shift,
        ctrl,
        alt,
        meta,
    }
}

#[wasm_bindgen]
impl WebNodeEditor {
    /// An editor for a tree saved as JSON (with its `"editor"` places), or
    /// for the demo tree without one.
    #[wasm_bindgen(constructor)]
    pub fn new(json: Option<String>) -> Result<WebNodeEditor, JsValue> {
        let inner = match json {
            Some(src) => NodeEditor::load(&src).map_err(|e| JsValue::from_str(&e))?,
            None => NodeEditor::new(NodeTree::from_json(DEMO).map_err(|e| JsValue::from_str(&e))?),
        };
        Ok(Self { inner })
    }

    /// The canvas's size in CSS pixels.
    pub fn resize(&mut self, width: f32, height: f32) {
        self.inner.resize(width, height);
    }

    #[wasm_bindgen(js_name = pointerDown)]
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_down(
        &mut self,
        x: f32,
        y: f32,
        clicks: u32,
        shift: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
    ) {
        self.inner
            .pointer_down(x, y, clicks, mods(shift, ctrl, alt, meta));
    }

    #[wasm_bindgen(js_name = pointerMove)]
    pub fn pointer_move(&mut self, x: f32, y: f32) {
        self.inner.pointer_move(x, y);
    }

    #[wasm_bindgen(js_name = pointerUp)]
    pub fn pointer_up(&mut self, x: f32, y: f32) {
        self.inner.pointer_up(x, y);
    }

    /// A wheel event: panning, or zooming with ⌘ or Ctrl held (a trackpad
    /// pinch arrives as a Ctrl wheel).
    pub fn wheel(&mut self, dx: f32, dy: f32, x: f32, y: f32, ctrl: bool, meta: bool) {
        self.inner
            .wheel(dx, dy, x, y, mods(false, ctrl, false, meta));
    }

    pub fn pinch(&mut self, scale: f32, x: f32, y: f32) {
        self.inner.pinch(scale, x, y);
    }

    /// A key by `KeyboardEvent.key`, with the text it types. Whether the
    /// editor used it (so the page can keep the browser from doing so).
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        key: &str,
        text: Option<String>,
        shift: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
    ) -> bool {
        let m = mods(shift, ctrl, alt, meta);
        // ⌘S, ⌘R and the like are the page's.
        if (ctrl || meta)
            && !matches!(
                key.to_lowercase().as_str(),
                "z" | "y" | "c" | "v" | "d" | "j"
            )
        {
            return false;
        }
        self.inner.key(key, text.as_deref(), m);
        true
    }

    /// Whether the editor needs painting again.
    #[wasm_bindgen(js_name = needsRedraw)]
    pub fn needs_redraw(&mut self) -> bool {
        self.inner.needs_redraw()
    }

    /// Whether the tree changed since the last call: evaluate it then.
    #[wasm_bindgen(js_name = takeChanged)]
    pub fn take_changed(&mut self) -> bool {
        self.inner.take_changed()
    }

    /// The editor painted onto `ctx`, `dpr` canvas pixels to a CSS pixel.
    pub fn paint(&self, ctx: web_sys::CanvasRenderingContext2d, dpr: f32) {
        let [w, h] = self.inner.viewport;
        let mut ui = Ui::new();
        let root = ui.root();
        self.inner.build(&mut ui, root);
        let mut painter = CanvasPainter::new(ctx, dpr as f64);
        ui.layout(w, h, &mut painter);
        painter.begin((w * dpr) as u32, (h * dpr) as u32, dpr as f64);
        ui.paint(&mut painter);
        painter.finish();
    }

    /// The tree evaluated, realised into one geometry for a preview; the
    /// editor's times and failure come from this evaluation.
    pub fn evaluate(&mut self) -> Result<WebGeometry, JsValue> {
        let g = self.inner.evaluate().map_err(|e| JsValue::from_str(&e))?;
        Ok(WebGeometry {
            inner: Arc::new(
                crate::geometry_nodes::nodes::realize_instances(&g).to_buffer_geometry(),
            ),
        })
    }

    /// The tree as JSON, its node places with it.
    pub fn save(&self) -> String {
        self.inner.save()
    }
}
