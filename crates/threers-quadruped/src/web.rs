//! The browser shell: canvas → WebGPU surface → `requestAnimationFrame`.
//!
//! What the native example's window loop does, with the platform's own
//! primitives. The page fetches the model and passes the bytes in; keys and
//! buttons are the page's, and call the [`Quadruped`] handle.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use threers::cameras::Camera;
use threers::{OrbitControls, PerspectiveCamera, PointerEvent, Renderer, Scene};

use crate::robot::{add_floor, camera_for, follow, lit_scene, Colouring, Explode, Framing, Robot};
use crate::sim::Sim;

struct App {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: std::sync::Arc<wgpu::Device>,
    queue: std::sync::Arc<wgpu::Queue>,
    renderer: Renderer,
    robot: Robot,
    scene: Scene,
    camera: PerspectiveCamera,
    controls: OrbitControls,
    explode: Explode,
    framing: Framing,
    colouring: Colouring,
    /// The MuJoCo model, when the part tree allows one; `simulating` shows it.
    sim: Option<Sim>,
    simulating: bool,
    floor: threers::ObjectId,
    rotating: bool,
    panning: bool,
    last: Option<(f32, f32)>,
    last_frame: f64,
}

fn now() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map(|p| p.now())
        .unwrap_or(0.0)
}

/// Start the demo on `canvas` with the model's files: the GLB's bytes, and
/// the material and hierarchy JSON when the page has them. Resolves with the
/// handle the page's buttons drive; the loop then runs until the page goes.
#[wasm_bindgen]
pub async fn start(
    canvas: web_sys::HtmlCanvasElement,
    glb: Vec<u8>,
    meta: Option<String>,
    hierarchy: Option<String>,
) -> Result<Quadruped, JsValue> {
    console_error_panic_hook::set_once();
    let mark = |what: &str| {
        web_sys::console::log_1(&JsValue::from_str(&format!(
            "TIMING {what} {}",
            now() as u64
        )))
    };
    mark("start entered");

    let width = canvas.width().max(1);
    let height = canvas.height().max(1);

    let instance = {
        let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
        d.backends = wgpu::Backends::BROWSER_WEBGPU;
        wgpu::Instance::new(d)
    };
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
        .map_err(|e| JsValue::from_str(&format!("no WebGPU surface: {e}")))?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .map_err(|e| {
            JsValue::from_str(&format!(
                "no WebGPU adapter (does this browser support WebGPU?): {e}"
            ))
        })?;
    // The adapter's own limits, so no pipeline is silently refused for
    // asking past WebGPU's baseline.
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("threers quadruped"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await
        .map_err(|e| JsValue::from_str(&format!("no WebGPU device: {e}")))?;
    let device = std::sync::Arc::new(device);
    let queue = std::sync::Arc::new(queue);

    let caps = surface.get_capabilities(&adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| f.is_srgb())
        .unwrap_or(caps.formats[0]);
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width,
        height,
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: caps.alpha_modes[0],
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
        color_space: wgpu::SurfaceColorSpace::Srgb,
    };
    surface.configure(&device, &config);

    mark("device ready");
    let renderer = Renderer::new(device.clone(), queue.clone(), format, width, height);
    // No MSAA: Safari shades multisampled draws per sample, and this page
    // ran at 21 fps with it against 52-60 without.
    let mut robot = Robot::parse(&glb, meta.as_deref(), hierarchy.as_deref())
        .map_err(|e| JsValue::from_str(&e))?;
    drop(glb);
    mark("parsed");
    for note in &robot.notes {
        web_sys::console::warn_1(&JsValue::from_str(note));
    }
    // No room environment either: see `lit_scene`.
    robot.env_lit = false;
    let mut scene = lit_scene(false);
    let colouring = Colouring::Material;
    robot.add_to(&mut scene, colouring);
    let sim = match Sim::new(&robot) {
        Ok(sim) => Some(sim),
        Err(e) => {
            web_sys::console::warn_1(&JsValue::from_str(&format!("no simulation: {e}")));
            None
        }
    };
    mark("sim built");
    let floor = add_floor(&mut scene, sim.as_ref().map_or(0.0, |s| s.floor));

    let camera = camera_for(&robot, width as f32 / height as f32, 1);
    let mut controls = OrbitControls::new(&camera);
    controls.enable_damping = true;
    controls.auto_rotate = true;
    controls.auto_rotate_speed = std::f32::consts::TAU / 40.0;
    controls.min_distance = robot.radius * 0.3;
    controls.max_distance = robot.radius * 20.0;

    let app = Rc::new(RefCell::new(App {
        surface,
        config,
        device,
        queue,
        renderer,
        robot,
        scene,
        camera,
        controls,
        explode: Explode::new(),
        framing: Framing::new(),
        colouring,
        sim,
        simulating: false,
        floor,
        rotating: false,
        panning: false,
        last: None,
        last_frame: now(),
    }));

    mark("app ready");
    install_input(&canvas, &app)?;
    start_frames(canvas, app.clone());
    Ok(Quadruped { app })
}

/// The running demo, as the page sees it.
#[wasm_bindgen]
pub struct Quadruped {
    app: Rc<RefCell<App>>,
}

#[wasm_bindgen]
impl Quadruped {
    /// Explode one more level (back to assembled after the last). Returns
    /// what the new level shows. Leaves the simulation if it was running.
    pub fn explode(&self) -> String {
        if self.app.borrow().simulating {
            self.set_simulating(false);
        }
        let mut s = self.app.borrow_mut();
        let levels = s.robot.levels();
        let level = s.explode.step(levels);
        let aspect = s.config.width as f32 / s.config.height as f32;
        let App { robot, framing, .. } = &mut *s;
        // Assembled keeps the level-1 framing it started with, so the robot
        // does not jump close as it collapses.
        framing.aim(robot, aspect, level.max(1));
        s.robot.level_label(level)
    }

    /// Whether the MuJoCo simulation can run (it needs the part tree).
    #[wasm_bindgen(js_name = canSimulate)]
    pub fn can_simulate(&self) -> bool {
        self.app.borrow().sim.is_some()
    }

    /// Switch between the explode view and the simulation, which starts from
    /// the CAD pose and trots. Returns whether it is now simulating.
    #[wasm_bindgen(js_name = setSimulating)]
    pub fn set_simulating(&self, on: bool) -> bool {
        let mut s = self.app.borrow_mut();
        let aspect = s.config.width as f32 / s.config.height as f32;
        let App {
            robot,
            scene,
            sim,
            simulating,
            floor,
            explode,
            framing,
            ..
        } = &mut *s;
        let Some(sim) = sim.as_mut() else {
            return false;
        };
        *simulating = on;
        *explode = Explode::new();
        robot.place(scene, 0.0);
        if let Some(o) = scene.get_mut(*floor) {
            o.visible = on;
        }
        sim.reset();
        sim.set_walking(on);
        framing.aim(robot, aspect, if on { 0 } else { 1 });
        on
    }

    /// Trot or stand still, in the simulation. Returns whether it trots.
    #[wasm_bindgen(js_name = toggleWalk)]
    pub fn toggle_walk(&self) -> bool {
        let mut s = self.app.borrow_mut();
        let Some(sim) = s.sim.as_mut() else {
            return false;
        };
        let on = !sim.walking();
        sim.set_walking(on);
        on
    }

    /// Steer: −1 left, 0 straight, 1 right.
    #[wasm_bindgen(js_name = setTurn)]
    pub fn set_turn(&self, turn: f32) {
        if let Some(sim) = self.app.borrow_mut().sim.as_mut() {
            sim.set_turn(turn);
        }
    }

    /// Back to the CAD pose, at the origin, standing.
    pub fn reset(&self) {
        if let Some(sim) = self.app.borrow_mut().sim.as_mut() {
            sim.reset();
        }
    }

    /// Simulated seconds so far.
    #[wasm_bindgen(js_name = simTime)]
    pub fn sim_time(&self) -> f64 {
        self.app.borrow().sim.as_ref().map_or(0.0, |s| s.time())
    }

    /// Colour by `material`, `part` or `group` (level-1 assembly).
    #[wasm_bindgen(js_name = setColouring)]
    pub fn set_colouring(&self, name: &str) {
        let mut s = self.app.borrow_mut();
        let Some(mode) = Colouring::from_name(name) else {
            return;
        };
        s.colouring = mode;
        let App { robot, scene, .. } = &mut *s;
        robot.recolour(scene, mode);
    }

    /// Turn the turntable on or off; returns whether it now turns.
    #[wasm_bindgen(js_name = toggleSpin)]
    pub fn toggle_spin(&self) -> bool {
        let mut s = self.app.borrow_mut();
        s.controls.auto_rotate = !s.controls.auto_rotate;
        s.controls.auto_rotate
    }

    /// The model's summary: part and triangle counts, then one line per
    /// level-1 group.
    pub fn summary(&self) -> Vec<String> {
        self.app.borrow().robot.summary()
    }
}

/// Mouse drag and wheel, into the same `OrbitControls` the desktop build uses.
fn install_input(
    canvas: &web_sys::HtmlCanvasElement,
    app: &Rc<RefCell<App>>,
) -> Result<(), JsValue> {
    let target: &web_sys::EventTarget = canvas.as_ref();

    let a = app.clone();
    let down = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |e: web_sys::MouseEvent| {
        let mut s = a.borrow_mut();
        match e.button() {
            0 => s.rotating = true,
            2 => s.panning = true,
            _ => return,
        }
        s.controls.auto_rotate = false;
        s.framing.cancel();
        s.last = None;
        e.prevent_default();
    });
    target.add_event_listener_with_callback("mousedown", down.as_ref().unchecked_ref())?;
    down.forget();

    // On the window, so a drag released outside the canvas still ends.
    let a = app.clone();
    let up = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |_e: web_sys::MouseEvent| {
        let mut s = a.borrow_mut();
        s.rotating = false;
        s.panning = false;
        s.last = None;
    });
    if let Some(w) = web_sys::window() {
        w.add_event_listener_with_callback("mouseup", up.as_ref().unchecked_ref())?;
    }
    up.forget();

    let a = app.clone();
    let mv = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |e: web_sys::MouseEvent| {
        let mut s = a.borrow_mut();
        if !s.rotating && !s.panning {
            return;
        }
        let p = (e.client_x() as f32, e.client_y() as f32);
        let (dx, dy) = match s.last {
            Some(l) => (p.0 - l.0, p.1 - l.1),
            None => (0.0, 0.0),
        };
        s.last = Some(p);
        let viewport = (s.config.width as f32, s.config.height as f32);
        let ev = PointerEvent {
            dx,
            dy,
            rotating: s.rotating,
            panning: s.panning,
            ..Default::default()
        };
        let App {
            controls, camera, ..
        } = &mut *s;
        controls.update_dt(ev, camera, viewport, 0.0);
    });
    target.add_event_listener_with_callback("mousemove", mv.as_ref().unchecked_ref())?;
    mv.forget();

    let a = app.clone();
    let wheel = Closure::<dyn FnMut(web_sys::WheelEvent)>::new(move |e: web_sys::WheelEvent| {
        let mut s = a.borrow_mut();
        let viewport = (s.config.width as f32, s.config.height as f32);
        let ev = PointerEvent {
            // Browsers report wheel deltas an order larger than a window's lines.
            wheel: -e.delta_y() as f32 * 0.6,
            ..Default::default()
        };
        s.framing.cancel();
        let App {
            controls, camera, ..
        } = &mut *s;
        controls.update_dt(ev, camera, viewport, 0.0);
        e.prevent_default();
    });
    target.add_event_listener_with_callback("wheel", wheel.as_ref().unchecked_ref())?;
    wheel.forget();

    // Right-drag pans, so the context menu has to go.
    let ctx = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(|e: web_sys::MouseEvent| {
        e.prevent_default();
    });
    target.add_event_listener_with_callback("contextmenu", ctx.as_ref().unchecked_ref())?;
    ctx.forget();

    Ok(())
}

/// The frame loop: a `requestAnimationFrame` callback that re-arms itself.
fn start_frames(canvas: web_sys::HtmlCanvasElement, app: Rc<RefCell<App>>) {
    let f: Rc<RefCell<Option<Closure<dyn FnMut()>>>> = Rc::new(RefCell::new(None));
    let g = f.clone();

    *g.borrow_mut() = Some(Closure::<dyn FnMut()>::new(move || {
        {
            let mut s = app.borrow_mut();

            // Follow the canvas if the page resized it.
            let (w, h) = (canvas.width().max(1), canvas.height().max(1));
            if w != s.config.width || h != s.config.height {
                s.config.width = w;
                s.config.height = h;
                let cfg = s.config.clone();
                let dev = s.device.clone();
                s.surface.configure(&dev, &cfg);
                s.renderer.resize(w, h);
                s.camera.set_aspect(w as f32 / h as f32);
            }

            let t = now();
            let dt = (((t - s.last_frame) / 1000.0) as f32).min(0.1);
            s.last_frame = t;
            let viewport = (w as f32, h as f32);
            let App {
                robot,
                scene,
                camera,
                controls,
                explode,
                framing,
                sim,
                simulating,
                ..
            } = &mut *s;
            match sim.as_mut().filter(|_| *simulating) {
                Some(sim) => {
                    sim.advance(dt);
                    robot.pose(scene, &sim.part_poses());
                    framing.advance(dt, camera, controls);
                    follow(camera, controls, sim.torso());
                }
                None => {
                    explode.advance(dt, robot.levels());
                    robot.place(scene, explode.level);
                    framing.advance(dt, camera, controls);
                }
            }
            controls.update_dt(PointerEvent::default(), camera, viewport, dt);

            if let wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) = s.surface.get_current_texture()
            {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let App {
                    renderer,
                    scene,
                    camera,
                    queue,
                    ..
                } = &mut *s;
                renderer.render(scene, camera, &view, false);
                queue.present(frame);
            }
        }
        request_frame(f.borrow().as_ref().unwrap());
    }));

    request_frame(g.borrow().as_ref().unwrap());
}

fn request_frame(f: &Closure<dyn FnMut()>) {
    if let Some(w) = web_sys::window() {
        let _ = w.request_animation_frame(f.as_ref().unchecked_ref());
    }
}
