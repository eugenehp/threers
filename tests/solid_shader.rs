//! The main shader's `discard`-free twin (`shader::solid_shader_source`),
//! which opaque draws that can never discard draw with so a tile-based GPU
//! keeps its hidden-surface removal on: it has to validate as the main
//! shader does, keep its entry points and bindings, and hold no `discard`
//! (else it would not help). The last test draws solid and discarding draws
//! in one pass. That one is skipped without a GPU adapter.

use threers::cameras::OrthographicCamera;
use threers::core::{Mesh, Object3D};
use threers::geometries::PlaneGeometry;
use threers::lights::AmbientLight;
use threers::materials::{BasicMaterial, Material};
use threers::math::{Color, Plane, Vector3};
use threers::renderer::shader as s;
use threers::scene::Scene;
use wgpu::naga;

fn validate(name: &str, source: &str) -> (naga::Module, naga::valid::ModuleInfo) {
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(m) => m,
        Err(e) => panic!("{name}: WGSL parse failed:\n{}", e.emit_to_string(source)),
    };
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{name}: WGSL validation failed:\n{e:?}"));
    (module, info)
}

/// Whether `block`, or any block inside it, holds a `discard`.
fn discards(block: &naga::Block) -> bool {
    block.iter().any(|st| match st {
        naga::Statement::Kill => true,
        naga::Statement::Block(b) => discards(b),
        naga::Statement::If { accept, reject, .. } => discards(accept) || discards(reject),
        naga::Statement::Switch { cases, .. } => cases.iter().any(|c| discards(&c.body)),
        naga::Statement::Loop {
            body, continuing, ..
        } => discards(body) || discards(continuing),
        _ => false,
    })
}

fn module_discards(module: &naga::Module) -> bool {
    module.functions.iter().any(|(_, f)| discards(&f.body))
        || module
            .entry_points
            .iter()
            .any(|e| discards(&e.function.body))
}

fn entry_points(module: &naga::Module) -> Vec<(String, naga::ShaderStage)> {
    module
        .entry_points
        .iter()
        .map(|e| (e.name.clone(), e.stage))
        .collect()
}

fn bindings(module: &naga::Module) -> Vec<(u32, u32, String)> {
    module
        .global_variables
        .iter()
        .filter_map(|(_, v)| {
            let b = v.binding.as_ref()?;
            Some((
                b.group,
                b.binding,
                format!("{:?}", module.types[v.ty].inner),
            ))
        })
        .collect()
}

#[test]
fn the_solid_twin_validates_and_never_discards() {
    for (name, main) in [
        ("legacy_shader_source", s::legacy_shader_source()),
        ("clustered_shader_source", s::clustered_shader_source()),
    ] {
        let (main_module, _) = validate(name, main);
        assert!(
            module_discards(&main_module),
            "{name}: the main shader discards"
        );
        let solid = s::solid_shader_source(main);
        let (solid_module, _) = validate(&format!("solid {name}"), &solid);
        assert!(
            !module_discards(&solid_module),
            "solid {name}: a discard is left"
        );
        // It replaces the main module in the same pipelines.
        assert_eq!(
            entry_points(&solid_module),
            entry_points(&main_module),
            "{name}"
        );
        assert_eq!(bindings(&solid_module), bindings(&main_module), "{name}");
    }
}

/// WebGL2 compiles it through naga's GLSL writer: the fragment stage comes out
/// without a `discard` there too.
#[test]
fn the_solid_twin_translates_for_webgl2() {
    let solid = s::solid_shader_source(s::legacy_shader_source());
    let (module, info) = validate("solid", &solid);
    for (stage, entry) in [
        (naga::ShaderStage::Vertex, "vs_main"),
        (naga::ShaderStage::Fragment, "fs_main"),
    ] {
        // Pipeline-overridable constants at their defaults, resolved first as
        // wgpu resolves them: the GLSL writer takes none.
        let (module, info) = naga::back::pipeline_constants::process_overrides(
            &module,
            &info,
            Some((stage, entry)),
            &Default::default(),
        )
        .unwrap_or_else(|e| panic!("{entry}: {e}"));
        let options = naga::back::glsl::Options {
            version: naga::back::glsl::Version::Embedded {
                version: 300,
                is_webgl: true,
            },
            ..Default::default()
        };
        let pipeline = naga::back::glsl::PipelineOptions {
            shader_stage: stage,
            entry_point: entry.to_string(),
            multiview: None,
        };
        let mut out = String::new();
        naga::back::glsl::Writer::new(
            &mut out,
            &module,
            &info,
            &options,
            &pipeline,
            naga::proc::BoundsCheckPolicies::default(),
        )
        .unwrap_or_else(|e| panic!("{entry}: {e}"))
        .write()
        .unwrap_or_else(|e| panic!("{entry}: {e}"));
        assert!(!out.contains("discard"), "{entry}: GLSL discards");
    }
}

const N: u32 = 96;

/// A red backdrop, and in front of it three white quads: a plain one (drawn
/// with the solid twin), one clipped to its top half and one cut away whole by
/// `alphaTest` (both with the main shader).
fn scene() -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x0000ff);
    scene.add_light(AmbientLight::new(Color::WHITE, 1.0));
    let quad = |w: f32, m: BasicMaterial, x: f32, z: f32| {
        let mut o = Object3D::mesh(Mesh::new(PlaneGeometry::new(w, w), Material::from(m)));
        o.position = Vector3::new(x, 0.0, z);
        o
    };
    scene.add(quad(
        1.8,
        BasicMaterial::new(Color::from_hex(0xff0000)),
        0.0,
        -1.0,
    ));
    scene.add(quad(0.5, BasicMaterial::new(Color::WHITE), -0.6, 0.0));
    let mut clipped = quad(0.5, BasicMaterial::new(Color::WHITE), 0.0, 0.0);
    // keep y ≥ 0: normal +y, through the origin
    clipped.clip_plane = Some(Plane::new(Vector3::new(0.0, 1.0, 0.0), 0.0));
    scene.add(clipped);
    let mut cut = BasicMaterial::new(Color::WHITE);
    cut.opacity = 0.4;
    cut.alpha_test = 0.5;
    scene.add(quad(0.5, cut, 0.6, 0.0));
    scene
}

#[test]
fn solid_and_discarding_draws_share_a_pass() {
    let mut cam = OrthographicCamera::new(-1.0, 1.0, 1.0, -1.0, 0.1, 10.0);
    cam.position = Vector3::new(0.0, 0.0, 5.0);
    cam.look_at(Vector3::ZERO);
    // pixel centre of world (x, y)
    let at = |x: f32, y: f32| {
        (
            ((x + 1.0) * 0.5 * N as f32) as u32,
            ((1.0 - y) * 0.5 * N as f32) as u32,
        )
    };
    for msaa in [1, 4] {
        let Ok(mut r) = threers::HeadlessRenderer::builder().size(N, N).build() else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        r.set_msaa(msaa);
        let rgba = r.render_to_rgba(&mut scene(), &cam);
        let px = |(x, y): (u32, u32)| {
            let i = ((y * N + x) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        let white = |p: [u8; 3]| p.iter().all(|&c| c > 200);
        let red = |p: [u8; 3]| p[0] > 200 && p[1] < 40 && p[2] < 40;
        let label = format!("msaa {msaa}");
        assert!(
            white(px(at(-0.6, 0.0))),
            "{label}: the plain quad is not drawn: {:?}",
            px(at(-0.6, 0.0))
        );
        assert!(
            white(px(at(0.0, 0.12))),
            "{label}: the clipped quad's kept half is not drawn"
        );
        assert!(
            red(px(at(0.0, -0.12))),
            "{label}: the clipped half was drawn: {:?}",
            px(at(0.0, -0.12))
        );
        assert!(
            red(px(at(0.6, 0.0))),
            "{label}: the alpha-tested quad was drawn: {:?}",
            px(at(0.6, 0.0))
        );
        assert!(red(px(at(-0.3, 0.6))), "{label}: the backdrop is not drawn");
    }
}
