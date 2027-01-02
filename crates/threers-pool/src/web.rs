//! The browser shell: canvas → GPU surface → `requestAnimationFrame`, and the
//! page's pointer and keys into [`App`]. It does what `examples/pool.rs`'s
//! window loop does, with the platform's own primitives.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use threers::wgpu;
use threers::Renderer;

use crate::game::{App, Button, Key, Pointer};

struct Shell {
    canvas: web_sys::HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: std::sync::Arc<wgpu::Device>,
    /// What the renderer draws into: the surface's sRGB view.
    format: wgpu::TextureFormat,
    renderer: Renderer,
    app: App,
}

fn now() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map(|p| p.now() / 1000.0)
        .unwrap_or(0.0)
}

fn dpr() -> f64 {
    web_sys::window().map_or(1.0, |w| w.device_pixel_ratio())
}

/// The canvas's size on the page, in device pixels.
fn css_size(canvas: &web_sys::HtmlCanvasElement) -> (u32, u32) {
    let r = dpr();
    (
        ((canvas.client_width() as f64 * r).round() as u32).max(1),
        ((canvas.client_height() as f64 * r).round() as u32).max(1),
    )
}

/// The fonts the HUD and the numbers on the balls are drawn in, which a
/// browser has no files of: fetched from beside the package.
async fn load_fonts(base: &str) -> Result<(), JsValue> {
    use threers::captions::CaptionFont;
    let regular = fetch_bytes(&format!("{base}DejaVuSans.ttf")).await?;
    CaptionFont::set_ui(&regular).map_err(|e| JsValue::from_str(&format!("font: {e:?}")))?;
    let bold = fetch_bytes(&format!("{base}DejaVuSans-Bold.ttf")).await?;
    CaptionFont::set_ui_style(true, false, &bold)
        .map_err(|e| JsValue::from_str(&format!("bold font: {e:?}")))
}

async fn fetch_bytes(url: &str) -> Result<Vec<u8>, JsValue> {
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window().ok_or("no window")?;
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
        .await?
        .dyn_into()?;
    if !response.ok() {
        return Err(JsValue::from_str(&format!(
            "{url}: HTTP {}",
            response.status()
        )));
    }
    let buffer = JsFuture::from(response.array_buffer()?).await?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// A GPU for `canvas`: WebGPU where the browser has an adapter, else WebGL2.
/// WebGPU is asked for an adapter before the canvas is touched, as a canvas
/// that has given out one kind of context never gives out the other; on
/// WebGL2 the context is the canvas, so the surface comes first there.
async fn open_gpu(
    canvas: &web_sys::HtmlCanvasElement,
) -> Result<(wgpu::Surface<'static>, wgpu::Adapter), JsValue> {
    let options = |surface| wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    };
    let instance = |backends| {
        let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
        d.backends = backends;
        wgpu::Instance::new(d)
    };
    let target = || wgpu::SurfaceTarget::Canvas(canvas.clone());
    let webgpu = instance(wgpu::Backends::BROWSER_WEBGPU);
    match webgpu.request_adapter(&options(None)).await {
        Ok(adapter) => {
            let surface = webgpu
                .create_surface(target())
                .map_err(|e| JsValue::from_str(&format!("WebGPU surface: {e}")))?;
            Ok((surface, adapter))
        }
        Err(why) => {
            let gl = instance(wgpu::Backends::GL);
            let surface = gl
                .create_surface(target())
                .map_err(|e| JsValue::from_str(&format!("no WebGPU ({why}), and WebGL2: {e}")))?;
            let adapter = gl
                .request_adapter(&options(Some(&surface)))
                .await
                .map_err(|e| JsValue::from_str(&format!("no WebGPU ({why}), and WebGL2: {e}")))?;
            Ok((surface, adapter))
        }
    }
}

/// Start the game on `canvas`, its fonts fetched from `assets` (a URL ending
/// in `/`). Resolves with the backend's name ("WebGPU" or "WebGL2") once the
/// first frame is scheduled; the loop then runs until the page goes away.
#[wasm_bindgen]
pub async fn start(canvas: web_sys::HtmlCanvasElement, assets: String) -> Result<String, JsValue> {
    console_error_panic_hook::set_once();
    load_fonts(&assets).await?;
    let (width, height) = css_size(&canvas);
    canvas.set_width(width);
    canvas.set_height(height);

    let (surface, adapter) = open_gpu(&canvas).await?;
    // What the adapter offers rather than a floor: the renderer binds more
    // textures than the defaults allow, and WebGPU rejects a pipeline past a
    // limit silently (a black canvas at a full frame rate).
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("threers pool"),
            required_features: threers::gpu::renderer_features(&adapter),
            required_limits: adapter.limits(),
            ..Default::default()
        })
        .await
        .map_err(|e| JsValue::from_str(&format!("device: {e}")))?;
    // The renderer takes them shared; in a browser nothing crosses threads.
    #[allow(clippy::arc_with_non_send_sync)]
    let (device, queue) = (std::sync::Arc::new(device), std::sync::Arc::new(queue));
    let gl = adapter.get_info().backend == wgpu::Backend::Gl;

    let caps = surface.get_capabilities(&adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| f.is_srgb())
        .unwrap_or(caps.formats[0]);
    // A WebGPU canvas is never sRGB itself, but takes an sRGB view of it; a
    // WebGL2 one is sRGB already and takes no other view.
    let srgb = format.add_srgb_suffix();
    let view_formats = if srgb != format && !gl {
        vec![srgb]
    } else {
        vec![]
    };
    let target = if view_formats.is_empty() {
        format
    } else {
        srgb
    };
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width,
        height,
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: caps.alpha_modes[0],
        view_formats,
        desired_maximum_frame_latency: 2,
        color_space: wgpu::SurfaceColorSpace::Srgb,
    };
    surface.configure(&device, &config);

    let mut renderer = Renderer::new(device.clone(), queue, target, width, height);
    renderer.set_msaa(4);

    let seed = js_sys::Date::now() as u64;
    let mut app = App::new(seed, (width, height), dpr());
    // A phone or a tablet: its main pointer is a finger.
    let coarse = web_sys::window()
        .and_then(|w| w.match_media("(pointer: coarse)").ok().flatten())
        .is_some_and(|m| m.matches());
    app.set_touch(coarse);
    let shell = Rc::new(RefCell::new(Shell {
        canvas: canvas.clone(),
        surface,
        config,
        device,
        format: target,
        renderer,
        app,
    }));
    install_input(&canvas, &shell)?;
    start_frames(shell);
    Ok(if gl { "WebGL2" } else { "WebGPU" }.into())
}

impl Shell {
    /// Follow the canvas's size on the page.
    fn fit(&mut self) {
        let (w, h) = css_size(&self.canvas);
        if (w, h) == (self.config.width, self.config.height) {
            return;
        }
        self.canvas.set_width(w);
        self.canvas.set_height(h);
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
        self.renderer.resize(w, h);
        self.app.resize((w, h), dpr());
    }

    fn frame(&mut self) {
        self.fit();
        self.app.frame(now());
        use wgpu::CurrentSurfaceTexture as Acquired;
        let frame = match self.surface.get_current_texture() {
            Acquired::Success(f) | Acquired::Suboptimal(f) => f,
            Acquired::Outdated | Acquired::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            ..Default::default()
        });
        let app = &mut self.app;
        self.renderer
            .render(&mut app.scene, &app.camera, &view, false);
        self.renderer
            .draw_overlay(&mut app.overlay, &view, self.format);
        self.renderer.queue_arc().present(frame);
    }
}

/// The frame callback, which schedules itself again.
type Tick = Rc<RefCell<Option<Closure<dyn FnMut()>>>>;

fn start_frames(shell: Rc<RefCell<Shell>>) {
    let tick: Tick = Rc::new(RefCell::new(None));
    let again = tick.clone();
    *tick.borrow_mut() = Some(Closure::new(move || {
        shell.borrow_mut().frame();
        request_frame(again.borrow().as_ref().unwrap());
    }));
    request_frame(tick.borrow().as_ref().unwrap());
}

fn request_frame(f: &Closure<dyn FnMut()>) {
    if let Some(w) = web_sys::window() {
        let _ = w.request_animation_frame(f.as_ref().unchecked_ref());
    }
}

fn button(e: &web_sys::MouseEvent) -> Option<Button> {
    match e.button() {
        0 => Some(Button::Left),
        2 => Some(Button::Right),
        _ => None,
    }
}

fn pointer(e: &web_sys::PointerEvent) -> Pointer {
    Pointer {
        id: e.pointer_id(),
        touch: e.pointer_type() == "touch",
    }
}

/// The pointer's position on the canvas, in device pixels.
fn at(e: &web_sys::MouseEvent) -> (f64, f64) {
    let r = dpr();
    (e.offset_x() as f64 * r, e.offset_y() as f64 * r)
}

fn listen<E: wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &web_sys::EventTarget,
    name: &str,
    passive: bool,
    f: impl FnMut(E) + 'static,
) -> Result<(), JsValue> {
    let f = Closure::<dyn FnMut(E)>::new(f);
    let opts = web_sys::AddEventListenerOptions::new();
    opts.set_passive(passive);
    target.add_event_listener_with_callback_and_add_event_listener_options(
        name,
        f.as_ref().unchecked_ref(),
        &opts,
    )?;
    // The page lives as long as the game: the listeners are never removed.
    f.forget();
    Ok(())
}

fn install_input(
    canvas: &web_sys::HtmlCanvasElement,
    shell: &Rc<RefCell<Shell>>,
) -> Result<(), JsValue> {
    let target: &web_sys::EventTarget = canvas.as_ref();

    let s = shell.clone();
    let c = canvas.clone();
    listen(
        target,
        "pointerdown",
        false,
        move |e: web_sys::PointerEvent| {
            let Some(b) = button(&e) else { return };
            e.prevent_default();
            let _ = c.set_pointer_capture(e.pointer_id());
            let (x, y) = at(&e);
            let mut s = s.borrow_mut();
            s.app.pointer_move(pointer(&e), x, y);
            s.app.pointer_down(pointer(&e), b, now());
        },
    )?;
    let s = shell.clone();
    listen(
        target,
        "pointermove",
        true,
        move |e: web_sys::PointerEvent| {
            let (x, y) = at(&e);
            s.borrow_mut().app.pointer_move(pointer(&e), x, y);
        },
    )?;
    let s = shell.clone();
    listen(
        target,
        "pointerup",
        true,
        move |e: web_sys::PointerEvent| {
            if let Some(b) = button(&e) {
                s.borrow_mut().app.pointer_up(pointer(&e), b, now());
            }
        },
    )?;
    let s = shell.clone();
    listen(
        target,
        "pointercancel",
        true,
        move |e: web_sys::PointerEvent| {
            s.borrow_mut().app.pointer_cancel(pointer(&e));
        },
    )?;
    let s = shell.clone();
    listen(target, "wheel", false, move |e: web_sys::WheelEvent| {
        e.prevent_default();
        // Lines (Firefox) to pixels, as the native example takes them.
        let scale = if e.delta_mode() == 1 { 40.0 } else { 1.0 };
        s.borrow_mut().app.wheel((-e.delta_y() * scale) as f32);
    })?;
    listen(target, "contextmenu", false, |e: web_sys::MouseEvent| {
        e.prevent_default()
    })?;

    let s = shell.clone();
    let window: web_sys::EventTarget = web_sys::window().ok_or("no window")?.into();
    listen(
        &window,
        "keydown",
        false,
        move |e: web_sys::KeyboardEvent| {
            let key = match e.key().as_str() {
                "ArrowUp" => Key::Up,
                "ArrowDown" => Key::Down,
                "ArrowLeft" => Key::Left,
                "ArrowRight" => Key::Right,
                "Escape" => Key::Cancel,
                "0" => Key::Centre,
                "v" | "V" => Key::View,
                "n" | "N" => Key::NewGame,
                _ => return,
            };
            // The arrows would scroll the page.
            e.prevent_default();
            s.borrow_mut().app.key(key);
        },
    )?;
    Ok(())
}
