//! A **walking quadruped robot** CAD assembly, 542 parts, two ways: exploded
//! level by level through its part tree, or walking under MuJoCo physics
//! (`threers_physics::mj`). The browser page (`web/quadruped.html`, built by
//! `crates/threers-quadruped/build.sh`) drives the same `robot` and `sim`
//! modules.
//!
//! The model is a downloaded asset, not part of the repository. Point
//! `QUADRUPED` at a folder holding
//!
//! - `quadruped-display.glb` (or the gzipped `quadruped-display.glb.gz`):
//!   one mesh per part, `EXT_meshopt_compression` + `KHR_mesh_quantization`,
//!   no normals;
//! - `quadruped-display.json` (optional): each part's name and material
//!   (`steel`, `black`, `paint`, `alloy`, `rubber`, `glass`);
//! - `quadruped-hierarchy.json` (optional for the explode, needed for the
//!   simulation): the assembly tree, four levels deep. Level 1 is the
//!   chassis and the four legs, the levels below their sub-assemblies.
//!
//! `web/quadruped/` is such a folder once `bash web/scripts/site-media.sh
//! fetch` has run.
//!
//! ```text
//! QUADRUPED=web/quadruped cargo run --release -p threers-quadruped --example quadruped_robot
//! QUADRUPED=web/quadruped cargo run --release -p threers-quadruped --example quadruped_robot -- --png out/quadruped.png
//! QUADRUPED=web/quadruped cargo run --release -p threers-quadruped --example quadruped_robot -- --sim-png out/quadruped-sim.png
//! ```
//!
//! Window: left-drag orbit · right-drag pan · scroll zoom · `S` explode view /
//! simulation · `C` colour by material / part / level-1 group · `Space`
//! turntable. Exploding: `E` one more level (wraps back to assembled).
//! Simulating: `W` trot / stand · `←` `→` steer · `R` reset.
//!
//! `--png` renders three panels headlessly (assembled, fully exploded,
//! exploded and coloured by group); `--sim-png` three of the simulation
//! (standing, then two moments of the trot). `--no-env` with either lights
//! them as the browser page does, without the room environment.

use std::path::{Path, PathBuf};

use threers::{Antialias, HeadlessRenderer, PerspectiveCamera, Scene};
use threers_quadruped::robot::{
    add_floor, camera_for, follow, lit_scene, Colouring, Explode, Framing, Robot,
};
use threers_quadruped::sim::Sim;

fn model_dir() -> PathBuf {
    let Some(dir) = std::env::var_os("QUADRUPED") else {
        eprintln!(
            "set QUADRUPED to the folder holding quadruped-display.glb (see the example's docs)"
        );
        std::process::exit(2);
    };
    PathBuf::from(dir)
}

fn read_glb(dir: &Path) -> Vec<u8> {
    let plain = dir.join("quadruped-display.glb");
    if let Ok(bytes) = std::fs::read(&plain) {
        return bytes;
    }
    let gz = dir.join("quadruped-display.glb.gz");
    let bytes = std::fs::read(&gz).unwrap_or_else(|_| {
        eprintln!("neither {} nor {} exists", plain.display(), gz.display());
        std::process::exit(2);
    });
    gunzip(&bytes).unwrap_or_else(|e| {
        eprintln!("{}: {e}", gz.display());
        std::process::exit(2);
    })
}

/// A gzip member's payload (RFC 1952): skip the header, inflate the rest.
fn gunzip(b: &[u8]) -> Result<Vec<u8>, String> {
    if b.len() < 18 || b[0] != 0x1f || b[1] != 0x8b || b[2] != 8 {
        return Err("not a gzip stream".into());
    }
    let flags = b[3];
    let mut at = 10;
    if flags & 4 != 0 {
        let xlen = u16::from_le_bytes([b[at], b[at + 1]]) as usize;
        at += 2 + xlen;
    }
    for bit in [8u8, 16] {
        // FNAME, FCOMMENT: zero-terminated strings.
        if flags & bit != 0 {
            at += b[at..].iter().position(|&c| c == 0).ok_or("bad header")? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2; // FHCRC
    }
    threers::loaders::deflate::inflate_raw(&b[at..]).map_err(|e| format!("{e:?}"))
}

fn load() -> Robot {
    let dir = model_dir();
    let t0 = std::time::Instant::now();
    let glb = read_glb(&dir);
    let meta = std::fs::read_to_string(dir.join("quadruped-display.json")).ok();
    let hierarchy = std::fs::read_to_string(dir.join("quadruped-hierarchy.json")).ok();
    let robot = Robot::parse(&glb, meta.as_deref(), hierarchy.as_deref()).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    for note in &robot.notes {
        eprintln!("{note}");
    }
    for line in robot.summary() {
        println!("{line}");
    }
    println!("  loaded in {:.1} s", t0.elapsed().as_secs_f32());
    robot
}

fn headless(w: u32, h: u32) -> HeadlessRenderer {
    match HeadlessRenderer::builder()
        .size(w, h)
        .antialias(Antialias::High)
        .build()
    {
        Ok(hr) => hr,
        Err(e) => {
            eprintln!("headless renderer unavailable ({e}): needs a GPU adapter");
            std::process::exit(2);
        }
    }
}

/// Render `panels` side by side into one PNG at `out`: each sets the scene
/// up and returns the camera to draw it from.
fn contact_sheet(
    out: &str,
    scene: &mut Scene,
    (w, h): (u32, u32),
    panels: &mut [&mut dyn FnMut(&mut Scene) -> PerspectiveCamera],
) {
    let mut hr = headless(w, h);
    let n = panels.len();
    let mut sheet = vec![0u8; (w as usize * n) * h as usize * 4];
    let stride = w as usize * 4;
    for (k, panel) in panels.iter_mut().enumerate() {
        let cam = panel(scene);
        let rgba = hr.render_antialiased(scene, &cam);
        for y in 0..h as usize {
            let dst = (y * n * w as usize + k * w as usize) * 4;
            sheet[dst..dst + stride].copy_from_slice(&rgba[y * stride..(y + 1) * stride]);
        }
    }
    if let Some(parent) = Path::new(out).parent() {
        std::fs::create_dir_all(parent).ok();
    }
    std::fs::write(out, threers::encode_png(w * n as u32, h, &sheet)).expect("write the PNG");
    println!("wrote {out}");
}

fn render_png(out: &str, environment: bool) {
    let mut robot = load();
    robot.env_lit = environment;
    let mut scene = lit_scene(environment);
    robot.add_to(&mut scene, Colouring::Material);
    let (w, h) = (900u32, 760u32);
    let aspect = w as f32 / h as f32;
    let top = robot.levels();
    let r = &robot;
    contact_sheet(
        out,
        &mut scene,
        (w, h),
        &mut [
            &mut |s: &mut Scene| {
                r.place(s, 0.0);
                camera_for(r, aspect, 0)
            },
            &mut |s: &mut Scene| {
                r.place(s, top as f32);
                camera_for(r, aspect, top)
            },
            &mut |s: &mut Scene| {
                r.recolour(s, Colouring::Group);
                camera_for(r, aspect, top)
            },
        ],
    );
}

/// The simulation, headless: standing, then two moments a quarter period
/// apart in the trot, the camera following.
fn render_sim_png(out: &str, environment: bool) {
    let mut robot = load();
    robot.env_lit = environment;
    let sim = Sim::new(&robot).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    for line in sim.describe() {
        println!("{line}");
    }
    let mut scene = lit_scene(environment);
    robot.add_to(&mut scene, Colouring::Material);
    let floor = add_floor(&mut scene, sim.floor);
    if let Some(o) = scene.get_mut(floor) {
        o.visible = true;
    }
    let (w, h) = (900u32, 760u32);
    let aspect = w as f32 / h as f32;
    let shot = |sim: &Sim, robot: &Robot, s: &mut Scene, dist: f32| {
        robot.pose(s, &sim.part_poses());
        let mut cam = camera_for(robot, aspect, 0);
        let offset = (cam.position - cam.target).normalize() * dist;
        cam.target = sim.torso();
        cam.position = cam.target + offset;
        cam
    };
    let step = |sim: &mut Sim, secs: f32| {
        for _ in 0..(secs * 60.0).round() as usize {
            sim.advance(1.0 / 60.0);
        }
    };
    let (sim, r) = (std::cell::RefCell::new(sim), &robot);
    contact_sheet(
        out,
        &mut scene,
        (w, h),
        &mut [
            &mut |s: &mut Scene| {
                let mut sim = sim.borrow_mut();
                step(&mut sim, 1.0);
                println!("standing: torso {:?}", sim.torso());
                shot(&sim, r, s, 1.1)
            },
            &mut |s: &mut Scene| {
                let mut sim = sim.borrow_mut();
                sim.set_walking(true);
                step(&mut sim, 3.0);
                println!("trotting 3 s: torso {:?}", sim.torso());
                shot(&sim, r, s, 1.1)
            },
            &mut |s: &mut Scene| {
                let mut sim = sim.borrow_mut();
                step(&mut sim, 0.125);
                println!("a quarter period on: torso {:?}", sim.torso());
                shot(&sim, r, s, 0.7)
            },
        ],
    );
}

fn run_window() {
    use threers::cameras::Camera;
    use threers::renderer::WindowRenderer;
    use threers::window::event::{ElementState, Event, MouseButton, MouseScrollDelta, WindowEvent};
    use threers::window::keyboard::{Key, NamedKey};
    use threers::{OrbitControls, PointerEvent};

    let mut robot = load();
    let mut sim = match Sim::new(&robot) {
        Ok(sim) => Some(sim),
        Err(e) => {
            eprintln!("no simulation: {e}");
            None
        }
    };
    let attributes = threers::window::Window::default_attributes()
        .with_title("threers — quadruped robot (S simulate · E explode · C colours)")
        .with_inner_size(threers::window::dpi::LogicalSize::new(1200, 860));
    threers::sketch::run_window(attributes, move |window| {
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        let mut scene = lit_scene(true);
        let mut mode = Colouring::Material;
        robot.add_to(&mut scene, mode);
        let floor = add_floor(&mut scene, sim.as_ref().map_or(0.0, |s| s.floor));

        let mut camera = camera_for(&robot, view.aspect(), 1);
        let mut controls = OrbitControls::new(&camera);
        controls.enable_damping = true;
        controls.auto_rotate = true;
        controls.auto_rotate_speed = std::f32::consts::TAU / 40.0;
        controls.min_distance = robot.radius * 0.3;
        controls.max_distance = robot.radius * 20.0;

        let (mut rotating, mut panning) = (false, false);
        let mut last_cursor: Option<(f64, f64)> = None;
        let mut explode = Explode::new();
        let mut framing = Framing::new();
        let mut simulating = false;
        let mut last_frame = std::time::Instant::now();
        let win = window.clone();

        move |event, target| {
            let Event::WindowEvent { event, window_id } = event else {
                return;
            };
            if window_id != win.id() {
                return;
            }
            let viewport = {
                let (w, h) = view.size();
                (w as f32, h as f32)
            };
            match event {
                WindowEvent::CloseRequested => target.exit(),
                WindowEvent::Resized(size) => {
                    view.resize(size.width, size.height);
                    camera.set_aspect(view.aspect());
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    let pressed = event.state == ElementState::Pressed;
                    let key = |c: &str| matches!(&event.logical_key, Key::Character(k) if k.eq_ignore_ascii_case(c));
                    if let Some(sim) = sim.as_mut() {
                        match &event.logical_key {
                            Key::Named(NamedKey::ArrowLeft) => {
                                sim.set_turn(if pressed { -1.0 } else { 0.0 })
                            }
                            Key::Named(NamedKey::ArrowRight) => {
                                sim.set_turn(if pressed { 1.0 } else { 0.0 })
                            }
                            _ => {}
                        }
                    }
                    if !pressed || event.repeat {
                        return;
                    }
                    if key("s") && sim.is_some() {
                        simulating = !simulating;
                        explode.target = 0;
                        explode.level = 0.0;
                        robot.place(&mut scene, 0.0);
                        if let Some(o) = scene.get_mut(floor) {
                            o.visible = simulating;
                        }
                        if let Some(sim) = sim.as_mut() {
                            sim.reset();
                            sim.set_walking(simulating);
                        }
                        framing.aim(&robot, view.aspect(), 0);
                        println!(
                            "{}",
                            if simulating {
                                "simulating: trotting"
                            } else {
                                "exploded view"
                            }
                        );
                    } else if key("e") && !simulating {
                        let level = explode.step(robot.levels());
                        framing.aim(&robot, view.aspect(), level.max(1));
                        println!("explode: {}", robot.level_label(level));
                    } else if key("w") && simulating {
                        if let Some(sim) = sim.as_mut() {
                            let on = !sim.walking();
                            sim.set_walking(on);
                            println!("{}", if on { "trotting" } else { "standing" });
                        }
                    } else if key("r") && simulating {
                        if let Some(sim) = sim.as_mut() {
                            sim.reset();
                        }
                    } else if key("c") {
                        mode = mode.next();
                        robot.recolour(&mut scene, mode);
                    } else if event.logical_key == Key::Named(NamedKey::Space) {
                        controls.auto_rotate = !controls.auto_rotate;
                    }
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    let pressed = state == ElementState::Pressed;
                    match button {
                        MouseButton::Left => rotating = pressed,
                        MouseButton::Right => panning = pressed,
                        _ => {}
                    }
                    if pressed {
                        controls.auto_rotate = false;
                        framing.cancel();
                    } else {
                        last_cursor = None;
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    let p = (position.x, position.y);
                    if let Some(l) = last_cursor.filter(|_| rotating || panning) {
                        let ev = PointerEvent {
                            dx: (p.0 - l.0) as f32,
                            dy: (p.1 - l.1) as f32,
                            rotating,
                            panning,
                            ..Default::default()
                        };
                        controls.update_dt(ev, &mut camera, viewport, 0.0);
                    }
                    last_cursor = (rotating || panning).then_some(p);
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    let wheel = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y * 40.0,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32,
                    };
                    let ev = PointerEvent {
                        wheel,
                        ..Default::default()
                    };
                    framing.cancel();
                    controls.update_dt(ev, &mut camera, viewport, 0.0);
                }
                WindowEvent::RedrawRequested => {
                    let now = std::time::Instant::now();
                    let dt = (now - last_frame).as_secs_f32().min(0.1);
                    last_frame = now;
                    match sim.as_mut().filter(|_| simulating) {
                        Some(sim) => {
                            sim.advance(dt);
                            robot.pose(&mut scene, &sim.part_poses());
                            framing.advance(dt, &mut camera, &mut controls);
                            follow(&mut camera, &mut controls, sim.torso());
                        }
                        None => {
                            explode.advance(dt, robot.levels());
                            robot.place(&mut scene, explode.level);
                            framing.advance(dt, &mut camera, &mut controls);
                        }
                    }
                    controls.update_dt(PointerEvent::default(), &mut camera, viewport, dt);
                    view.render(&mut scene, &camera);
                    win.request_redraw();
                }
                _ => {}
            }
        }
    });
}

fn main() {
    env_logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let environment = !args.iter().any(|a| a == "--no-env");
    let out_after = |flag: &str, default: &str| {
        args.iter().position(|a| a == flag).map(|i| {
            args.get(i + 1)
                .filter(|a| !a.starts_with("--"))
                .cloned()
                .unwrap_or_else(|| default.into())
        })
    };
    if let Some(out) = out_after("--png", "out/quadruped.png") {
        render_png(&out, environment);
    } else if let Some(out) = out_after("--sim-png", "out/quadruped-sim.png") {
        render_sim_png(&out, environment);
    } else {
        run_window();
    }
}
