//! Cloth: the six scenes of the browser demo (`web/examples/cloth.html`),
//! simulated natively and rendered headless into one sheet — a cotton flag
//! in gusty wind, silk and denim on a Cusick drape tester, a gathered velvet
//! curtain, linen on a rolling ball, chiffon dropped into a pile with
//! self-collision, and a wool banner torn by a pendulum.
//!
//! ```text
//! cargo run --release --example cloth [-- out/cloth.png]
//! cargo run --release --example cloth -- --tile 1 out/table.png   # one scene
//! cargo run --release --example cloth -- --solver nedo   # or descent, xpbd
//! ```
//!
//! Prints each fabric's bending length and the drape coefficients measured
//! on the table, as Cusick's drape tester would.

use threers::cloth::{self, Cloth, ClothScene, Fabric, Shape, Solver};
use threers::geometries::RoundedBoxGeometry;
use threers::{
    encode_png, CapsuleGeometry, Color, CylinderGeometry, DirectionalLight, HemisphereLight, Mesh,
    Object3D, PerspectiveCamera, PhysicalMaterial, PlaneGeometry, Quaternion, Scene,
    SphereGeometry, StandardMaterial, Vector3,
};

/// A scene, its fabric, how long to run it, and the fabric's colour and
/// sheen (strength, colour).
struct Shot {
    scene: &'static str,
    fabric: Fabric,
    seconds: f32,
    color: Color,
    sheen: (f32, Color),
    roughness: f32,
}

fn shots() -> Vec<Shot> {
    let c = |r: f32, g: f32, b: f32| Color::new(r, g, b);
    vec![
        Shot {
            scene: "flag",
            fabric: Fabric::COTTON,
            seconds: 3.0,
            color: c(0.62, 0.05, 0.07),
            sheen: (0.3, c(1.0, 0.9, 0.9)),
            roughness: 0.85,
        },
        Shot {
            scene: "table",
            fabric: Fabric::SILK,
            seconds: 4.0,
            color: c(0.02, 0.24, 0.18),
            sheen: (0.9, c(0.6, 0.95, 0.85)),
            roughness: 0.3,
        },
        Shot {
            scene: "table",
            fabric: Fabric::DENIM,
            seconds: 4.0,
            color: c(0.05, 0.09, 0.22),
            sheen: (0.25, c(0.7, 0.78, 0.9)),
            roughness: 0.85,
        },
        Shot {
            scene: "curtain",
            fabric: Fabric::VELVET,
            seconds: 3.0,
            color: c(0.32, 0.01, 0.04),
            sheen: (1.0, c(1.0, 0.45, 0.55)),
            roughness: 0.9,
        },
        Shot {
            scene: "ball",
            fabric: Fabric::LINEN,
            seconds: 3.5,
            color: c(0.62, 0.55, 0.42),
            sheen: (0.25, c(1.0, 0.96, 0.88)),
            roughness: 0.9,
        },
        Shot {
            scene: "pile",
            fabric: Fabric::CHIFFON,
            seconds: 3.5,
            color: c(0.86, 0.52, 0.58),
            sheen: (0.7, c(1.0, 0.9, 0.92)),
            roughness: 0.75,
        },
        Shot {
            scene: "tear",
            fabric: Fabric::WOOL,
            seconds: 2.4,
            color: c(0.06, 0.2, 0.14),
            sheen: (0.5, c(0.78, 0.84, 0.78)),
            roughness: 0.95,
        },
    ]
}

fn v(p: cloth::Vec3) -> Vector3 {
    Vector3::new(p.x, p.y, p.z)
}

/// A rotation's quaternion from its frame's axes.
fn quaternion(f: &cloth::Frame) -> Quaternion {
    let (m00, m10, m20) = (f.x.x, f.x.y, f.x.z);
    let (m01, m11, m21) = (f.y.x, f.y.y, f.y.z);
    let (m02, m12, m22) = (f.z.x, f.z.y, f.z.z);
    let tr = m00 + m11 + m22;
    if tr > 0.0 {
        let s = 0.5 / (tr + 1.0).sqrt();
        Quaternion::new((m21 - m12) * s, (m02 - m20) * s, (m10 - m01) * s, 0.25 / s)
    } else if m00 > m11 && m00 > m22 {
        let s = 2.0 * (1.0 + m00 - m11 - m22).sqrt();
        Quaternion::new(0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s)
    } else if m11 > m22 {
        let s = 2.0 * (1.0 + m11 - m00 - m22).sqrt();
        Quaternion::new((m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s)
    } else {
        let s = 2.0 * (1.0 + m22 - m00 - m11).sqrt();
        Quaternion::new((m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s)
    }
}

fn simulate(shot: &Shot, solver: Solver) -> ClothScene {
    let mut s = ClothScene::build(shot.scene, shot.fabric, 1.0).expect("scene");
    s.cloth.settings.solver = solver;
    let frames = (shot.seconds * 60.0) as usize;
    for _ in 0..frames {
        s.step(1.0 / 60.0);
    }
    s
}

fn stage(shot: &Shot, s: &ClothScene) -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::new(0.045, 0.05, 0.065);
    scene.add_light(HemisphereLight::new(
        Color::new(0.87, 0.9, 0.96),
        Color::new(0.23, 0.2, 0.16),
        0.9,
    ));
    let mut sun = DirectionalLight::new(Color::new(1.0, 0.95, 0.88), 2.6)
        .with_direction(Vector3::new(0.45, -0.85, -0.55).normalize());
    sun.cast_shadow = true;
    sun.shadow.camera_size = 7.0;
    scene.add_light(sun);

    let mut floor = StandardMaterial::new(Color::new(0.14, 0.15, 0.18));
    floor.roughness = 0.95;
    let mut ground = Object3D::mesh(Mesh::new(PlaneGeometry::new(30.0, 30.0), floor.into()));
    ground.quaternion =
        Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), -core::f32::consts::FRAC_PI_2);
    ground.receive_shadow = true;
    scene.add(ground);

    let mut mat = PhysicalMaterial::new(shot.color).with_sheen(shot.sheen.0, shot.sheen.1, 0.4);
    mat.roughness = shot.roughness;
    mat.side = 2;
    let mut fabric = Object3D::mesh(Mesh::new(cloth::geometry(&s.cloth), mat.into()));
    fabric.cast_shadow = true;
    fabric.receive_shadow = true;
    scene.add(fabric);

    add_props(&mut scene, &s.cloth);
    scene
}

fn add_props(scene: &mut Scene, c: &Cloth) {
    for col in c.colliders() {
        let geometry = match col.shape {
            Shape::Plane { .. } => continue,
            Shape::Sphere { radius } => SphereGeometry::new(radius * 0.985, 48, 24),
            Shape::Capsule {
                half_length,
                radius,
            } => CapsuleGeometry::new(radius * 0.97, 2.0 * half_length, 8, 24),
            Shape::Cylinder {
                radius,
                half_height,
                ..
            } => CylinderGeometry::new(
                radius * 0.99,
                radius * 0.99,
                2.0 * half_height,
                72,
                1,
                false,
                0.0,
                core::f32::consts::TAU,
            ),
            Shape::Box { half, rounding } => RoundedBoxGeometry::new(
                2.0 * half.x as f64 * 0.99,
                2.0 * half.y as f64 * 0.99,
                2.0 * half.z as f64 * 0.99,
                3,
                rounding as f64,
            ),
        };
        let mut m = StandardMaterial::new(Color::new(0.42, 0.36, 0.29));
        m.roughness = 0.6;
        let mut o = Object3D::mesh(Mesh::new(geometry, m.into()));
        o.position = v(col.pose.position);
        o.quaternion = quaternion(&col.pose.frame);
        o.cast_shadow = true;
        o.receive_shadow = true;
        scene.add(o);
    }
}

fn camera(s: &ClothScene, aspect: f32) -> PerspectiveCamera {
    let mut cam = PerspectiveCamera::new(40.0, aspect, 0.05, 60.0);
    cam.position = Vector3::new(s.eye[0], s.eye[1], s.eye[2]);
    cam.look_at(Vector3::new(s.target[0], s.target[1], s.target[2]));
    cam
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tile: Option<usize> = args
        .iter()
        .position(|a| a == "--tile")
        .and_then(|i| args.get(i + 1))
        .and_then(|t| t.parse().ok());
    let solver = args
        .iter()
        .position(|a| a == "--solver")
        .and_then(|i| args.get(i + 1))
        .map_or(Solver::Xpbd, |n| {
            Solver::by_name(n).expect("--solver: xpbd, descent or nedo")
        });
    let out = args
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            !a.starts_with("--")
                && !(*i > 0 && ["--tile", "--solver"].contains(&args[i - 1].as_str()))
        })
        .map(|(_, a)| a.clone())
        .next()
        .unwrap_or_else(|| "out/cloth.png".into());
    if let Some(dir) = std::path::Path::new(&out).parent() {
        let _ = std::fs::create_dir_all(dir);
    }

    println!(
        "{:<8} {:>7} {:>9} {:>9} {:>10}",
        "fabric", "g/m²", "warp N/m", "bias N/m", "c (mm)"
    );
    for f in Fabric::ALL {
        println!(
            "{:<8} {:>7.0} {:>9.0} {:>9.0} {:>10.1}",
            f.name,
            f.density * 1000.0,
            f.warp_stiffness,
            f.stiffness_at(core::f32::consts::FRAC_PI_4),
            f.bending_length(9.81) * 1000.0
        );
    }

    let all = shots();
    let chosen: Vec<&Shot> = match tile {
        Some(i) => vec![all.get(i).expect("--tile: 0 to 6")],
        None => all.iter().collect(),
    };
    let (tw, th) = if tile.is_some() {
        (960u32, 600u32)
    } else {
        (800u32, 500u32)
    };
    let mut renderer = match threers::HeadlessRenderer::builder()
        .size(tw, th)
        .supersample(2)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("headless renderer unavailable ({e})");
            std::process::exit(2);
        }
    };
    let (rw, rh) = renderer.render_size();
    let columns = if chosen.len() == 1 { 1 } else { 4 };
    let rows = chosen.len().div_ceil(columns);
    let (sw, sh) = (rw as usize * columns, rh as usize * rows);
    let mut sheet = vec![0u8; sw * sh * 4];
    for k in 0..sheet.len() / 4 {
        sheet[4 * k..4 * k + 4].copy_from_slice(&[11, 13, 17, 255]);
    }
    for (n, shot) in chosen.iter().enumerate() {
        let t = std::time::Instant::now();
        let s = simulate(shot, solver);
        let ms = t.elapsed().as_secs_f64() * 1000.0 / (shot.seconds as f64 * 60.0);
        let drape = s
            .drape_coefficient()
            .map(|d| format!(", drape coefficient {d:.2}"))
            .unwrap_or_default();
        println!(
            "{:<8} {:<8} {} particles, {:.2} ms a frame{drape}, {} torn",
            shot.scene,
            shot.fabric.name,
            s.cloth.particle_count(),
            ms,
            s.cloth.stats().torn
        );
        let mut scene = stage(shot, &s);
        let cam = camera(&s, tw as f32 / th as f32);
        let rgba = renderer.render_to_rgba(&mut scene, &cam);
        let (cx, cy) = (n % columns, n / columns);
        for y in 0..rh as usize {
            let src = &rgba[y * rw as usize * 4..(y + 1) * rw as usize * 4];
            let row = (cy * rh as usize + y) * sw + cx * rw as usize;
            sheet[row * 4..row * 4 + src.len()].copy_from_slice(src);
        }
    }
    std::fs::write(&out, encode_png(sw as u32, sh as u32, &sheet)).expect("write png");
    println!("wrote {out} ({sw}x{sh})");
}
