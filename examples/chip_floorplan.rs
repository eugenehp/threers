//! **Chip floorplan**: a measured two-die SoC package rebuilt as a 3D scene from
//! data.
//!
//! The floorplan table gives the package outline, the
//! silicon interposer, a CPU die and a GPU die joined by die-to-die links, four
//! DRAM packages, land-side capacitors, and 138 functional blocks: cores,
//! caches, Neural Engine, media and display engines, Thunderbolt, memory
//! interfaces. Every rectangle is in millimetres, so the scene is to scale.
//!
//! Each block is a box on the die, coloured by function. Its height falls with
//! its area, so big cache arrays read as low plates and small cores as raised
//! tiles. The legend totals silicon area per function, worked out from the
//! same table, and the per-group numbers are also printed.
//!
//! The table is not in the repository. It ships in the `site-media` release
//! with the models for `workstation_teardown`:
//!
//! ```text
//! bash web/scripts/site-media.sh fetch     # → web/workstation/
//! cargo run --release --example chip_floorplan -- [out.png] [--explode 1.5] [--top]
//! ```
//!
//! `WORKSTATION_ASSETS=<dir>` reads it from somewhere else.
//!
//! * `--explode <mm>` lifts the blocks off the die by that many millimetres
//!   (default 0), to show what sits on the die underneath.
//! * `--top` swaps the three-quarter view for a straight-down plan view.

use threers::overlay::Overlay;
use threers::{
    encode_png, AmbientLight, BoxGeometry, Color, DirectionalLight, HeadlessRenderer, Mesh,
    Object3D, PerspectiveCamera, Scene, StandardMaterial, Vector3,
};

use threers::loaders::json::{self, Value};

/// `[x0, x1, z0, z1]` in mm, from the centre of the substrate top.
type Rect = [f32; 4];

struct Block {
    kind: String,
    rect: Rect,
}

/// `data/floorplan.json`: X and Z are the package plane, Y is up.
struct Floorplan {
    substrate: Rect,
    interposer: Rect,
    cpu_die: Rect,
    gpu_die: Rect,
    dram: Vec<Rect>,
    dummies: Vec<Rect>,
    capacitors: Vec<[f32; 2]>,
    blocks: Vec<Block>,
}

fn assets_dir() -> std::path::PathBuf {
    std::env::var_os("WORKSTATION_ASSETS")
        .map(Into::into)
        .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/web/workstation").into())
}

fn load_floorplan() -> Result<Floorplan, String> {
    let path = assets_dir().join("data/floorplan.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let v = json::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let num = |v: &Value| v.as_f32().ok_or("expected a number");
    let pair = |v: Option<&Value>| -> Result<[f32; 2], String> {
        match v.and_then(Value::as_array).map(Vec::as_slice) {
            Some([a, b]) => Ok([num(a)?, num(b)?]),
            _ => Err("expected [lo, hi]".into()),
        }
    };
    let rect = |v: &Value| -> Result<Rect, String> {
        let ([x0, x1], [z0, z1]) = (pair(v.get("x"))?, pair(v.get("z"))?);
        Ok([x0, x1, z0, z1])
    };
    let list = |key: &str| -> Result<&Vec<Value>, String> {
        v.get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("no `{key}` list"))
    };
    let get = |path: &[&str]| -> Result<&Value, String> {
        path.iter()
            .try_fold(&v, |v, k| v.get(k))
            .ok_or_else(|| format!("no `{}`", path.join(".")))
    };
    Ok(Floorplan {
        substrate: rect(get(&["substrate"])?)?,
        interposer: rect(get(&["interposer"])?)?,
        cpu_die: rect(get(&["dies", "cpu"])?)?,
        gpu_die: rect(get(&["dies", "gpu"])?)?,
        dram: list("dram")?.iter().map(rect).collect::<Result<_, _>>()?,
        dummies: list("dummies")?
            .iter()
            .map(rect)
            .collect::<Result<_, _>>()?,
        capacitors: list("capacitors")?
            .iter()
            .map(|c| -> Result<[f32; 2], String> {
                let n = |k: &str| c.get(k).and_then(Value::as_f32).ok_or("capacitor x/z");
                Ok([n("x")?, n("z")?])
            })
            .collect::<Result<_, _>>()?,
        blocks: list("blocks")?
            .iter()
            .map(|b| -> Result<Block, String> {
                Ok(Block {
                    kind: b
                        .get("kind")
                        .and_then(Value::as_str)
                        .ok_or("block kind")?
                        .into(),
                    rect: rect(b)?,
                })
            })
            .collect::<Result<_, _>>()?,
    })
}

/// Package stack heights in mm, measured from the substrate top.
const SUBSTRATE_BOTTOM: f32 = -1.2;
const INTERPOSER_TOP: f32 = 0.1;
const DIE_BOTTOM: f32 = 0.12;
const DIE_TOP: f32 = 0.9;
const DRAM_TOP: f32 = 0.9;

/// Function groups: label and sRGB colour.
const GROUPS: [(&str, &str, u32); 10] = [
    ("cpu", "CPU", 0x6df2b4),
    ("gpu", "GPU", 0x8f7bff),
    ("ane", "Neural Engine", 0xff63b8),
    ("memory", "Cache + memory interfaces", 0x4fd4ff),
    ("media", "Media engines", 0xff6a5b),
    ("display", "Display", 0xe8f0ff),
    ("tb", "Thunderbolt 5", 0x4b86ff),
    ("ssd", "SSD controller", 0xff9f3d),
    ("fabric", "Fabric, die-to-die", 0xb9c8e6),
    ("misc", "PCIe, Secure Enclave, DSP, other", 0x8a8f9c),
];

/// Which group a block's `kind` belongs to.
fn group_of(kind: &str) -> usize {
    let g = match kind {
        "cpuSuper" | "cpuPerf" | "l2" | "l2ctl" | "sme" => "cpu",
        "gpu" | "gpuL2" | "hub" => "gpu",
        "ane" | "aneMem" | "aneFront" => "ane",
        "slc" | "ddr" => "memory",
        "media" | "isp" => "media",
        "display" | "phy" => "display",
        "tb" => "tb",
        "ssd" => "ssd",
        "d2d" | "d2dUltra" | "fabric" => "fabric",
        _ => "misc",
    };
    GROUPS.iter().position(|(k, _, _)| *k == g).unwrap()
}

fn area(r: &Rect) -> f32 {
    (r[1] - r[0]) * (r[3] - r[2])
}

/// A box spanning `rect` in X/Z and `y0..y1` in Y.
fn slab(rect: &Rect, y0: f32, y1: f32, mat: StandardMaterial) -> Object3D {
    let (w, d, h) = (rect[1] - rect[0], rect[3] - rect[2], y1 - y0);
    let mut o = Object3D::mesh(Mesh::new(BoxGeometry::new(w, h, d), mat.into()));
    o.position = Vector3::new(
        (rect[0] + rect[1]) / 2.0,
        (y0 + y1) / 2.0,
        (rect[2] + rect[3]) / 2.0,
    );
    o
}

fn material(hex: u32, metalness: f32, roughness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.metalness = metalness;
    m.roughness = roughness;
    m
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args
        .iter()
        .enumerate()
        .find(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--explode"))
        .map(|(_, a)| a.clone())
        .unwrap_or_else(|| "out/chip_floorplan.png".into());
    let explode: f32 = args
        .iter()
        .position(|a| a == "--explode")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let top_view = args.iter().any(|a| a == "--top");
    let plan = match load_floorplan() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("skipped: {e}\n(fetch it with `bash web/scripts/site-media.sh fetch`)");
            return;
        }
    };

    // ---- Per-group statistics, straight from the table. ----
    let mut group_area = [0f32; GROUPS.len()];
    let mut group_count = [0usize; GROUPS.len()];
    for b in &plan.blocks {
        let g = group_of(&b.kind);
        group_area[g] += area(&b.rect);
        group_count[g] += 1;
    }
    let cpu_die = area(&plan.cpu_die);
    let gpu_die = area(&plan.gpu_die);
    println!(
        "dies: CPU {:.1} mm², GPU {:.1} mm², together {:.1} mm²; {} blocks",
        cpu_die,
        gpu_die,
        cpu_die + gpu_die,
        plan.blocks.len()
    );
    for (g, (_, label, _)) in GROUPS.iter().enumerate() {
        println!(
            "  {label:<34} {:>3} blocks {:>7.2} mm²  {:>5.1}% of silicon",
            group_count[g],
            group_area[g],
            100.0 * group_area[g] / (cpu_die + gpu_die)
        );
    }

    // ---- Scene ----
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x020203);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.35));
    scene.add_light(
        DirectionalLight::new(Color::WHITE, 2.4)
            .with_direction(Vector3::new(-0.45, -0.8, -0.35).normalize()),
    );
    scene.add_light(
        DirectionalLight::new(Color::from_hex(0x9cc8ff), 0.7)
            .with_direction(Vector3::new(0.6, -0.35, 0.5).normalize()),
    );

    // Organic substrate, interposer, bare silicon, DRAM packages.
    scene.add(slab(
        &plan.substrate,
        SUBSTRATE_BOTTOM,
        0.0,
        material(0x1d2a24, 0.0, 0.8),
    ));
    scene.add(slab(
        &plan.interposer,
        0.0,
        INTERPOSER_TOP,
        material(0x3a3d44, 0.6, 0.4),
    ));
    for die in [&plan.cpu_die, &plan.gpu_die] {
        scene.add(slab(die, DIE_BOTTOM, DIE_TOP, material(0x15171c, 0.8, 0.3)));
    }
    for dummy in &plan.dummies {
        scene.add(slab(
            dummy,
            DIE_BOTTOM,
            DIE_TOP,
            material(0x23262c, 0.5, 0.5),
        ));
    }
    for dram in &plan.dram {
        scene.add(slab(dram, 0.0, DRAM_TOP, material(0x0b0c0e, 0.1, 0.55)));
    }
    for [x, z] in plan.capacitors.iter().copied() {
        let r = [x - 0.3, x + 0.3, z - 0.15, z + 0.15];
        scene.add(slab(&r, 0.0, 0.3, material(0xb08a5a, 0.7, 0.35)));
    }

    // Blocks. Height falls with block area so small dense blocks stand proud.
    for Block { kind, rect: r } in &plan.blocks {
        let g = group_of(kind);
        let a = area(r).max(0.05);
        let h = (0.35 / a.sqrt()).clamp(0.05, 0.45);
        let y0 = DIE_TOP + explode;
        // Inset slightly so neighbouring blocks read as separate tiles.
        let inset = 0.03;
        let rr = [r[0] + inset, r[1] - inset, r[2] + inset, r[3] - inset];
        let mut m = material(GROUPS[g].2, 0.15, 0.45);
        m = m.with_emissive(Color::from_hex(GROUPS[g].2), 0.12);
        scene.add(slab(&rr, y0, y0 + h, m));
    }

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

    let mut cam = PerspectiveCamera::new(30.0, rw as f32 / rh as f32, 1.0, 2000.0);
    // Aim between the dies and the package centre; leave room for the legend.
    let target = if top_view {
        // Package long axis (Z) runs across the screen; shift it clear of the legend.
        Vector3::new(0.0, 0.0, -17.0)
    } else {
        Vector3::new(-4.0, 0.0, 0.0)
    };
    if top_view {
        cam.position = Vector3::new(target.x, 150.0, target.z + 0.01);
        cam.up = Vector3::new(1.0, 0.0, 0.0);
    } else {
        cam.position = Vector3::new(target.x + 62.0, 70.0, target.z + 58.0);
    }
    cam.look_at(target);

    let mut rgba = hr.render_to_rgba(&mut scene, &cam);

    // ---- Legend ----
    let mut o = Overlay::new(rw, rh);
    let s = rw as f32 / 1400.0;
    o.no_stroke();
    o.fill_alpha(Color::BLACK, 0.55);
    o.rounded_rect(
        24.0 * s,
        24.0 * s,
        470.0 * s,
        (118.0 + 30.0 * GROUPS.len() as f32) * s,
        12.0 * s,
    );
    o.fill(Color::from_hex(0xf5f5f7));
    o.text_size(30.0 * s);
    o.text(44.0 * s, 40.0 * s, "Two-die SoC floorplan");
    o.fill(Color::from_hex(0xa1a1a6));
    o.text_size(16.0 * s);
    o.text(
        44.0 * s,
        80.0 * s,
        &format!(
            "CPU die {cpu_die:.0} mm² + GPU die {gpu_die:.0} mm², {} blocks",
            plan.blocks.len()
        ),
    );
    let mut y = 116.0 * s;
    for (g, (_, label, hex)) in GROUPS.iter().enumerate() {
        o.fill(Color::from_hex(*hex));
        o.rounded_rect(44.0 * s, y + 2.0 * s, 16.0 * s, 16.0 * s, 3.0 * s);
        o.fill(Color::from_hex(0xf5f5f7));
        o.text(72.0 * s, y, label);
        o.fill(Color::from_hex(0xa1a1a6));
        o.text_right(
            474.0 * s,
            y,
            &format!("{:.1} mm²  ({})", group_area[g], group_count[g]),
        );
        y += 30.0 * s;
    }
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
