//! **Workstation teardown**: a compact desktop computer, every part a glTF
//! model, pulled apart along an exploded-view table.
//!
//! Seven GLB files hold the machine in one millimetre frame: the aluminium
//! shell and base, the thermal stack (heatsink, fins, twin blowers), power
//! (supply board, frame, speaker, antennas), the rear and front I/O boards, the
//! logic board, the SSD module, and the chip package (substrate, interposer,
//! two dies, four DRAM stacks, lid). About 4.5 million triangles, meshopt
//! compressed, with the PBR values of a shared material palette.
//!
//! `data/explode.json` gives each named part an offset and a window on the
//! explode fraction `t`: the shell leaves first, the heatsink and blowers
//! rise, the power stage drops, the I/O boards slide out back and front, and
//! the SSD slides sideways last. The package sits at the SoC origin on the
//! logic board, `(0, 38.65, 0.4)` mm.
//!
//! The models are not in the repository. They ship in the `site-media`
//! release:
//!
//! ```text
//! bash web/scripts/site-media.sh fetch     # → web/workstation/
//! cargo run --release --example workstation_teardown -- [out.png] [--t 0.8] [--hide housing,base]
//! ```
//!
//! * `--t <0..1>` how far apart (default 1, fully exploded; 0 is the closed
//!   machine).
//! * `--hide a,b` leaves out named parts, e.g. `housing` to look inside the
//!   closed machine.
//! * `WORKSTATION_ASSETS=<dir>` reads the files from somewhere else.

use std::collections::HashMap;
use std::path::PathBuf;

use threers::extras::RoomEnvironment;
use threers::loaders::json::{self, Value};
use threers::loaders::{gltf_add_to_scene, GltfLoader};
use threers::overlay::Overlay;
use threers::{
    encode_png, Color, DirectionalLight, HeadlessRenderer, ObjectKind, PerspectiveCamera, Scene,
    Vector3,
};

/// The model files, in the order the page loads them.
const MODELS: [&str; 7] = [
    "chassis", "thermal", "power", "io", "board", "ssd", "package",
];

/// Centre of the substrate top, where `package.glb` has its origin, in mm.
const SOC_ORIGIN: [f32; 3] = [0.0, 38.65, 0.4];

/// One part's exploded-view move.
struct Move {
    to: [f32; 3],
    window: [f32; 2],
}

fn assets_dir() -> PathBuf {
    std::env::var_os("WORKSTATION_ASSETS")
        .map(Into::into)
        .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/web/workstation").into())
}

fn load_explode(dir: &std::path::Path) -> Result<HashMap<String, Move>, String> {
    let path = dir.join("data/explode.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let v = json::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let parts = v
        .get("parts")
        .and_then(Value::as_object)
        .ok_or("explode.json: no `parts`")?;
    let floats = |v: Option<&Value>| -> Vec<f32> {
        v.and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_f32).collect())
            .unwrap_or_default()
    };
    let mut out = HashMap::new();
    for (name, p) in parts {
        let (to, w) = (floats(p.get("to")), floats(p.get("window")));
        if let ([x, y, z], [w0, w1]) = (to.as_slice(), w.as_slice()) {
            out.insert(
                name.clone(),
                Move {
                    to: [*x, *y, *z],
                    window: [*w0, *w1],
                },
            );
        }
    }
    Ok(out)
}

/// How far along its move a part is at explode fraction `t` (smootherstep in
/// its window), as the page computes it.
fn progress(m: &Move, t: f32) -> f32 {
    let x = ((t - m.window[0]) / (m.window[1] - m.window[0])).clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
    };
    let out = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && (*i == 0 || !args[i - 1].starts_with("--")))
        .map(|(_, a)| a.clone())
        .unwrap_or_else(|| "out/workstation_teardown.png".into());
    let t: f32 = flag("--t")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0f32)
        .clamp(0.0, 1.0);
    let hide: Vec<&str> = flag("--hide")
        .map(|s| s.split(',').collect())
        .unwrap_or_default();

    let dir = assets_dir();
    let explode = match load_explode(&dir) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("skipped: {e}\n(fetch it with `bash web/scripts/site-media.sh fetch`)");
            return;
        }
    };

    // ---- Scene: every model's parts, moved along the explode table. ----
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x020203);
    scene.environment = Some(RoomEnvironment::pmrem(256));
    scene.environment_intensity = 0.55;
    scene.add_light(
        DirectionalLight::new(Color::WHITE, 2.2)
            .with_direction(Vector3::new(-0.4, -0.85, -0.35).normalize()),
    );
    scene.add_light(
        DirectionalLight::new(Color::from_hex(0x9cc8ff), 0.6)
            .with_direction(Vector3::new(0.7, -0.3, 0.6).normalize()),
    );

    let mut triangles = 0usize;
    let mut parts = 0usize;
    for model in MODELS {
        let path = dir.join(format!("models/{model}.glb"));
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipped: {}: {e}", path.display());
                return;
            }
        };
        let loaded = GltfLoader::parse_glb(&bytes).unwrap_or_else(|e| panic!("{model}.glb: {e}"));
        for id in gltf_add_to_scene(&mut scene, loaded) {
            let Some(o) = scene.arena.get_mut(id) else {
                continue;
            };
            if model == "package" {
                o.position = o.position + Vector3::new(SOC_ORIGIN[0], SOC_ORIGIN[1], SOC_ORIGIN[2]);
            }
            if let Some(m) = explode.get(&o.name) {
                let k = progress(m, t);
                o.position = o.position + Vector3::new(m.to[0] * k, m.to[1] * k, m.to[2] * k);
            }
            o.visible = !hide.contains(&o.name.as_str());
            parts += 1;
        }
    }
    scene.update_world();

    // Bounds of what is shown, for the camera; triangle count for the log.
    let (mut lo, mut hi) = (
        Vector3::new(f32::MAX, f32::MAX, f32::MAX),
        Vector3::new(f32::MIN, f32::MIN, f32::MIN),
    );
    let mut stack = vec![scene.root];
    while let Some(id) = stack.pop() {
        let Some(o) = scene.arena.get(id) else {
            continue;
        };
        if !o.visible {
            continue;
        }
        stack.extend(o.children.iter().copied());
        if let ObjectKind::Mesh(m) = &o.kind {
            triangles += m.geometry.index.as_ref().map_or(0, |i| i.len() / 3);
            for p in m.geometry.positions().into_iter().flatten() {
                let p = p.apply_matrix4(&o.matrix_world);
                lo = Vector3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = Vector3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
        }
    }
    println!("{parts} parts, {triangles} triangles shown, explode t = {t:.2}");

    // ---- Render ----
    let (w, h) = (1400u32, 1000u32);
    let mut hr = match HeadlessRenderer::builder()
        .size(w, h)
        .supersample(1)
        .build()
    {
        Ok(hr) => hr,
        Err(e) => {
            eprintln!("headless renderer unavailable ({e}): needs a GPU adapter.");
            std::process::exit(2);
        }
    };
    hr.set_msaa(4);
    let (rw, rh) = hr.render_size();

    let center = Vector3::new(
        (lo.x + hi.x) / 2.0,
        (lo.y + hi.y) / 2.0,
        (lo.z + hi.z) / 2.0,
    );
    let radius =
        ((hi.x - lo.x).powi(2) + (hi.y - lo.y).powi(2) + (hi.z - lo.z).powi(2)).sqrt() / 2.0;
    let fov = 28.0f32;
    let dist = radius / (fov.to_radians() / 2.0).sin() * 0.95;
    let mut cam = PerspectiveCamera::new(fov, rw as f32 / rh as f32, 1.0, dist * 4.0);
    let dir3 = Vector3::new(0.62, 0.42, 0.66).normalize();
    cam.position = center + dir3 * dist;
    cam.look_at(center);

    let mut rgba = hr.render_to_rgba(&mut scene, &cam);

    let mut o = Overlay::new(rw, rh);
    let s = rw as f32 / 1400.0;
    o.no_stroke();
    o.fill(Color::from_hex(0xf5f5f7));
    o.text_size(30.0 * s);
    o.text(44.0 * s, 40.0 * s, "Workstation teardown");
    o.fill(Color::from_hex(0xa1a1a6));
    o.text_size(16.0 * s);
    o.text(
        44.0 * s,
        80.0 * s,
        &format!(
            "{parts} parts · {:.1} M triangles · explode {:.0}%",
            triangles as f64 / 1e6,
            t * 100.0
        ),
    );
    composite(&mut rgba, o.pixels());

    if let Some(parent) = std::path::Path::new(&out).parent() {
        std::fs::create_dir_all(parent).ok();
    }
    std::fs::write(&out, encode_png(rw, rh, &rgba)).expect("write png");
    println!("wrote {out} ({rw}×{rh})");
}

/// Straight-alpha sRGB overlay over an opaque sRGB frame, blended in linear.
fn composite(dst: &mut [u8], src: &[u8]) {
    let to_lin = |v: u8| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let to_srgb = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0 + 0.5) as u8
    };
    for (d, s) in dst
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0)
    {
        let a = s[3] as f32 / 255.0;
        if a == 0.0 {
            continue;
        }
        for k in 0..3 {
            d[k] = to_srgb(to_lin(d[k]) * (1.0 - a) + to_lin(s[k]) * a);
        }
    }
}
