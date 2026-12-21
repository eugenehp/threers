//! Geometry nodes the way Houdini works: VEX wrangles that read and write
//! attributes, loop, recurse and build geometry, and Copy to Points placing
//! copies by the points' own `pscale`, `orient`, `N` and `Cd`. One object
//! each, on a floor in two rows:
//!
//! 1. a spiral stair of blocks — a Detail Wrangle lays the points down, a
//!    Point Wrangle sizes, turns and colours them, Copy to Points;
//! 2. ripples — a Point Wrangle on a grid, its frequency a parameter `chf`
//!    reads;
//! 3. a branching tree — a recursive VEX function adding a line per
//!    branch, swept into tubes by their `radius`;
//! 4. a pebbled hill — a group (`@group_top`) chosen in a wrangle and used
//!    as a selection by Distribute Points on Faces;
//! 5. a perforated ball — a Primitive Wrangle removing faces at random and
//!    colouring the rest;
//! 6. a plexus — a cloud made in one Detail Wrangle, each point joined to
//!    its `nearpoints` in another;
//! 7. a spiky ball — spikes copied along `@N`, sized by noise;
//! 8. a trefoil knot — a tube built quad by quad with `addpoint` and
//!    `addprim`.
//!
//! Written to `out/geometry_nodes_houdini.png`.
//!
//! ```bash
//! cargo run --release --example geometry_nodes_houdini
//! ```

use threers::geometry_nodes::houdini::copy_to_points;
use threers::geometry_nodes::vex::{Channels, Program, RunOver};
use threers::geometry_nodes::{modeling, nodes, Domain, Field, Geometry, Value};
use threers::lights::Light;
use threers::postprocessing::{EffectComposer, OutputPass, RenderPass};
use threers::prelude::*;

const W: u32 = 1280;
const H: u32 = 640;
const FORMAT: threers::wgpu::TextureFormat = threers::wgpu::TextureFormat::Rgba8Unorm;

fn standard(hex: u32, roughness: f32, metalness: f32) -> StandardMaterial {
    let mut m = StandardMaterial::new(Color::from_hex(hex));
    m.roughness = roughness;
    m.metalness = metalness;
    m
}

/// Runs VEX over `over` of `g`, with parameters for `ch`.
fn vex_with(g: &Geometry, over: RunOver, code: &str, parms: &[(&str, f32)]) -> Geometry {
    let mut ch = Channels::default();
    for (k, v) in parms {
        ch.values.insert(k.to_string(), Value::Float(*v));
    }
    Program::parse(code)
        .unwrap_or_else(|e| panic!("{e}"))
        .run(g, over, &[], &ch)
        .unwrap_or_else(|e| panic!("{e}"))
}

fn vex(g: &Geometry, over: RunOver, code: &str) -> Geometry {
    vex_with(g, over, code, &[])
}

fn spiral_stair() -> Geometry {
    let spiral = vex(
        &Geometry::default(),
        RunOver::Detail,
        "int pts[];
         for (int i = 0; i < 90; i++) {
             float a = i * 0.21;
             float r = 0.2 + i * 0.006;
             append(pts, addpoint(0, set(cos(a) * r, i * 0.017 - 0.82, sin(a) * r)));
         }
         addprim(0, \"polyline\", pts);",
    );
    let pts = vex(
        &spiral,
        RunOver::Points,
        "float t = @ptnum / float(@numpt - 1);
         @pscale = fit(t, 0, 1, 0.6, 1.5);
         // Each block faces out from the axis.
         p@orient = quaternion(atan2(@P.x, @P.z), {0, 1, 0});
         @Cd = lerp({0.95, 0.45, 0.2}, {0.25, 0.5, 0.95}, t);",
    );
    copy_to_points(
        &nodes::mesh_cube(Vector3::new(0.16, 0.05, 0.07)),
        &pts,
        false,
    )
}

fn ripples() -> Geometry {
    vex_with(
        &nodes::mesh_grid(1.7, 1.7, 80, 80),
        RunOver::Points,
        "float r = length(set(@P.x, 0, @P.z));
         @P.y = sin(r * chf(\"freq\")) * 0.08 * exp(-r * 2) - 0.6;
         @Cd = lerp({0.15, 0.3, 0.7}, {0.95, 0.6, 0.3}, fit(@P.y, -0.66, -0.56, 0, 1));",
        &[("freq", 20.0)],
    )
}

fn tree() -> Geometry {
    let lines = vex(
        &Geometry::default(),
        RunOver::Detail,
        "void branch(vector p; vector dir; float len; int depth) {
             vector q = p + dir * len;
             int a = addpoint(0, p);
             int b = addpoint(0, q);
             addprim(0, \"polyline\", a, b);
             // Thick bark at the root, thin green twigs: Curve to Mesh
             // takes both to the tubes.
             foreach (int pt; array(a, b)) {
                 float d = pt == a ? depth : depth - 1;
                 setpointattrib(0, \"radius\", pt, 0.006 + 0.008 * d);
                 setpointattrib(0, \"Cd\", pt, lerp({0.45, 0.85, 0.35}, {0.42, 0.3, 0.2}, smooth(1, 6, d)));
             }
             if (depth == 1) return;
             // Fork in two, off either side of a random direction.
             vector r = rand(q * 13.1 + depth) - 0.5;
             branch(q, normalize(dir + r * 1.5 + {0, 0.25, 0}), len * 0.74, depth - 1);
             branch(q, normalize(dir - r * 1.5 + {0, 0.25, 0}), len * 0.74, depth - 1);
         }
         branch({0, -0.9, 0}, {0, 1, 0}, 0.42, 8);",
    );
    nodes::curve_to_mesh(&lines, Some(&nodes::curve_circle(8, 1.0)), true)
}

fn pebbled_hill() -> Geometry {
    let hill = vex(
        &nodes::mesh_grid(1.8, 1.8, 48, 48),
        RunOver::Points,
        "@P.y = 0.45 * exp(-dot(@P, @P) * 2.2) + noise(@P * 3) * 0.12 - 0.92;
         @group_top = @P.y > -0.62;
         @Cd = @group_top ? set(0.62, 0.6, 0.42) : set(0.33, 0.5, 0.27);",
    );
    let pts = nodes::distribute_points_on_faces(&hill, 90.0, Some(&Field::attribute("top")), 4);
    let pts = vex(
        &pts,
        RunOver::Points,
        "@pscale = fit01(rand(@ptnum + 0.1), 0.5, 1.3);
         p@orient = quaternion(rand(@ptnum + 0.2) * 6.28, {0, 1, 0});
         @Cd = set(0.5, 0.48, 0.46) * fit01(rand(@ptnum + 0.3), 0.7, 1.2);",
    );
    let pebble = nodes::transform(
        &nodes::ico_sphere(0.035, 1),
        Vector3::ZERO,
        Vector3::ZERO,
        Vector3::new(1.3, 0.6, 1.0),
    );
    nodes::join(&[hill, copy_to_points(&pebble, &pts, false)])
}

fn perforated_ball() -> Geometry {
    let shell = vex(
        &nodes::ico_sphere(0.62, 3),
        RunOver::Primitives,
        "if (rand(@primnum * 0.37) < 0.4) {
             removeprim(0, @primnum, 1);
         } else {
             float h = fit(@P.y, -0.62, 0.62, 0, 1);
             @Cd = lerp({0.9, 0.2, 0.35}, {1.0, 0.8, 0.3}, h);
         }",
    );
    let solid = modeling::solidify(&shell, 0.03, -1.0);
    nodes::transform(
        &solid,
        Vector3::new(0.0, -0.25, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn plexus() -> Geometry {
    let cloud = vex(
        &Geometry::default(),
        RunOver::Detail,
        "for (int i = 0; i < 260; i++) {
             vector p = rand(set(i, 0.5, 1.5)) * 2 - 1;
             if (length(p) > 1) continue;
             int pt = addpoint(0, p * 0.7);
             setpointattrib(0, \"Cd\", pt, lerp({0.3, 0.9, 1.0}, {0.7, 0.4, 1.0}, fit(p.y, -1, 1, 0, 1)));
         }",
    );
    // One line to each of a point's three nearest, made once per pair.
    let joined = vex(
        &cloud,
        RunOver::Detail,
        "for (int i = 0; i < npoints(0); i++) {
             foreach (int j; nearpoints(0, point(0, \"P\", i), 0.4, 4)) {
                 if (j <= i) continue;
                 int l = addprim(0, \"polyline\", i, j);
             }
         }
         for (int i = 0; i < npoints(0); i++) setpointattrib(0, \"radius\", i, 0.006);",
    );
    let tubes = nodes::curve_to_mesh(
        &Geometry {
            points: None,
            ..joined.clone()
        },
        Some(&nodes::curve_circle(6, 1.0)),
        false,
    );
    let nodes_ = copy_to_points(
        &nodes::ico_sphere(0.022, 1),
        &Geometry {
            curves: None,
            ..joined
        },
        false,
    );
    let all = nodes::join(&[tubes, nodes_]);
    nodes::transform(
        &all,
        Vector3::new(0.0, -0.15, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn spiky_ball() -> Geometry {
    let ball = nodes::ico_sphere(0.36, 2);
    let pts = vex(
        &ball,
        RunOver::Points,
        "@N = @N;
         float k = noise(@P * 4);
         @pscale = fit(k, 0.35, 0.65, 0.3, 1.1);
         @Cd = lerp({0.2, 0.75, 0.6}, {1.0, 0.9, 0.3}, fit(k, 0.35, 0.65, 0, 1));",
    );
    // A cone standing on its base along +Z, the axis Copy to Points turns
    // to N.
    let spike = nodes::transform(
        &nodes::cone(12, 0.0, 0.045, 0.32, true),
        Vector3::new(0.0, 0.0, 0.16),
        Vector3::new(std::f32::consts::FRAC_PI_2, 0.0, 0.0),
        Vector3::ONE,
    );
    let core = vex(&ball, RunOver::Points, "@Cd = {0.15, 0.2, 0.25};");
    let all = nodes::join(&[core, copy_to_points(&spike, &pts, false)]);
    nodes::transform(
        &all,
        Vector3::new(0.0, -0.2, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    )
}

fn trefoil() -> Geometry {
    vex(
        &Geometry::default(),
        RunOver::Detail,
        "vector knot(float t) {
             float r = 2 + cos(3 * t);
             return set(r * cos(2 * t), -sin(3 * t), r * sin(2 * t)) * 0.21;
         }
         int n = 220, m = 12;
         for (int i = 0; i < n; i++) {
             float t = i * 6.2831853 / n;
             vector c = knot(t);
             vector tang = normalize(knot(t + 0.001) - c);
             vector side = normalize(cross(tang, {0, 1, 0}));
             vector up = cross(side, tang);
             for (int j = 0; j < m; j++) {
                 float a = j * 6.2831853 / m;
                 int pt = addpoint(0, c + (side * cos(a) + up * sin(a)) * 0.075);
                 setpointattrib(0, \"Cd\", pt, set(0.55 + 0.45 * cos(t), 0.55 + 0.45 * cos(t + 2.09), 0.55 + 0.45 * cos(t + 4.19)));
             }
         }
         for (int i = 0; i < n; i++) {
             int k = (i + 1) % n;
             for (int j = 0; j < m; j++) {
                 int jj = (j + 1) % m;
                 addprim(0, \"poly\", i * m + j, k * m + j, k * m + jj, i * m + jj);
             }
         }",
    )
}

fn main() {
    let builders: [fn() -> Geometry; 8] = [
        spiral_stair,
        ripples,
        tree,
        pebbled_hill,
        perforated_ball,
        plexus,
        spiky_ball,
        trefoil,
    ];

    let mut s = Scene::new();
    s.background = Color::from_hex(0x1b1f27);
    s.add_light(HemisphereLight::new(
        Color::from_hex(0xc8d8ff),
        Color::from_hex(0x2a241c),
        0.8,
    ));
    let mut sun = DirectionalLight::new(Color::from_hex(0xfff2e0), 2.4);
    sun.cast_shadow = true;
    sun.shadow.camera_size = 14.0;
    sun.shadow.normal_bias = 0.02;
    let mut l = Object3D::light(Light::Directional(sun));
    l.position = Vector3::new(-5.0, 9.0, 6.0);
    s.add(l);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        standard(0x6c6a66, 0.9, 0.0).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position.y = -0.9;
    floor.receive_shadow = true;
    s.add(floor);
    for (i, build) in builders.iter().enumerate() {
        let g = build();
        // Anything without a colour of its own stays white.
        let g = if g.mesh.as_ref().is_some_and(|m| {
            m.point_attributes.contains_key("color") || m.face_attributes.contains_key("color")
        }) {
            g
        } else {
            nodes::store_named_attribute(&g, Domain::Point, "color", &Field::vector(0.9, 0.9, 0.9))
        };
        let (col, row) = (i % 4, i / 4);
        let mut o = Object3D::mesh(Mesh::new(
            g.to_buffer_geometry(),
            standard(0xffffff, 0.55, 0.0).into(),
        ));
        o.position = Vector3::new(-3.3 + col as f32 * 2.2, 0.0, -1.2 + row as f32 * 2.4);
        o.cast_shadow = true;
        o.receive_shadow = true;
        s.add(o);
    }

    let mut camera = PerspectiveCamera::new(38.0, W as f32 / H as f32, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 3.7, 6.6);
    camera.look_at(Vector3::new(0.0, -0.2, 0.0));
    let mut hr = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(FORMAT)
        .build()
        .expect("a GPU adapter");
    let mut composer = EffectComposer::with_size(W, H);
    composer.set_screen_format(FORMAT);
    composer.add_pass(RenderPass::new());
    composer.add_pass(OutputPass::new());
    let px = hr.compose(&mut composer, &mut s, &camera);
    std::fs::create_dir_all("out").unwrap();
    std::fs::write("out/geometry_nodes_houdini.png", encode_png(W, H, &px)).unwrap();
    println!("wrote out/geometry_nodes_houdini.png");
}
