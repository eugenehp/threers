//! The whiteboard example in the browser: the same board
//! (`examples/whiteboard_app.inc`, included as it is), drawn on the CPU into
//! threers' [`Overlay`] and put on a 2D canvas.
//!
//! ```text
//! web/whiteboard/build.sh            # then SERVE=1 to serve web/ on :8787
//! ```
//!
//! The page owns the event loop: it hands pointer, key, wheel and pinch
//! input to a [`Board`], asks it to [`render`](Board::render) on the next
//! animation frame, keeps the board in `localStorage` whenever its
//! [`generation`](Board::generation) changes, and turns what
//! [`take_download`](Board::take_download) returns into a download.

#![allow(dead_code)]

include!("../../../examples/whiteboard_app.inc");

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen::Clamped;
    use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};

    /// The face text is drawn in: a browser has no font files to read.
    #[wasm_bindgen]
    pub fn set_font(bytes: &[u8]) -> Result<(), JsValue> {
        threers::captions::CaptionFont::set_ui(bytes).map_err(|e| JsValue::from_str(&format!("{e:?}")))
    }

    #[wasm_bindgen]
    pub struct Board {
        app: App,
        overlay: Overlay,
        context: CanvasRenderingContext2d,
    }

    fn mods(shift: bool, control: bool, alt: bool, meta: bool) -> Mods {
        Mods { shift, control, alt, meta }
    }

    #[wasm_bindgen]
    impl Board {
        /// A board on `canvas`, its size in device pixels and `scale` of them
        /// to the CSS pixel, from `saved` (a board file's text) if that
        /// reads, else the demo board.
        #[wasm_bindgen(constructor)]
        pub fn new(canvas: HtmlCanvasElement, scale: f32, seed: f64, saved: Option<String>) -> Result<Board, JsValue> {
            let context: CanvasRenderingContext2d = canvas
                .get_context("2d")?
                .ok_or("no 2d context")?
                .dyn_into()?;
            let (width, height) = (canvas.width().max(1), canvas.height().max(1));
            let mut app = App::new("whiteboard.board", seed.to_bits());
            app.view.sf = scale;
            app.size = (width, height);
            match saved.as_deref().map(load_text) {
                Some(Ok(elements)) if !elements.is_empty() => app.set_elements(elements),
                _ => app.demo(),
            }
            app.centre_on_content();
            Ok(Board {
                app,
                overlay: Overlay::new(width, height),
                context,
            })
        }

        pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
            let (width, height) = (width.max(1), height.max(1));
            self.app.size = (width, height);
            self.app.view.sf = scale;
            self.overlay.resize(width, height);
        }

        pub fn pointer_down(&mut self, x: f32, y: f32, clicks: u32, shift: bool, control: bool, alt: bool, meta: bool) {
            self.app.pointer = Vector2::new(x, y);
            self.app.event(&Input::Press {
                x,
                y,
                clicks,
                mods: mods(shift, control, alt, meta),
            });
        }

        pub fn pointer_move(&mut self, x: f32, y: f32) {
            self.app.pointer = Vector2::new(x, y);
            self.app.event(&Input::Move { x, y });
        }

        pub fn pointer_up(&mut self, x: f32, y: f32) {
            self.app.event(&Input::Release { x, y });
        }

        pub fn key(&mut self, key: String, text: Option<String>, shift: bool, control: bool, alt: bool, meta: bool) {
            self.app.event(&Input::Key {
                key,
                text,
                mods: mods(shift, control, alt, meta),
            });
        }

        pub fn wheel(&mut self, dx: f32, dy: f32) {
            self.app.event(&Input::Wheel { dx, dy });
        }

        pub fn pinch(&mut self, scale: f32, x: f32, y: f32) {
            self.app.event(&Input::Pinch { scale, x, y });
        }

        /// Draw the board as it is at `now` seconds onto the canvas.
        pub fn render(&mut self, now: f32) -> Result<(), JsValue> {
            self.app.now = now;
            self.overlay.clear();
            self.app.draw(&mut self.overlay);
            let (width, height) = self.overlay.size();
            let image = ImageData::new_with_u8_clamped_array_and_sh(Clamped(self.overlay.pixels()), width, height)?;
            self.context.put_image_data(&image, 0.0, 0.0)
        }

        /// Seconds until the board looks different without input, if it will.
        pub fn redraw_after(&self) -> Option<f32> {
            self.app.redraw_after()
        }

        /// The CSS cursor for where the pointer is.
        pub fn cursor(&self) -> String {
            match self.app.cursor() {
                Pointer::Default => "default",
                Pointer::Text => "text",
                Pointer::Hand => "pointer",
            }
            .into()
        }

        /// Whether text is being typed (the page then leaves every key to it).
        pub fn editing(&self) -> bool {
            self.app.editing.is_some()
        }

        /// Bumped each time the board changes.
        pub fn generation(&self) -> f64 {
            self.app.generation as f64
        }

        /// The board as its file's text.
        pub fn board_text(&self) -> String {
            save_text(&self.app.elements)
        }

        /// A file the board saved or exported, as `[name, bytes]`.
        pub fn take_download(&mut self) -> Option<js_sys::Array> {
            if self.app.outbox.is_empty() {
                return None;
            }
            let (name, bytes) = self.app.outbox.remove(0);
            self.app.say(format!("downloaded {name}"));
            let out = js_sys::Array::new();
            out.push(&JsValue::from_str(&name));
            out.push(&js_sys::Uint8Array::from(&bytes[..]));
            Some(out)
        }

        /// Open a board file, or a PNG this exported.
        pub fn load(&mut self, name: &str, bytes: &[u8]) -> Result<(), JsValue> {
            let elements = load_bytes(name, bytes).map_err(|e| JsValue::from_str(&e))?;
            self.app.set_elements(elements);
            self.app.name = if name.to_lowercase().ends_with(".png") {
                format!("{}.board", &name[..name.len() - 4])
            } else {
                name.to_string()
            };
            self.app.centre_on_content();
            self.app.say(format!("opened {name}"));
            Ok(())
        }

        /// Start again from the demo board.
        pub fn reset(&mut self) {
            self.app.set_elements(Vec::new());
            self.app.demo();
            self.app.centre_on_content();
        }
    }
}
