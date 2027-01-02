//! A dam break, twice: water, with the spray and foam it throws up, and
//! honey, which is the same liquid with a viscosity.
//!
//! ```text
//! cargo run --release --example flip_liquid
//! cargo run --release --example flip_liquid -- 0.03   # coarser cells, quicker
//! ```
//!
//! A column of liquid at one end of a tank is let go and runs into a pillar.
//! Each row of `out/flip_liquid.svg` is one liquid at three moments, its
//! surface meshed and drawn as flat lit faces; `out/flip_liquid.vdb` is the water as
//! it ends, for Blender or Houdini. Nothing here needs a GPU.

use threers::flip::{FlipLiquid, FlipOptions, WhiteKind, Whitewater, WhitewaterOptions};
use threers::lights::{AmbientLight, DirectionalLight};
use threers::prelude::*;
use threers::renderers::{SvgOptions, SvgRenderer};

/// The tank, from the origin.
const TANK: Vector3 = Vector3::new(1.2, 0.6, 0.4);
/// The pillar's middle on the floor, and half its size.
const PILLAR: (Vector3, Vector3) = (
    Vector3::new(0.78, 0.15, 0.2),
    Vector3::new(0.05, 0.15, 0.05),
);
/// The moments drawn, in seconds.
const MOMENTS: [f32; 3] = [0.3, 0.7, 1.6];
/// One picture, in pixels.
const PANEL: (u32, u32) = (560, 380);
const FPS: f32 = 60.0;

/// The distance to a box, negative inside it.
fn box_distance(p: Vector3, (middle, half): (Vector3, Vector3)) -> f32 {
    let q = Vector3::new(
        (p.x - middle.x).abs() - half.x,
        (p.y - middle.y).abs() - half.y,
        (p.z - middle.z).abs() - half.z,
    );
    q.max(Vector3::ZERO).length() + q.x.max(q.y).max(q.z).min(0.0)
}

/// What is drawn of a moment: the liquid, as an SVG of its own, and its
/// whitewater.
struct Moment {
    picture: String,
    /// Where each white particle is in the picture, and whether it is spray.
    white: Vec<(Vector2, bool)>,
}

fn camera() -> PerspectiveCamera {
    let mut camera = PerspectiveCamera::new(30.0, PANEL.0 as f32 / PANEL.1 as f32, 0.05, 20.0);
    camera.position = Vector3::new(0.25, 1.05, 2.35);
    camera.look_at(Vector3::new(0.6, 0.2, 0.2));
    camera
}

/// A place in the picture.
fn pixel(camera: &PerspectiveCamera, p: Vector3) -> Vector2 {
    let n = p
        .apply_matrix4(&camera.view_matrix())
        .apply_matrix4(&camera.projection_matrix());
    Vector2::new(
        (n.x + 1.0) * 0.5 * PANEL.0 as f32,
        (1.0 - n.y) * 0.5 * PANEL.1 as f32,
    )
}

/// The liquid's surface and the pillar, lit and drawn as flat faces.
fn draw(liquid: &FlipLiquid, white: Option<&Whitewater>, colour: Color) -> Moment {
    let camera = camera();
    let surface = liquid.mesh(1);
    let mut geometry = BufferGeometry::new();
    geometry.set_attribute(
        "position",
        BufferAttribute::new(surface.positions.iter().flatten().copied().collect(), 3),
    );
    geometry.set_attribute(
        "normal",
        BufferAttribute::new(surface.normals.iter().flatten().copied().collect(), 3),
    );
    geometry.set_index(surface.indices.clone());

    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        geometry,
        StandardMaterial::new(colour).into(),
    )));
    let (middle, half) = PILLAR;
    let mut pillar = Object3D::mesh(Mesh::new(
        BoxGeometry::new(half.x * 2.0, half.y * 2.0, half.z * 2.0),
        StandardMaterial::new(Color::from_hex(0xd8d2c4)).into(),
    ));
    pillar.position = middle;
    scene.add(pillar);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.55));
    let mut sun = DirectionalLight::new(Color::WHITE, 2.2);
    sun.direction = Vector3::new(-0.35, -1.0, -0.45).normalize();
    scene.add_light(sun);

    // No paper of its own: the panels share the page's.
    let options = SvgOptions {
        background: false,
        precision: 1,
        ..Default::default()
    };
    let picture = SvgRenderer::new(PANEL.0, PANEL.1)
        .with_options(options)
        .render_to_string(&mut scene, &camera);
    let white = white.map_or(Vec::new(), |w| {
        // Bubbles are under the surface, out of sight.
        let at = w.positions().iter().zip(w.kinds());
        at.filter(|(_, kind)| **kind != WhiteKind::Bubble)
            .map(|(p, kind)| (pixel(&camera, *p), *kind == WhiteKind::Spray))
            .collect()
    });
    Moment { picture, white }
}

/// The tank's twelve edges, as one SVG path.
fn tank_outline() -> String {
    let camera = camera();
    let corner = |k: usize| {
        let on = |bit: usize, size: f32| if k >> bit & 1 == 1 { size } else { 0.0 };
        pixel(
            &camera,
            Vector3::new(on(0, TANK.x), on(1, TANK.y), on(2, TANK.z)),
        )
    };
    let mut d = String::new();
    for k in 0..8usize {
        for bit in 0..3 {
            if k >> bit & 1 == 0 {
                let (a, b) = (corner(k), corner(k | 1 << bit));
                d.push_str(&format!("M{:.1} {:.1}L{:.1} {:.1}", a.x, a.y, b.x, b.y));
            }
        }
    }
    format!("<path d=\"{d}\" fill=\"none\" stroke=\"#8b96a2\" stroke-width=\"0.8\"/>\n")
}

/// Lets a column of liquid go and draws it at each of [`MOMENTS`].
fn dam_break(
    name: &str,
    cell: f32,
    viscosity: f32,
    whitewater: bool,
    ink: Color,
) -> (Vec<Moment>, FlipLiquid) {
    let options = FlipOptions {
        viscosity,
        ..Default::default()
    };
    let mut tank = FlipLiquid::new(Vector3::ZERO, TANK, cell, options);
    tank.block(&|p| box_distance(p, PILLAR));
    tank.fill(&|p: Vector3| (p.x - 0.35).max(p.y - 0.45));
    let mut white = whitewater.then(|| {
        Whitewater::new(WhitewaterOptions {
            churn_rate: 80.0,
            crest_rate: 80.0,
            ..Default::default()
        })
    });

    let started = std::time::Instant::now();
    let mut moments = Vec::new();
    let mut frame = 0;
    for until in MOMENTS {
        while (frame as f32) < until * FPS {
            tank.step(1.0 / FPS);
            if let Some(white) = &mut white {
                white.step(&tank, 1.0 / FPS);
            }
            frame += 1;
        }
        moments.push(draw(&tank, white.as_ref(), ink));
    }
    let [nx, ny, nz] = tank.cells();
    println!(
        "{name}: {} particles in {nx}×{ny}×{nz} cells, {frame} frames in {:.1} s{}",
        tank.count(),
        started.elapsed().as_secs_f32(),
        white.map_or(String::new(), |w| format!(
            ", {} spray, {} foam, {} bubbles",
            w.count_of(WhiteKind::Spray),
            w.count_of(WhiteKind::Foam),
            w.count_of(WhiteKind::Bubble)
        )),
    );
    (moments, tank)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cell = std::env::args()
        .nth(1)
        .and_then(|a| a.parse::<f32>().ok())
        .filter(|c| (0.01..=0.1).contains(c))
        .unwrap_or(0.02);
    let rows = [
        ("water", 0.0, true, Color::from_hex(0x2f86c9)),
        ("honey", 0.02, false, Color::from_hex(0xd9901f)),
    ];

    let (w, h) = (PANEL.0 * MOMENTS.len() as u32, PANEL.1 * rows.len() as u32);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
         viewBox=\"0 0 {w} {h}\" font-family=\"Helvetica, Arial, sans-serif\">\n\
         <rect width=\"{w}\" height=\"{h}\" fill=\"#2b3440\"/>\n"
    );
    let outline = tank_outline();
    std::fs::create_dir_all("out")?;
    for (row, (name, viscosity, whitewater, ink)) in rows.into_iter().enumerate() {
        let (moments, tank) = dam_break(name, cell, viscosity, whitewater, ink);
        for (column, moment) in moments.iter().enumerate() {
            let (x, y) = (column as u32 * PANEL.0, row as u32 * PANEL.1);
            svg.push_str(&format!("<g transform=\"translate({x} {y})\">\n{outline}"));
            svg.push_str(&moment.picture);
            for (p, spray) in &moment.white {
                let (r, fill) = if *spray {
                    (1.2, "#ffffff")
                } else {
                    (0.8, "#e4f1f8")
                };
                svg.push_str(&format!(
                    "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"{r}\" fill=\"{fill}\"/>\n",
                    p.x, p.y
                ));
            }
            svg.push_str(&format!(
                "<text x=\"16\" y=\"28\" font-size=\"15\" fill=\"#e8e4da\">{name}, {:.1} s</text>\n</g>\n",
                MOMENTS[column]
            ));
        }
        if whitewater {
            std::fs::write("out/flip_liquid.vdb", tank.vdb().write()?)?;
            println!("wrote out/flip_liquid.vdb");
        }
    }
    svg.push_str("</svg>\n");
    std::fs::write("out/flip_liquid.svg", svg)?;
    println!("wrote out/flip_liquid.svg");
    Ok(())
}
