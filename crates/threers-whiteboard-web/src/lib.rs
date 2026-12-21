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
//!
//! On a phone the page does the two-finger pan and pinch itself (calling off
//! a one-finger gesture with [`cancel`](Board::cancel)), and types through a
//! hidden text field kept in step with [`editing_text`](Board::editing_text)
//! and [`set_editing_text`](Board::set_editing_text), so the soft keyboard
//! and input methods work.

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
        threers::captions::CaptionFont::set_ui(bytes)
            .map_err(|e| JsValue::from_str(&format!("{e:?}")))
    }

    /// The bold of that face: drawn for bold text instead of the regular
    /// made heavier.
    #[wasm_bindgen]
    pub fn set_font_bold(bytes: &[u8]) -> Result<(), JsValue> {
        threers::captions::CaptionFont::set_ui_style(true, false, bytes)
            .map_err(|e| JsValue::from_str(&format!("{e:?}")))
    }

    /// One thing the board drew: its id, a key for its state, and the
    /// pixels it can reach.
    type Drawn = (u64, u64, [f32; 4]);

    #[wasm_bindgen]
    pub struct Board {
        app: App,
        overlay: Overlay,
        context: CanvasRenderingContext2d,
        /// The interface, on a canvas of its own over the board's, so the
        /// page can move the board alone with a CSS transform mid-gesture.
        ui: Overlay,
        ui_context: CanvasRenderingContext2d,
        /// The interface as last drawn, by its [`App::ui_key`].
        ui_drawn: Option<u64>,
        /// The board as last drawn, by [`App::board_frame`]: a drag redraws
        /// and uploads only the rectangle it changed.
        board_drawn: Option<(u64, Vec<Drawn>)>,
        /// A drag on layers: what is dragged, painted once on a canvas the
        /// page moves, and the arrows that follow it, drawn on one of their
        /// own between that and the board.
        lift: Overlay,
        lift_canvas: HtmlCanvasElement,
        lift_context: CanvasRenderingContext2d,
        live: Overlay,
        live_context: CanvasRenderingContext2d,
        /// The live canvas's drawn rectangle, to clear on the next move.
        live_drawn: Option<[f32; 4]>,
        /// Where what was lifted, and what follows it, were when lifted.
        lift_area: Option<[f32; 4]>,
    }

    impl Board {
        /// Draw the board's `rect` again, in the pass set, and send it.
        fn redraw_board_in(&mut self, rect: [f32; 4]) -> Result<(), JsValue> {
            let pass = std::mem::replace(&mut self.app.pass, Pass::All);
            let Some((x0, y0, x1, y1)) = pixel_rect(rect, self.overlay.size()) else {
                return Ok(());
            };
            self.overlay.set_window(Some((x0, y0, x1, y1)));
            self.app.clip = Some([x0 as f32, y0 as f32, x1 as f32, y1 as f32]);
            self.app.pass = pass;
            self.app.draw_board(&mut self.overlay);
            self.app.pass = Pass::All;
            self.app.clip = None;
            self.overlay.set_window(None);
            put_rect(&self.context, &self.overlay, x0, y0, x1, y1)
        }
    }

    fn union_rect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    }

    /// `rect` rounded out to whole pixels and cut to a canvas of `size`;
    /// `None` if nothing is left.
    fn pixel_rect(rect: [f32; 4], (width, height): (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        let x0 = (rect[0].floor().max(0.0) as u32).min(width);
        let y0 = (rect[1].floor().max(0.0) as u32).min(height);
        let x1 = (rect[2].ceil().max(0.0) as u32).min(width);
        let y1 = (rect[3].ceil().max(0.0) as u32).min(height);
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    /// The rectangle covering every entry of `now` that is not in `before`
    /// as it was, and every one of `before` that is not in `now`; `None`
    /// when nothing changed.
    fn changed(before: &[Drawn], now: &[Drawn]) -> Option<[f32; 4]> {
        let was: std::collections::HashMap<u64, (u64, [f32; 4])> = before
            .iter()
            .map(|&(id, key, rect)| (id, (key, rect)))
            .collect();
        let is: std::collections::HashSet<u64> = now.iter().map(|e| e.0).collect();
        let mut out: Option<[f32; 4]> = None;
        let mut add = |r: [f32; 4]| {
            out = Some(match out {
                None => r,
                Some(o) => [
                    o[0].min(r[0]),
                    o[1].min(r[1]),
                    o[2].max(r[2]),
                    o[3].max(r[3]),
                ],
            });
        };
        for &(id, key, rect) in now {
            match was.get(&id) {
                Some(&(k, r)) if k == key && r == rect => {}
                Some(&(_, r)) => {
                    add(r);
                    add(rect);
                }
                None => add(rect),
            }
        }
        for &(id, _, rect) in before {
            if !is.contains(&id) {
                add(rect);
            }
        }
        out
    }

    /// Put the overlay's pixels `x0..x1 × y0..y1` on the canvas, copying only those.
    fn put_rect(
        context: &CanvasRenderingContext2d,
        overlay: &Overlay,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
    ) -> Result<(), JsValue> {
        let (width, _) = overlay.size();
        let (w, h) = (x1 - x0, y1 - y0);
        let pixels = overlay.pixels();
        let mut rect = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..y1 {
            let row = ((y * width + x0) * 4) as usize;
            rect.extend_from_slice(&pixels[row..row + (w * 4) as usize]);
        }
        let image = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&rect), w, h)?;
        context.put_image_data(&image, x0 as f64, y0 as f64)
    }

    /// Character `index` of `text` in UTF-16 units.
    fn utf16_at(text: &str, index: usize) -> u32 {
        text.chars().take(index).map(char::len_utf16).sum::<usize>() as u32
    }

    fn put(context: &CanvasRenderingContext2d, overlay: &Overlay) -> Result<(), JsValue> {
        let (width, height) = overlay.size();
        let image =
            ImageData::new_with_u8_clamped_array_and_sh(Clamped(overlay.pixels()), width, height)?;
        context.put_image_data(&image, 0.0, 0.0)
    }

    fn mods(shift: bool, control: bool, alt: bool, meta: bool) -> Mods {
        Mods {
            shift,
            control,
            alt,
            meta,
        }
    }

    #[wasm_bindgen]
    impl Board {
        /// A board on `canvas` with its interface on `ui_canvas` over it,
        /// both the same size in device pixels and `scale` of them to the CSS
        /// pixel, from `saved` (a board file's text) if that reads, else the
        /// demo board.
        #[wasm_bindgen(constructor)]
        pub fn new(
            canvas: HtmlCanvasElement,
            ui_canvas: HtmlCanvasElement,
            live_canvas: HtmlCanvasElement,
            lift_canvas: HtmlCanvasElement,
            scale: f32,
            seed: f64,
            saved: Option<String>,
        ) -> Result<Board, JsValue> {
            let context_of = |c: &HtmlCanvasElement| -> Result<CanvasRenderingContext2d, JsValue> {
                c.get_context("2d")?
                    .ok_or("no 2d context")?
                    .dyn_into()
                    .map_err(Into::into)
            };
            let (context, ui_context) = (context_of(&canvas)?, context_of(&ui_canvas)?);
            let (live_context, lift_context) =
                (context_of(&live_canvas)?, context_of(&lift_canvas)?);
            let (width, height) = (canvas.width().max(1), canvas.height().max(1));
            let mut app = App::new("whiteboard.board", seed.to_bits());
            app.can_open = true;
            // Cut, copy and paste go through the browser's clipboard.
            app.host_clipboard = true;
            // Opaque, so a rectangle drawn again starts from paper.
            app.paints_paper = true;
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
                ui: Overlay::new(width, height),
                ui_context,
                ui_drawn: None,
                board_drawn: None,
                lift: Overlay::new(1, 1),
                lift_canvas,
                lift_context,
                live: Overlay::new(width, height),
                live_context,
                live_drawn: None,
                lift_area: None,
            })
        }

        pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
            let (width, height) = (width.max(1), height.max(1));
            self.app.size = (width, height);
            self.app.view.sf = scale;
            self.overlay.resize(width, height);
            self.ui.resize(width, height);
            self.ui_drawn = None;
            self.board_drawn = None;
            self.live.resize(width, height);
        }

        pub fn pointer_down(
            &mut self,
            x: f32,
            y: f32,
            clicks: u32,
            shift: bool,
            control: bool,
            alt: bool,
            meta: bool,
        ) {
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

        /// Whether the presses that follow come from a finger.
        pub fn set_touch(&mut self, touch: bool) {
            self.app.touch = touch;
        }

        /// Whether the press just made drags the view (the hand tool): the
        /// page then [`cancel`](Self::cancel)s it and pans with a transform.
        pub fn panning(&self) -> bool {
            self.app.panning()
        }

        /// Call off the gesture under way: a second finger came down.
        pub fn cancel(&mut self) {
            self.app.event(&Input::Cancel);
        }

        /// The text being typed, if any.
        pub fn editing_text(&self) -> Option<String> {
            self.app.editing_text().map(|(text, ..)| text)
        }

        /// The selection's moving end in the text being typed, in UTF-16
        /// units as a text field counts.
        pub fn editing_caret(&self) -> u32 {
            self.app
                .editing_text()
                .map_or(0, |(text, _, caret)| utf16_at(&text, caret))
        }

        /// The selection's fixed end, likewise.
        pub fn editing_anchor(&self) -> u32 {
            self.app
                .editing_text()
                .map_or(0, |(text, anchor, _)| utf16_at(&text, anchor))
        }

        /// Replace the text being typed with a text field's, and its
        /// selection, in UTF-16 units.
        pub fn set_editing_text(&mut self, text: &str, anchor: u32, caret: u32) {
            let chars = |units: u32| {
                let mut n = 0;
                text.chars()
                    .take_while(|c| {
                        n += c.len_utf16();
                        n <= units as usize
                    })
                    .count()
            };
            self.app.set_editing_text(text, chars(anchor), chars(caret));
        }

        /// Where the text being typed is, `[x, y, w, h]` in device pixels,
        /// with the shape it labels and some room: the page lays its text
        /// field over it, so taps there land on the field.
        pub fn editing_box(&self) -> Vec<f32> {
            let Some(edit) = &self.app.editing else {
                return Vec::new();
            };
            let Some(el) = self.app.get(edit.id) else {
                return Vec::new();
            };
            let view = self.app.view;
            let (mut lo, mut hi) = el.bounds();
            if let Some(c) = el.container.and_then(|c| self.app.get(c)) {
                let (a, b) = c.bounds();
                (lo, hi) = (
                    Vector2::new(lo.x.min(a.x), lo.y.min(a.y)),
                    Vector2::new(hi.x.max(b.x), hi.y.max(b.y)),
                );
            }
            let pad = 12.0 * view.sf;
            let (a, b) = (view.to_screen(lo), view.to_screen(hi));
            vec![
                a.x - pad,
                a.y - pad,
                b.x - a.x + 2.0 * pad,
                b.y - a.y + 2.0 * pad,
            ]
        }

        /// The time, in the seconds [`render`](Self::render) is given, of
        /// the input about to come (a finger's taps are timed).
        pub fn set_now(&mut self, now: f32) {
            self.app.now = now;
        }

        /// Text cut or copied, for the page to put on the clipboard.
        pub fn take_clipboard(&mut self) -> Option<String> {
            self.app.clipboard_out.take()
        }

        /// Whether Paste was chosen: the page reads the clipboard and
        /// [`paste`](Self::paste)s it.
        pub fn take_paste_request(&mut self) -> bool {
            std::mem::take(&mut self.app.paste_requested)
        }

        /// Text from the clipboard, into the text being typed.
        pub fn paste(&mut self, text: &str) {
            self.app.paste(text);
        }

        /// The view as `[x, y, zoom]`: the board point at the canvas's
        /// top-left, and points of the board to the CSS pixel.
        pub fn view(&self) -> Vec<f32> {
            let v = self.app.view;
            vec![v.scroll.x, v.scroll.y, v.zoom]
        }

        /// The file of the font sans is drawn in (the one [`set_font`]
        /// was given), for the exports to carry.
        pub fn set_sans_file(&mut self, bytes: &[u8], bold: Option<Vec<u8>>) {
            self.app.set_sans_file(bytes, bold.as_deref());
        }

        /// The fonts the board's texts are set in that it has not been
        /// given: `"serif"`, `"mono"`, `"hand"`, for the page to fetch and
        /// [`set_face`](Self::set_face).
        pub fn wanted_faces(&self) -> Vec<String> {
            self.app
                .wanted_faces()
                .into_iter()
                .map(|f| f.name())
                .collect()
        }

        /// Katagami's CJK fonts the board's texts need and it has not been
        /// given (`"cjk-sc"`, `"cjk-tc"`, `"cjk-jp"`, `"cjk-kr"`): for the
        /// page to fetch and [`set_cjk`](Self::set_cjk).
        pub fn wanted_cjk(&self) -> Vec<String> {
            self.app
                .wanted_cjk()
                .into_iter()
                .map(|c| c.name().to_string())
                .collect()
        }

        /// A CJK font, from its file: every family falls back to it.
        pub fn set_cjk(&mut self, name: &str, bytes: &[u8]) -> Result<(), JsValue> {
            let cjk = Cjk::parse(name).ok_or_else(|| JsValue::from_str("no such CJK font"))?;
            self.app
                .set_cjk(cjk, bytes)
                .map_err(|e| JsValue::from_str(&e))
        }

        /// Snapping: to the grid (shown), and to angles.
        pub fn grid(&self) -> bool {
            self.app.grid
        }

        pub fn set_grid(&mut self, on: bool) {
            self.app.grid = on;
        }

        pub fn snap_angles(&self) -> bool {
            self.app.snap_angles
        }

        pub fn set_snap_angles(&mut self, on: bool) {
            self.app.snap_angles = on;
        }

        /// Which forms Chinese characters take: `"cjk-sc"` and the rest.
        pub fn han(&self) -> String {
            self.app.han.name().into()
        }

        pub fn set_han(&mut self, name: &str) {
            if let Some(c) = Cjk::parse(name) {
                self.app.set_han(c);
            }
        }

        /// The families some italic text is set in, for the page to fetch
        /// their italic files (only then: they are as large as the upright).
        pub fn italic_families(&self) -> Vec<String> {
            self.app
                .italic_families()
                .into_iter()
                .map(|f| f.name())
                .collect()
        }

        /// Set `family`'s texts in this font: a `.ttf`, and its italic if
        /// it has one apart (a variable font's carries every weight).
        pub fn set_face(
            &mut self,
            family: &str,
            upright: &[u8],
            italic: Option<Vec<u8>>,
        ) -> Result<(), JsValue> {
            let family =
                Family::parse(family).ok_or_else(|| JsValue::from_str("no such family"))?;
            // (kept, so the exports carry it)
            self.app
                .set_face_files(family, upright, italic.as_deref())
                .map_err(|e| JsValue::from_str(&e))
        }

        /// Add a font someone uploaded, named after its file: a TrueType font
        /// (`.ttf`, or a collection's first face). With `apply`, the text
        /// being typed or selected (and texts to come) take it. Returns the
        /// name it goes by, which a board file holds.
        pub fn add_font(
            &mut self,
            file_name: &str,
            bytes: &[u8],
            apply: bool,
        ) -> Result<String, JsValue> {
            let stem = file_name
                .rsplit_once('.')
                .map_or(file_name, |(stem, _)| stem);
            self.app
                .add_font(stem, bytes, apply)
                .map(Family::label)
                .map_err(|e| JsValue::from_str(&format!("{file_name}: {e}")))
        }

        /// Whether Upload font… (or the Font row's "+") was picked since the
        /// last call: the page shows its file picker, from a press let go.
        pub fn take_font_request(&mut self) -> bool {
            std::mem::take(&mut self.app.font_requested)
        }

        /// Put a picture (a PNG's or a JPEG's file) on the board, its middle
        /// at `(x, y)` in device pixels, or the view's middle where either is
        /// negative.
        pub fn add_image(&mut self, bytes: &[u8], x: f32, y: f32) -> Result<(), JsValue> {
            let screen = if x < 0.0 || y < 0.0 {
                self.app.centre()
            } else {
                Vector2::new(x, y)
            };
            let at = self.app.view.to_board(screen);
            self.app
                .add_image(bytes, at)
                .map(|_| ())
                .map_err(|e| JsValue::from_str(&e))
        }

        /// A file dropped at `(x, y)` (device pixels): a board opens (its
        /// file, or a PNG, SVG or PDF this exported); a picture goes there.
        pub fn drop_file(
            &mut self,
            name: &str,
            bytes: &[u8],
            x: f32,
            y: f32,
        ) -> Result<(), JsValue> {
            self.app
                .drop_file(name, bytes, Vector2::new(x, y))
                .map_err(|e| JsValue::from_str(&format!("{name}: {e}")))
        }

        /// The selection as a board's text, for the clipboard (the page's
        /// copy event); with `cut`, the selection deleted too.
        pub fn copy_selection(&mut self, cut: bool) -> Option<String> {
            if cut {
                self.app.cut_selection()
            } else {
                self.app.copy_selection()
            }
        }

        /// Text from the clipboard at `(x, y)` (device pixels; where the
        /// pointer is where either is negative): a board's elements, or a
        /// text of it. Whether anything went on.
        pub fn paste_text(&mut self, text: &str, x: f32, y: f32) -> bool {
            let at = (x >= 0.0 && y >= 0.0).then(|| self.app.view.to_board(Vector2::new(x, y)));
            self.app.paste_text(text, at)
        }

        /// Whether a file is a board (to open, not to put on it as a picture).
        pub fn is_board_file(&self, name: &str, bytes: &[u8]) -> bool {
            let lower = name.to_lowercase();
            lower.ends_with(".board")
                || lower.ends_with(".svg")
                || lower.ends_with(".pdf")
                || (bytes.starts_with(b"\x89PNG") && png_text(bytes, PNG_KEY).is_some())
        }

        /// Whether Insert image… was picked since the last call: the page
        /// shows its file picker, from a press let go.
        pub fn take_image_request(&mut self) -> bool {
            std::mem::take(&mut self.app.image_requested)
        }

        /// The theme picked: `"system"`, `"light"` or `"dark"`.
        pub fn theme(&self) -> String {
            self.app.theme.name().into()
        }

        /// Pick a theme by its name; an unknown name changes nothing.
        pub fn set_theme(&mut self, name: &str) {
            if let Some(t) = Theme::parse(name) {
                self.app.theme = t;
            }
        }

        /// Whether the system shows things dark (`prefers-color-scheme`).
        pub fn set_system_dark(&mut self, dark: bool) {
            self.app.system_dark = dark;
        }

        /// The paper's colour as CSS, for the page behind the canvas.
        pub fn paper(&self) -> String {
            format!("#{:06x}", self.app.palette().paper)
        }

        /// Whether Open… was picked since the last call: the page shows its
        /// file picker (from a pointer-up, which a browser lets open one).
        pub fn take_open_request(&mut self) -> bool {
            std::mem::take(&mut self.app.open_requested)
        }

        pub fn key(
            &mut self,
            key: String,
            text: Option<String>,
            shift: bool,
            control: bool,
            alt: bool,
            meta: bool,
        ) {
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

        /// Draw the board as it is at `now` seconds onto its canvas, and the
        /// interface onto its own if that has changed.
        pub fn render(&mut self, now: f32) -> Result<(), JsValue> {
            self.app.now = now;
            let (whole, drawn) = self.app.board_frame();
            let damage = match &self.board_drawn {
                Some((before, was)) if *before == whole => changed(was, &drawn),
                _ => Some([0.0, 0.0, f32::MAX, f32::MAX]),
            };
            self.board_drawn = Some((whole, drawn));
            if let Some(rect) = damage {
                self.redraw_board_in(rect)?;
            }
            let key = self.app.ui_key();
            if self.ui_drawn != Some(key) {
                self.ui.clear();
                self.app.draw_ui(&mut self.ui);
                put(&self.ui_context, &self.ui)?;
                self.ui_drawn = Some(key);
            }
            Ok(())
        }

        /// Whether the press just made moves the selection: on its first move
        /// the page [`lift`](Self::lift)s it.
        pub fn moving(&self) -> bool {
            self.app.moving()
        }

        /// Put the drag under way on layers: the board without what moves
        /// (drawn again only where that was), and what moves painted once on
        /// the lift canvas, which this sizes. Returns where that canvas goes,
        /// `[x, y]` in device pixels, for the page to move by
        /// [`lift_offset`](Self::lift_offset) as the drag goes on.
        pub fn lift(&mut self) -> Result<Vec<f32>, JsValue> {
            self.app.lift();
            let (_, drawn) = self.app.board_frame();
            let (lifted, live) = self.app.layer.clone().unwrap_or_default();
            let union = |ids: &std::collections::HashSet<u64>| {
                drawn
                    .iter()
                    .filter(|d| ids.contains(&d.0))
                    .map(|d| d.2)
                    .reduce(union_rect)
            };
            // The board without them, where they were.
            let both: std::collections::HashSet<u64> = lifted.union(&live).copied().collect();
            self.lift_area = union(&both);
            if let Some(rect) = self.lift_area {
                self.app.pass = Pass::Base;
                self.redraw_board_in(rect)?;
            }
            // What moves, on a canvas just its size.
            let (sw, sh) = (self.app.size.0 as f32, self.app.size.1 as f32);
            let [x0, y0, x1, y1] = union(&lifted).unwrap_or([0.0, 0.0, 1.0, 1.0]);
            // (no larger than three screens, however far it reaches)
            let (x0, y0) = (x0.max(-sw).floor(), y0.max(-sh).floor());
            let (x1, y1) = (x1.min(2.0 * sw).ceil(), y1.min(2.0 * sh).ceil());
            let (w, h) = ((x1 - x0).max(1.0) as u32, (y1 - y0).max(1.0) as u32);
            self.lift.resize(w, h);
            self.lift.clear();
            let (view, size) = (self.app.view, self.app.size);
            self.app.view.scroll = view.scroll + Vector2::new(x0, y0) * (1.0 / view.scale());
            self.app.size = (w, h);
            self.app.pass = Pass::Lifted;
            self.app.draw_board(&mut self.lift);
            (self.app.view, self.app.size, self.app.pass) = (view, size, Pass::All);
            self.lift_canvas.set_width(w);
            self.lift_canvas.set_height(h);
            put(&self.lift_context, &self.lift)?;
            self.live_drawn = None;
            self.render_live()?;
            Ok(vec![x0, y0])
        }

        /// How far what is lifted has moved, `[dx, dy]` in device pixels.
        pub fn lift_offset(&self) -> Vec<f32> {
            let d = self.app.lift_offset();
            vec![d.x, d.y]
        }

        /// Draw the arrows following a lifted drag, where they were and are.
        pub fn render_live(&mut self) -> Result<(), JsValue> {
            let Some((_, live)) = self.app.layer.clone() else {
                return Ok(());
            };
            let (_, drawn) = self.app.board_frame();
            let now = drawn
                .iter()
                .filter(|d| live.contains(&d.0))
                .map(|d| d.2)
                .reduce(union_rect);
            let Some(rect) = [self.live_drawn, now]
                .into_iter()
                .flatten()
                .reduce(union_rect)
            else {
                return Ok(());
            };
            let Some((x0, y0, x1, y1)) = pixel_rect(rect, self.live.size()) else {
                return Ok(());
            };
            // Back to transparent there, then the arrows as they are.
            let (w, h) = (x1 - x0, y1 - y0);
            self.live
                .put_image_data(x0 as i32, y0 as i32, w, h, &vec![0; (w * h * 4) as usize]);
            self.live.set_window(Some((x0, y0, x1, y1)));
            self.app.clip = Some([x0 as f32, y0 as f32, x1 as f32, y1 as f32]);
            self.app.pass = Pass::Live;
            self.app.draw_board(&mut self.live);
            self.app.pass = Pass::All;
            self.app.clip = None;
            self.live.set_window(None);
            put_rect(&self.live_context, &self.live, x0, y0, x1, y1)?;
            self.live_drawn = now;
            Ok(())
        }

        /// The drag is over: everything back on the board, drawn again only
        /// where it was and is now; the page hides the lift canvas.
        pub fn drop_layer(&mut self) -> Result<(), JsValue> {
            let Some((lifted, live)) = self.app.layer.take() else {
                return Ok(());
            };
            if let Some(rect) = self.live_drawn.take()
                && let Some((x0, y0, x1, y1)) = pixel_rect(rect, self.live.size())
            {
                let (w, h) = (x1 - x0, y1 - y0);
                self.live.put_image_data(
                    x0 as i32,
                    y0 as i32,
                    w,
                    h,
                    &vec![0; (w * h * 4) as usize],
                );
                put_rect(&self.live_context, &self.live, x0, y0, x1, y1)?;
            }
            // Drawn again where it all was when lifted and where it is now
            // (the same place, after a drag called off).
            let (whole, drawn) = self.app.board_frame();
            let now = drawn
                .iter()
                .filter(|d| lifted.contains(&d.0) || live.contains(&d.0))
                .map(|d| d.2)
                .reduce(union_rect);
            if let Some(rect) = [self.lift_area.take(), now]
                .into_iter()
                .flatten()
                .reduce(union_rect)
            {
                self.redraw_board_in(rect)?;
            }
            // Anything else that changed meanwhile, by the frame before the
            // lift, and the interface.
            let before = self.board_drawn.take();
            self.board_drawn = before.filter(|(w, _)| *w == whole).map(|(w, was)| {
                let moved: std::collections::HashSet<u64> = lifted.union(&live).copied().collect();
                (
                    w,
                    was.into_iter()
                        .filter(|d| !moved.contains(&d.0))
                        .chain(drawn.iter().copied().filter(|d| moved.contains(&d.0)))
                        .collect(),
                )
            });
            self.render(self.app.now)
        }

        /// Set the view: the board point at the canvas's top-left and the
        /// zoom, as [`view`](Self::view) gives them (a gesture the page
        /// showed with a transform, made real).
        pub fn set_view(&mut self, x: f32, y: f32, zoom: f32) {
            self.app.view.scroll = Vector2::new(x, y);
            self.app.view.zoom = zoom.clamp(0.1, 8.0);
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

        /// Open a board file, or a PNG, SVG or PDF this exported.
        pub fn load(&mut self, name: &str, bytes: &[u8]) -> Result<(), JsValue> {
            let elements = load_bytes(name, bytes).map_err(|e| JsValue::from_str(&e))?;
            self.app.set_elements(elements);
            let lower = name.to_lowercase();
            self.app.name = if [".png", ".svg", ".pdf"].iter().any(|e| lower.ends_with(e)) {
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
