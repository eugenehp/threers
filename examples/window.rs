//! A program on `threers::window` itself, without `sketch`: what a winit
//! `ApplicationHandler` did is one closure here. It opens its windows, draws
//! only when something has changed, is woken by a thread, and locks the
//! pointer to look around. The same on every system.
//!
//! ```sh
//! cargo run --release --example window
//! ```
//!
//! Drag or arrow keys: turn · wheel or pinch: closer · Space: spin ·
//! L: lock the pointer and look by moving the mouse · N: another window ·
//! F: full screen · Escape: let the pointer go, then quit.
//! `--frames N` quits after N frames.
//!
//! `docs/windows.md` explains each part, and `docs/from-winit.md` has the same
//! program in winit beside it. What only a Mac has is in `desktop_app`.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use threers::prelude::*;
use threers::renderer::WindowRenderer;
use threers::window::dpi::{LogicalSize, PhysicalPosition};
use threers::window::event::{
    DeviceEvent, ElementState, Event, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent,
};
use threers::window::event_loop::{self, ActiveEventLoop, ControlFlow};
use threers::window::keyboard::{Key, NamedKey};
use threers::window::{CursorGrabMode, Window, WindowId};

/// A window, and how the scene is seen from it. Dropping it closes it.
struct View {
    renderer: WindowRenderer,
    /// Round the cube, above it, and how far away.
    camera: (f32, f32, f32),
    window: Arc<Window>,
}

impl View {
    fn open(target: &ActiveEventLoop, n: usize) -> Self {
        let attributes = Window::default_attributes()
            .with_title(format!("threers::window {n}"))
            .with_inner_size(LogicalSize::new(720, 480))
            .with_min_inner_size(LogicalSize::new(240, 160));
        // Arc: the renderer holds the window too.
        let window = Arc::new(target.create_window(attributes).expect("a window"));
        let renderer = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        window.request_redraw();
        Self {
            renderer,
            camera: (0.6 * n as f32, 0.5, 4.0),
            window,
        }
    }

    fn turn(&mut self, x: f32, y: f32) {
        self.camera.0 -= x * 0.008;
        self.camera.1 = (self.camera.1 + y * 0.008).clamp(-1.5, 1.5);
        self.window.request_redraw();
    }

    fn closer(&mut self, by: f32) {
        self.camera.2 = (self.camera.2 * (1.0 - by)).clamp(1.8, 20.0);
        self.window.request_redraw();
    }

    fn draw(&mut self, scene: &mut Scene) {
        let (round, above, away) = self.camera;
        let mut camera = PerspectiveCamera::new(50.0, self.renderer.aspect(), 0.1, 100.0);
        camera.position = Vector3::new(
            away * above.cos() * round.sin(),
            away * above.sin(),
            away * above.cos() * round.cos(),
        );
        camera.look_at(Vector3::ZERO);
        self.renderer.render(scene, &camera);
    }
}

struct App {
    scene: Scene,
    cube: ObjectId,
    views: HashMap<WindowId, View>,
    opened: usize,
    /// The window the left button is down in, and where the pointer was.
    drag: Option<(WindowId, PhysicalPosition<f64>)>,
    pointer: PhysicalPosition<f64>,
    /// The window the pointer is locked in.
    locked: Option<WindowId>,
    spin: Option<Instant>,
    angle: f32,
    /// What the thread has worked out.
    colors: Receiver<u32>,
    /// Whom it wakes.
    wake: Arc<Mutex<Weak<Window>>>,
    frames: u32,
    limit: Option<u32>,
}

impl App {
    fn new(limit: Option<u32>) -> Self {
        let mut scene = Scene::new();
        scene.background = Color::from_hex(0x202030);
        let material = StandardMaterial::new(Color::from_hex(0xff6633)).with_roughness(0.4);
        let cube = scene.add(Object3D::mesh(Mesh::new(
            BoxGeometry::new(1.5, 1.5, 1.5),
            material.into(),
        )));
        scene.add_light(AmbientLight::new(Color::from_hex(0xffffff), 0.4));
        scene.add_light(
            DirectionalLight::new(Color::from_hex(0xffffff), 2.0)
                .with_direction(Vector3::new(-0.5, -1.0, -0.4)),
        );

        // In place of winit's EventLoopProxy: a channel of your own, and a
        // redraw asked for from the thread, which wakes the loop.
        let (send, colors) = channel();
        let wake = Arc::new(Mutex::new(Weak::<Window>::new()));
        let whom = wake.clone();
        std::thread::spawn(move || {
            for color in [0x33aaff, 0x66dd66, 0xffcc33, 0xff6633].into_iter().cycle() {
                std::thread::sleep(Duration::from_secs(2));
                if send.send(color).is_err() {
                    return; // the program is over
                }
                if let Some(window) = whom.lock().unwrap().upgrade() {
                    window.request_redraw();
                }
            }
        });

        Self {
            scene,
            cube,
            views: HashMap::new(),
            opened: 0,
            drag: None,
            pointer: PhysicalPosition::new(0.0, 0.0),
            locked: None,
            spin: None,
            angle: 0.0,
            colors,
            wake,
            frames: 0,
            limit,
        }
    }

    fn open(&mut self, target: &ActiveEventLoop) {
        self.opened += 1;
        let view = View::open(target, self.opened);
        self.wake_one_of(&view.window);
        self.views.insert(view.window.id(), view);
    }

    fn wake_one_of(&self, window: &Arc<Window>) {
        *self.wake.lock().unwrap() = Arc::downgrade(window);
    }

    /// Everything that happens comes here, in order.
    fn handle(&mut self, event: Event, target: &ActiveEventLoop) {
        match event {
            // The time to open windows. Again after the background on a phone.
            Event::Resumed => {
                if self.views.is_empty() {
                    self.open(target);
                }
                for view in self.views.values_mut() {
                    if let Err(e) = view.renderer.resume() {
                        log::warn!("{e}");
                    }
                    view.window.request_redraw();
                }
            }
            Event::Suspended => {
                for view in self.views.values_mut() {
                    view.renderer.suspend();
                }
            }
            Event::WindowEvent { window_id, event } => self.window(window_id, event, target),
            // How the mouse moved, which a locked pointer does not show.
            Event::DeviceEvent {
                event: DeviceEvent::MouseMotion { delta },
            } => {
                if let Some(view) = self.locked.and_then(|id| self.views.get_mut(&id)) {
                    view.turn(delta.0 as f32, delta.1 as f32);
                }
            }
            // All is handled and drawn: say how long to sleep.
            Event::AboutToWait => {
                if let Some(since) = &mut self.spin {
                    self.angle += since.elapsed().as_secs_f32();
                    *since = Instant::now();
                }
                if self.spin.is_some() || self.limit.is_some() {
                    self.redraw();
                }
                target.set_control_flow(ControlFlow::Wait);
            }
            Event::LoopExiting => println!("{} frames", self.frames),
            _ => {}
        }
    }

    fn window(&mut self, id: WindowId, event: WindowEvent, target: &ActiveEventLoop) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                self.views.remove(&id);
                match self.views.values().next() {
                    Some(view) => self.wake_one_of(&view.window),
                    None => target.exit(),
                }
            }
            WindowEvent::Resized(size) => {
                view.renderer.resize(size.width, size.height);
                view.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let color = self.colors.try_iter().last();
                if let Some(cube) = self.scene.get_mut(self.cube) {
                    cube.quaternion = Euler::new(0.0, self.angle, 0.0).to_quaternion();
                    if let (Some(hex), ObjectKind::Mesh(mesh)) = (color, &mut cube.kind) {
                        let new = StandardMaterial::new(Color::from_hex(hex)).with_roughness(0.4);
                        mesh.material = Arc::new(new.into());
                    }
                }
                view.draw(&mut self.scene);
                self.frames += 1;
                if self.limit.is_some_and(|n| self.frames >= n) {
                    target.exit();
                }
                if color.is_some() {
                    self.redraw(); // the other windows show it too
                }
            }
            WindowEvent::CursorMoved { position } => {
                if let Some((_, from)) = self.drag.filter(|d| d.0 == id) {
                    view.turn((position.x - from.x) as f32, (position.y - from.y) as f32);
                    self.drag = Some((id, position));
                }
                self.pointer = position;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
            } => self.drag = state.is_pressed().then_some((id, self.pointer)),
            WindowEvent::Touch(touch) => {
                if let (TouchPhase::Moved, Some((_, from))) = (touch.phase, self.drag) {
                    let to = touch.location;
                    view.turn((to.x - from.x) as f32, (to.y - from.y) as f32);
                }
                let down = matches!(touch.phase, TouchPhase::Started | TouchPhase::Moved);
                self.drag = down.then_some((id, touch.location));
            }
            WindowEvent::MouseWheel { delta, .. } => view.closer(match delta {
                MouseScrollDelta::LineDelta(_, y) => y * 0.1,
                MouseScrollDelta::PixelDelta(by) => by.y as f32 * 0.002,
            }),
            WindowEvent::PinchGesture { delta, .. } => view.closer(delta as f32),
            WindowEvent::KeyboardInput { event } if event.state == ElementState::Pressed => {
                match event.logical_key.as_ref() {
                    Key::Named(NamedKey::ArrowLeft) => view.turn(-20.0, 0.0),
                    Key::Named(NamedKey::ArrowRight) => view.turn(20.0, 0.0),
                    Key::Named(NamedKey::ArrowUp) => view.turn(0.0, 20.0),
                    Key::Named(NamedKey::ArrowDown) => view.turn(0.0, -20.0),
                    Key::Named(NamedKey::Escape) if self.locked.is_some() => self.unlock(),
                    Key::Named(NamedKey::Escape) => target.exit(),
                    _ if event.repeat => {}
                    Key::Named(NamedKey::Space) => {
                        self.spin = match self.spin {
                            Some(_) => None,
                            None => Some(Instant::now()),
                        };
                    }
                    Key::Character("f" | "F") => {
                        view.window.set_fullscreen(!view.window.is_fullscreen());
                    }
                    Key::Character("l" | "L") => {
                        // X11 only keeps it inside the window.
                        let grabbed = view
                            .window
                            .set_cursor_grab(CursorGrabMode::Locked)
                            .or_else(|_| view.window.set_cursor_grab(CursorGrabMode::Confined));
                        match grabbed {
                            Ok(()) => {
                                view.window.set_cursor_visible(false);
                                self.locked = Some(id);
                            }
                            Err(e) => eprintln!("the pointer stays free: {e}"),
                        }
                    }
                    Key::Character("n" | "N") => self.open(target),
                    _ => {}
                }
            }
            WindowEvent::Focused(false) if self.locked == Some(id) => self.unlock(),
            WindowEvent::DroppedFile(path) => {
                view.window.set_title(&path.display().to_string());
            }
            _ => {}
        }
    }

    fn unlock(&mut self) {
        if let Some(view) = self.locked.take().and_then(|id| self.views.get(&id)) {
            let _ = view.window.set_cursor_grab(CursorGrabMode::None);
            view.window.set_cursor_visible(true);
        }
    }

    fn redraw(&self) {
        for view in self.views.values() {
            view.window.request_redraw();
        }
    }
}

fn main() {
    env_logger::init();
    let mut args = std::env::args().skip_while(|a| a != "--frames").skip(1);
    let mut app = App::new(args.next().and_then(|n| n.parse().ok()));
    if let Err(e) = event_loop::run(move |event, target| app.handle(event, target)) {
        eprintln!("{e}");
    }
}
