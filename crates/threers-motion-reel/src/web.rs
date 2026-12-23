//! The page's side: a [`Player`] on a canvas.
//!
//! The canvas is not touched until WebGPU has said whether it has an
//! adapter: a canvas gives out one kind of context for its life, so asking
//! for a WebGPU surface first would spoil it for WebGL2.

use crate::reel::{self, Reel, H, SECONDS, W};
use threers::renderer::UiPass;
use threers::wgpu;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

/// The faces the reel's text is drawn in, from TrueType files' bytes (the
/// title is bold): a browser has no font files to read. Call before
/// [`Player::open`].
#[wasm_bindgen]
pub fn set_fonts(regular: &[u8], bold: &[u8]) -> Result<(), JsValue> {
    let err = |e| JsValue::from_str(&format!("{e:?}"));
    threers::captions::CaptionFont::set_ui(regular).map_err(err)?;
    threers::captions::CaptionFont::set_ui_style(true, false, bold).map_err(err)
}

/// The reel on a canvas.
#[wasm_bindgen]
pub struct Player {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    canvas: HtmlCanvasElement,
    pass: UiPass,
    reel: Reel,
    sound: threers::codec::pcm::Pcm,
    backend: &'static str,
}

#[wasm_bindgen]
impl Player {
    /// The reel built (its video card encoded and decoded, its soundtrack
    /// mixed) and a GPU for `canvas`: WebGPU if the browser has an adapter
    /// and `webgpu` is set, else WebGL2.
    pub async fn open(canvas: HtmlCanvasElement, webgpu: bool) -> Result<Player, JsValue> {
        console_error_panic_hook::set_once();
        let adapter_options = |surface| wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        };
        let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
        d.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(d);
        let found = match webgpu {
            true => instance
                .request_adapter(&adapter_options(None))
                .await
                .map_err(|e| e.to_string()),
            false => Err("not asked for".to_string()),
        };
        let (_instance, surface, adapter, backend) = match found {
            Ok(adapter) => {
                let surface = instance
                    .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
                    .map_err(|e| format!("webgpu surface: {e:?}"))?;
                (instance, surface, adapter, "WebGPU")
            }
            Err(e) => {
                // WebGL2: there the context is the canvas, so the surface
                // comes before the adapter.
                let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
                d.backends = wgpu::Backends::GL;
                let instance = wgpu::Instance::new(d);
                let surface = instance
                    .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
                    .map_err(|g| format!("webgpu: {e}; webgl2 surface: {g:?}"))?;
                let adapter = instance
                    .request_adapter(&adapter_options(Some(&surface)))
                    .await
                    .map_err(|g| format!("webgpu: {e}; webgl2: {g}"))?;
                (instance, surface, adapter, "WebGL2")
            }
        };
        // What the adapter offers, not a floor: WebGPU rejects a pipeline
        // past a limit silently (a black canvas at full frame rate).
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("threers motion reel"),
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| format!("device: {e:?}"))?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or(caps.formats.first().copied())
            .ok_or("no surface format")?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: canvas.width().max(1),
            height: canvas.height().max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        surface.configure(&device, &config);
        let mut pass = UiPass::new(&device);
        let mix = reel::soundtrack();
        let mut reel = Reel::new(&mut pass, &mix);
        reel.ui
            .layout(W as f32, H as f32, &mut pass.text_measure(1.0));
        Ok(Player {
            device,
            queue,
            surface,
            config,
            canvas,
            pass,
            reel,
            sound: mix.render(SECONDS),
            backend,
        })
    }

    /// `WebGPU` or `WebGL2`.
    pub fn backend(&self) -> String {
        self.backend.into()
    }

    /// The reel's length, seconds.
    pub fn duration() -> f32 {
        SECONDS
    }

    /// The soundtrack's sample rate.
    pub fn sample_rate(&self) -> u32 {
        self.sound.sample_rate
    }

    /// The soundtrack's channel `index`, from its start.
    pub fn channel(&self, index: usize) -> Option<js_sys::Float32Array> {
        self.sound
            .channels
            .get(index)
            .map(|c| js_sys::Float32Array::from(&c[..]))
    }

    /// How many channels the soundtrack has.
    pub fn channels(&self) -> usize {
        self.sound.channels.len()
    }

    /// Draws the reel at `t` seconds, to fill the canvas (its backing size,
    /// which keeps the reel's 16:9).
    pub fn draw(&mut self, t: f32) {
        let (w, h) = (self.canvas.width().max(1), self.canvas.height().max(1));
        if (w, h) != (self.config.width, self.config.height) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
        self.reel.pose(t);
        self.reel
            .ui
            .layout(W as f32, H as f32, &mut self.pass.text_measure(1.0));
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        // Into a picture kept between frames, then copied out: a canvas's
        // texture starts undefined each frame (WebGL2's too), and the reel
        // draws in several passes (its effects and blend modes).
        self.pass.draw_retained(
            &self.device,
            &self.queue,
            &self.reel.ui.scene(),
            w as f32 / W as f32,
            &view,
            (w, h),
            self.config.format,
            [0.0, 0.0, 0.0, 1.0],
        );
        self.queue.present(frame);
    }
}
