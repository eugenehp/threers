//! Network rendering: a render client, and a farm that shares a `.glb`
//! between clients.
//!
//! On each machine that is to help:
//!
//! ```text
//! cargo run --release --features raytrace --example network_render -- client 0.0.0.0:7333
//! ```
//!
//! On the one that wants the picture:
//!
//! ```text
//! cargo run --release --features raytrace --example network_render -- \
//!     render model.glb out.exr 256 10.0.0.12:7333 10.0.0.13:7333
//! ```
//!
//! With no clients named it renders alone, by the same path. `queue`
//! in place of `render` starts a queue with a page at
//! http://localhost:8080 instead, to upload `.glb` files to.

use threers::lights::{DirectionalLight, Light};
use threers::loaders::{gltf_add_to_scene, GltfLoader};
use threers::prelude::*;
use threers::raytrace::farm::{Farm, FarmServer, Job, Loaders, RenderClient, Shot};
use threers::raytrace::{encode_exr_rgba, RaytraceSettings};

/// A `.glb` under a sun, seen from far enough to fit, turning with time.
fn glb(bytes: &[u8], time: f64) -> Result<Shot, String> {
    let loaded = GltfLoader::parse_glb(bytes).map_err(|e| format!("{e:?}"))?;
    let mut scene = Scene::new();
    let roots = gltf_add_to_scene(&mut scene, loaded);
    scene.update_world();
    let (mut lo, mut hi) = (Vector3::ONE * f32::MAX, Vector3::ONE * f32::MIN);
    let mut stack = roots;
    while let Some(id) = stack.pop() {
        let Some(o) = scene.arena.get(id) else {
            continue;
        };
        stack.extend(o.children.iter().copied());
        if let ObjectKind::Mesh(m) = &o.kind {
            for p in m.geometry.positions().into_iter().flatten() {
                let p = p.apply_matrix4(&o.matrix_world);
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    if lo.x > hi.x {
        return Err("the file has no meshes".into());
    }
    let (centre, reach) = ((lo + hi) * 0.5, (hi - lo).length().max(1e-3));
    let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
    sun.direction = Vector3::new(-0.4, -1.0, -0.3).normalize();
    scene.add(Object3D::light(Light::Directional(sun)));
    scene.background = Color::new(0.6, 0.7, 0.9);
    let turn = time as f32 * std::f32::consts::TAU / 4.0;
    let mut camera = PerspectiveCamera::new(40.0, 16.0 / 9.0, reach * 0.01, reach * 20.0);
    camera.position = centre + Vector3::new(turn.sin(), 0.35, turn.cos()) * reach * 1.4;
    camera.look_at(centre);
    Ok(Shot {
        scene,
        camera: Box::new(camera),
        settings: RaytraceSettings {
            max_bounces: 6,
            ..Default::default()
        },
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let loaders = Loaders::new().with("glb", glb);
    let secret = std::env::var("FARM_SECRET").unwrap_or_default();
    let farm_of = |clients: &[String]| {
        let mut farm = Farm::new(loaders.clone())
            .secret(&secret)
            .log(|l| eprintln!("{l}"));
        for c in clients {
            farm = farm.client(c.as_str());
        }
        farm
    };
    match args.first().map(String::as_str) {
        Some("client") => {
            let addr = args.get(1).map_or("0.0.0.0:7333", String::as_str);
            eprintln!("render client on {addr}");
            RenderClient::new(loaders).secret(&secret).serve(addr)?;
        }
        Some("render") if args.len() >= 3 => {
            let samples = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(64);
            let job = Job::new("glb", std::fs::read(&args[1])?, 1280, 720, samples);
            let started = std::time::Instant::now();
            let still = farm_of(args.get(4..).unwrap_or(&[])).render(&job, 0.0)?;
            std::fs::write(&args[2], encode_exr_rgba(still.width, still.height, &still.hdr)?)?;
            eprintln!("{} in {:.1} s: {:?}", args[2], started.elapsed().as_secs_f32(), still.traced);
        }
        Some("queue") => {
            let mut server = FarmServer::start(farm_of(args.get(1..).unwrap_or(&[])), "renders")?;
            let at = server.serve_http("0.0.0.0:8080")?;
            eprintln!("queue at http://{at}/ — upload with:");
            eprintln!("  curl --data-binary @model.glb 'http://{at}/submit?name=spin&kind=glb&samples=64&frames=0-23&fps=24'");
            loop {
                std::thread::park();
            }
        }
        _ => eprintln!("network_render client [addr] | render file.glb out.exr [samples] [client…] | queue [client…]"),
    }
    Ok(())
}
