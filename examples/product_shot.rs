//! A product shot, staged and lit the way a studio photographer would do it.
//!
//! A chilled amber bottle with a brushed-metal cap, beaded with condensation,
//! stands on a glossy black plinth in front of a warm seamless sweep; a lower
//! stone plinth and a ball sit behind it to the left, and a black case lies
//! in front to the right. The camera is level, low and long — an 85 mm lens
//! at f/4, at about the bottle's shoulder height, so its verticals stay
//! straight (lens shift frames it, not tilt) and it stands tall — with the
//! bottle on the left third and room above for copy.
//!
//! The light, piece by piece:
//!
//! - two tall strip lights behind and either side, hidden from the camera:
//!   the frame shows them only as the bright lines running down the glass;
//! - a softbox above for the highlight across the shoulder and cap;
//! - a large soft fill from the front right, hidden, low, so the black case
//!   and the plinth's face read;
//! - a light behind the bottle aimed at the back wall, hidden, so the wall
//!   glows behind the subject and falls off to the edges — separation;
//! - a spot with a window-blind gobo throwing slatted light across the wall.
//!   With `PLANTS=<folder>` holding `monstera-deliciosa-potted-mid-century-plant.glb`
//!   and `rosemary-plant.glb`, a monstera out of frame throws its leaves'
//!   shadows instead, another stands soft in the background, and a potted
//!   rosemary sits behind the plinth.
//!
//! The surfaces carry wear baked into their roughness, and the glass has
//! condensation grown by simulation and a printed label laid on as a decal.
//! The glass disperses spectrally and focuses its amber onto the plinth
//! (regularised caustics); the cap is brushed and its machined edges are
//! rounded in shading; the case is a metallic-flake lacquer, worn at the
//! edges; dust drifts in the sun's beam. Graded with AgX's Medium High
//! Contrast look, a touch of glare and a real lens's vignette, fringing and
//! grain.
//!
//! ```text
//! cargo run --release --example product_shot --features raytrace,parallel
//! SPP=64 cargo run --release --example product_shot --features raytrace,parallel   # quick look
//! ```
//!
//! Writes `out/product_shot.png`, and `out/product_shot_catcher.png`: the same
//! shot with the sweep as a shadow catcher on a transparent background — the
//! products and their shadows, ready to lay over any backdrop.

use std::f32::consts::PI;

use threers::core::{ObjectKind, PathTraceOptions, Wear};
use threers::extras::studio::{self, panel_radiance, Cyclorama, Rig};
use threers::geometries::{
    condensation_haze, drops_to_mesh, particle_splash, simulate_condensation_runs, water_material,
    DropPhysics, ParticleSplash, Run,
};
use threers::math::{AgxLook, Matrix4, Quaternion, Vector2};
use threers::raytrace::{BackgroundMode, Glare, LensEffects, RaytraceRenderer, RaytraceSettings};
use threers::textures::procedural::{
    gobo, paper, relief_normal_map, softbox_gradient, travertine, Gobo, Imperfections, Relief,
    SoftboxFalloff,
};
use threers::{
    encode_png, Color, CylinderGeometry, LatheGeometry, Material, Mesh, Object3D,
    PerspectiveCamera, PhysicalMaterial, RectAreaLight, Scene, SphereGeometry, SpotLight,
    StandardMaterial, Vector3,
};

const W: u32 = 800;
const H: u32 = 1000;

/// The plinth's height: everything on it stands this much higher.
const PLINTH: f32 = 0.06;

fn main() {
    let spp = std::env::var("SPP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(256);

    // An 85 mm lens on a full-frame sensor: about 17° across the short side.
    // Level, at the bottle's shoulder, a little to the right so the bottle
    // sits on the left third; lens shift lifts the frame so the floor in
    // front does not eat the bottom of it.
    let mut camera = PerspectiveCamera::new(17.0, W as f32 / H as f32, 0.05, 50.0);
    camera.position = Vector3::new(0.09, PLINTH + 0.15, 2.4);
    camera.target = Vector3::new(0.09, PLINTH + 0.15, 0.0);
    camera.shift_y = 0.08;
    camera.f_stop = 4.0;
    camera.focus_on(Vector3::new(0.0, PLINTH + 0.12, 0.0));
    // `CLOSEUP=splash` (or 1), `bottle` or `rosemary`: that filling the
    // frame, to judge it.
    if let Ok(what) = std::env::var("CLOSEUP") {
        let (eye, at) = match what.as_str() {
            "bottle" => (
                Vector3::new(0.02, PLINTH + 0.09, 0.42),
                Vector3::new(0.0, PLINTH + 0.09, 0.0),
            ),
            "drops" => (
                Vector3::new(0.0, PLINTH + 0.146, 0.16),
                Vector3::new(0.0, PLINTH + 0.146, 0.05),
            ),
            "rosemary" => (
                Vector3::new(-0.08, PLINTH + 0.07, 0.36),
                Vector3::new(-0.1, PLINTH + 0.01, 0.11),
            ),
            _ => (
                Vector3::new(0.09, PLINTH + 0.06, 0.42),
                Vector3::new(0.09, PLINTH + 0.03, 0.085),
            ),
        };
        camera.position = eye;
        camera.target = at;
        camera.shift_y = 0.0;
        camera.f_stop = 16.0;
        camera.focus_on(at);
    }

    let mut settings = RaytraceSettings {
        samples_per_pixel: spp,
        // Millimetre drops on a four-metre set: the default offset (1e-4 of
        // the scene, half a millimetre here) would step rays clean through
        // the smallest drops and past where each is seated in the glass.
        // 10 µm, still far above f32's precision at these distances.
        ray_epsilon: 2e-6,
        max_bounces: 12,
        min_bounces: 4,
        // Glass in glass: a pane is two transmissions, and the bottle is
        // seen through itself and through its drops.
        transmission_max_bounces: 16,
        // Paths through the glass that find a strip light are what leave
        // white specks; clamping them costs a little of the caustic glow.
        clamp_indirect: 2.0,
        ..RaytraceSettings::final_quality()
    }
    .with_agx_look(AgxLook::MediumHighContrast)
    .with_glare(Glare::default())
    // A real lens: a breath of vignette and fringing. No grain, and no
    // regularised caustics: with small, bright kicker lights they put
    // fireflies across every diffuse surface for an effect this shot does
    // not show.
    .with_lens(LensEffects {
        grain: 0.0,
        ..LensEffects::subtle()
    });
    settings.denoise = true;

    let mut renderer = RaytraceRenderer::new(W, H);
    let mut scene = build(false);
    aim(&mut scene, &camera);
    renderer.set_settings(settings.clone());
    let rgba = renderer.render_to_rgba(&mut scene, &camera);
    std::fs::create_dir_all("out").ok();
    // A close-up goes to its own file: the product shot stays the product.
    let closeup = std::env::var("CLOSEUP").is_ok();
    let name = if closeup {
        "out/product_shot_closeup.png"
    } else {
        "out/product_shot.png"
    };
    std::fs::write(name, encode_png(W, H, &rgba)).expect("write the render");
    eprintln!("wrote {name} ({spp} samples)");
    if closeup {
        return;
    }

    // The same shot for compositing: the sweep catches the shadows and
    // otherwise vanishes.
    let mut scene = build(true);
    aim(&mut scene, &camera);
    renderer.set_settings(RaytraceSettings {
        background: BackgroundMode::Transparent,
        // Keep the bottle's reflection in the plinth's floor and its bounce
        // light, not only its shadow.
        catcher_reflections: true,
        // Half its samples go to the reflection, half to the shadow: twice
        // the samples for the same noise.
        samples_per_pixel: spp * 2,
        ..settings
    });
    let rgba = renderer.render_to_rgba(&mut scene, &camera);
    std::fs::write("out/product_shot_catcher.png", encode_png(W, H, &rgba))
        .expect("write out/product_shot_catcher.png");
    eprintln!("wrote out/product_shot_catcher.png");
}

/// Put the strip's reflection down the bottle's front left and the
/// kicker's on the cap's right shoulder: each light moved to where a mirror
/// would send its light into the camera from that spot
/// (`studio::aim_highlight`).
fn aim(scene: &mut Scene, camera: &PerspectiveCamera) {
    use threers::cameras::Camera;
    let view_proj = camera.projection_matrix().multiply(&camera.view_matrix());
    let ndc = |p: Vector3| {
        let c = p.apply_matrix4(&view_proj);
        threers::math::Vector2::new(c.x, c.y)
    };
    for (name, spot, distance) in [
        (
            "front_strip",
            Vector3::new(-0.051, PLINTH + 0.1, 0.029),
            0.9,
        ),
        // Just in from the right silhouette: the rim that lifts the bottle's
        // edge off the backdrop.
        ("rim_strip", Vector3::new(0.057, PLINTH + 0.1, 0.012), 1.0),
        (
            "cap_kicker",
            Vector3::new(0.018, PLINTH + 0.272, 0.016),
            0.8,
        ),
    ] {
        let mut id = None;
        scene.arena.traverse(scene.root, &mut |i, o| {
            if o.name == name {
                id = Some(i);
            }
        });
        if let Some(id) = id
            && !studio::aim_highlight(scene, id, camera, ndc(spot), distance)
        {
            eprintln!("{name}: nothing under its spot");
        }
    }
}

fn hidden(mut o: Object3D) -> Object3D {
    o.path_trace = Some(Box::new(PathTraceOptions::hidden_from_camera()));
    o
}

fn build(catcher: bool) -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::new(0.35, 0.33, 0.31);

    // --- the stage: a warm sweep, a glossy plinth, a stone one behind.
    let mut sweep = studio::cyclorama(
        Cyclorama {
            width: 4.0,
            depth: 3.0,
            height: 2.0,
            radius: 0.7,
            segments: 40,
        },
        Color::new(0.60, 0.55, 0.50),
    );
    // Seamless paper: a faint mottle and tooth, half a metre to a tile.
    let sheet = paper(512, 9, [1.0, 1.0, 1.0], 0.85);
    if let ObjectKind::Mesh(m) = &mut sweep.kind {
        m.material = std::sync::Arc::new(Material::Standard(
            StandardMaterial::new(Color::new(0.60, 0.55, 0.50))
                .with_roughness(1.0)
                .with_map(tiled(sheet.color, 8.0, 7.0))
                .with_roughness_map(tiled(sheet.roughness, 8.0, 7.0))
                .with_normal_map(tiled(sheet.normal, 8.0, 7.0)),
        ));
    }
    sweep.position = Vector3::new(0.0, 0.0, -0.4);
    if catcher {
        sweep.path_trace = Some(Box::new(PathTraceOptions::shadow_catcher()));
    }
    scene.add(sweep);

    // Black acrylic: a mirror-ish top that reflects the bottle, softened by
    // handling.
    let acrylic = StandardMaterial::new(Color::new(0.012, 0.012, 0.013))
        .with_roughness(1.0)
        .with_roughness_map(
            Imperfections {
                size: 512,
                ..Imperfections::handled(21)
            }
            .roughness_map(0.06, 0.3),
        );
    let mut plinth = Object3D::mesh(Mesh::new(
        LatheGeometry::new(&plinth_profile(0.17, PLINTH, 0.004), 128, 0.0, 2.0 * PI),
        Material::Standard(acrylic),
    ));
    plinth.name = "plinth".into();
    scene.add(plinth);

    // A lower, wider stone drum behind to the left, with a ball on it: depth,
    // and a second shape for the eye to rest on that does not compete.
    // Travertine: banded, mottled and pored, in colour, roughness and relief.
    let rock = travertine(512, 4, [0.66, 0.6, 0.52]);
    let stone = StandardMaterial::new(Color::WHITE)
        .with_roughness(1.0)
        .with_map(tiled(rock.color, 2.0, 1.0))
        .with_roughness_map(tiled(rock.roughness, 2.0, 1.0))
        .with_normal_map(tiled(rock.normal, 2.0, 1.0));
    let mut drum = Object3D::mesh(Mesh::new(
        LatheGeometry::new(&plinth_profile(0.09, 0.035, 0.006), 96, 0.0, 2.0 * PI),
        Material::Standard(stone.clone()),
    ));
    drum.position = Vector3::new(-0.16, 0.0, -0.62);
    drum.name = "drum".into();
    scene.add(drum);
    let mut ball = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.038, 64, 32),
        Material::Standard(stone),
    ));
    ball.position = Vector3::new(-0.16, 0.035 + 0.038, -0.62);
    ball.name = "ball".into();
    scene.add(ball);

    // --- the product.
    let profile = bottle_profile();
    let bottle_geometry = LatheGeometry::new(&profile, 96, 0.0, 2.0 * PI);

    // Condensation, grown: nucleation, growth, merging, and the heavy drops
    // running down and clearing tracks (`drop_physics`). What is too fine to
    // see as drops is the frosting — a roughness map, below — and the runs
    // wipe it clear.
    let started = std::time::Instant::now();
    let physics = DropPhysics {
        sites: 80_000,
        steps: 36,
        nucleation: 500,
        growth: 4e-7,
        // Heavy enough to run now and then: a few clean tracks.
        critical_radius: 0.0022,
        max_run: 0.12,
        max_slope: 1.75,
        // The cold liquid fills the body: the shoulder and neck above it
        // stay warm and clear.
        fill_line: Some((PLINTH + 0.135, PLINTH + 0.17)),
        // None on the paper label's front, which soaks it up.
        exclude: vec![(
            Vector3::new(-0.07, PLINTH + 0.038, 0.02),
            Vector3::new(0.07, PLINTH + 0.132, 0.08),
        )],
        seed: 7,
        ..Default::default()
    };
    let (water, runs) = simulate_condensation_runs(
        &bottle_geometry,
        Matrix4::translation(Vector3::new(0.0, PLINTH, 0.0)),
        &physics,
    );
    // Drops under a third of a millimetre are the frosting, not geometry;
    // small beads stand tall, big ones spread flatter and less round.
    let visible: Vec<_> = water
        .iter()
        .copied()
        .filter(|d| d.radius >= 0.00035)
        .collect();
    eprintln!(
        "condensation: {} drops ({} visible, {} runs) in {:.2?}",
        water.len(),
        visible.len(),
        runs.len(),
        started.elapsed()
    );
    let (beads, grown): (Vec<_>, Vec<_>) = visible.into_iter().partition(|d| d.radius < 0.0008);
    // Contact angles of water on clean glass, 50–65°: small beads rounder,
    // big drops flatter; rims only a little uneven.
    for (drops, angle, irregularity, segments, name) in [
        (beads, 1.12, 0.08, 16, "beads"),
        (grown, 0.92, 0.14, 32, "drops"),
    ] {
        let mut o = Object3D::instanced_mesh(drops_to_mesh(
            &drops,
            water_material(),
            angle,
            irregularity,
            segments,
        ));
        o.name = name.into();
        // Seated into the glass: where they overlap it is water (see
        // `drops_to_mesh`).
        o.path_trace_mut().priority = 1;
        scene.add(o);
    }

    // The glass, frosted by the fine mist where the cold liquid is behind it
    // and wiped clear down each run: roughness from the simulation, laid
    // out in the lathe's own UVs (u round, v along the profile's points).
    let haze = haze_map(&profile, &physics, &runs, 1024, 512);
    let mut glass = PhysicalMaterial::new(Color::WHITE)
        .with_roughness(1.0)
        .with_transmission(1.0, 1.5, 0.1)
        .with_attenuation(Color::new(0.85, 0.45, 0.12), 0.08)
        .with_roughness_map(haze);
    // Amber bottle glass has little fire; dispersion is for crystal.
    glass.dispersion = 0.0;
    let mut bottle = Object3D::mesh(Mesh::new(
        bottle_geometry.clone(),
        Material::Physical(glass),
    ));
    bottle.position = Vector3::new(0.0, PLINTH, 0.0);
    bottle.name = "bottle".into();
    let bottle_id = scene.add(bottle);

    // The label: printed paper wrapped a third of the way round the body,
    // laid on as a decal so it sits exactly on the glass.
    let (art, foil_mask) = label_textures();
    let mut label = threers::core::Decal::label(art, 0.059, 0.085, 0.09, 2.1);
    // Varnished stock: a soft sheen, not bare paper.
    label.roughness = 0.38;
    // The gold rules, ring and medallion are hot-foil stamped: a second
    // layer over the print, metal.
    let mut foil = threers::core::Decal::label(foil_mask, 0.059, 0.085, 0.09, 2.1);
    // Satin, as hot foil is: smooth enough to be metal, rough enough to
    // gather the softboxes into a gold sheen instead of mirroring the dark.
    foil.roughness = 0.42;
    foil.metalness = 1.0;
    let decals = &mut scene
        .arena
        .get_mut(bottle_id)
        .unwrap()
        .path_trace_mut()
        .decals;
    decals.push(label);
    decals.push(foil);

    // A splash of the drink round the bottle's foot, frozen as it crowns.
    let drink = PhysicalMaterial::new(Color::WHITE)
        .with_roughness(0.02)
        .with_transmission(1.0, 1.34, 0.05)
        // Whisky: a millimetre sheet of it pale gold, the rim and the pool's
        // few millimetres amber — the colour is in its depth.
        .with_attenuation(Color::new(0.88, 0.52, 0.18), 0.012);
    let started = std::time::Instant::now();
    // A splash beside the bottle, made as a fluid simulator makes one:
    // liquid thrown out of an impact and flown to the moment frozen, then
    // meshed from its particles (`ParticleSplash`) — the crown's flare, its
    // jets beading into drops and the ring wave on the pool all come out of
    // where the liquid went.
    let crown = particle_splash(&ParticleSplash {
        radius: 0.022,
        speed: 0.9,
        time: 0.04,
        jets: 16,
        particle: 0.0009,
        pool: 0.05,
        seed: 3,
        ..ParticleSplash::default()
    });
    eprintln!(
        "splash: {} triangles in {:.2?}",
        crown.index.as_ref().map_or(0, |i| i.len() / 3),
        started.elapsed()
    );
    let mut splash = Object3D::mesh(Mesh::new(crown, Material::Physical(drink)));
    splash.position = Vector3::new(0.09, PLINTH, 0.085);
    splash.name = "splash".into();
    scene.add(splash);

    // The cap: brushed aluminium — the brushing a relief, the wear a
    // roughness map — with its machined edges rounded in shading and a
    // little grime where the cap meets the glass.
    let metal = StandardMaterial::new(Color::new(0.9, 0.88, 0.85))
        .with_metalness(1.0)
        .with_roughness(1.0)
        .with_roughness_map(
            Imperfections {
                size: 512,
                ..Imperfections::worn_metal(5)
            }
            .roughness_map(0.18, 0.4),
        )
        .with_normal_map(relief_normal_map(512, Relief::Brushed { seed: 4 }, 3.0));
    let mut cap = Object3D::mesh(Mesh::new(
        LatheGeometry::new(&cap_profile(), 96, 0.0, 2.0 * PI),
        Material::Standard(metal),
    ));
    cap.position = Vector3::new(0.0, PLINTH, 0.0);
    cap.name = "cap".into();
    cap.path_trace_mut().bevel = 0.0012;
    cap.path_trace_mut().wear = Some(Wear {
        edge_radius: 0.0015,
        edge_amount: 0.0,
        cavity_radius: 0.004,
        cavity_amount: 0.5,
        cavity_color: Color::new(0.25, 0.2, 0.15),
        noise_scale: 0.002,
        ..Default::default()
    });
    scene.add(cap);

    // The case, lying on the floor in front to the right, turned to show its
    // end: deep metallic-flake lacquer under a clearcoat, its edges rounded
    // in shading and worn a little bare.
    // Piano-black lacquer: a near-black base under a deep, smooth coat, so
    // what it shows is the studio's reflection, not its own colour.
    let lacquer = PhysicalMaterial::new(Color::new(0.012, 0.01, 0.011))
        .with_roughness(0.25)
        .with_clearcoat(1.0, 0.04);
    let mut case = Object3D::mesh(Mesh::new(
        CylinderGeometry::new(0.04, 0.04, 0.085, 64, 1, false, 0.0, 2.0 * PI),
        Material::Physical(lacquer),
    ));
    case.path_trace_mut().bevel = 0.002;
    case.path_trace_mut().wear = Some(Wear {
        edge_radius: 0.0025,
        edge_amount: 0.6,
        edge_color: Color::new(0.8, 0.78, 0.74),
        cavity_amount: 0.0,
        noise_scale: 0.003,
        ..Default::default()
    });
    case.quaternion = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.7).multiply(
        Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), PI / 2.0),
    );
    case.position = Vector3::new(0.27, 0.04, 0.2);
    case.name = "case".into();
    scene.add(case);

    // --- the light.
    let centre = Vector3::new(0.0, PLINTH + 0.13, 0.0);
    // Strips for the edges and a softbox on top: the bottle rig.
    for light in Rig::bottle(Vector3::new(0.0, PLINTH, 0.0), 0.5, 0.25, 0.9).lights() {
        scene.add(hidden(light));
    }
    // A tall strip and a small kicker, placed by where their reflections
    // should land (`aim`, after the camera is known): a long highlight down
    // the bottle's front left, a glint on the cap's shoulder.
    scene.add(hidden(studio::place(
        studio::strip_light(0.6, 0.1, 80.0),
        "front_strip",
        Vector3::new(-1.0, 0.5, 1.0),
        centre,
    )));
    scene.add(hidden(studio::place(
        RectAreaLight::ellipse(Color::WHITE, 40.0, 0.05, 0.05),
        "cap_kicker",
        Vector3::new(1.0, 0.8, 1.0),
        centre,
    )));
    scene.add(hidden(studio::place(
        studio::strip_light(0.6, 0.08, 60.0),
        "rim_strip",
        Vector3::new(1.0, 0.5, -1.0),
        centre,
    )));
    // Fill: big, soft and dim, from the front right and low, so the case and
    // the plinth's face are not black holes.
    let fill = RectAreaLight::new(
        Color::new(1.0, 0.97, 0.93),
        panel_radiance(0.18, 1.2, 0.8, 1.4),
        1.2,
        0.8,
    )
    .with_map(softbox_gradient(64, SoftboxFalloff::default()));
    scene.add(hidden(studio::place(
        fill,
        "fill",
        Vector3::new(0.9, 0.25, 1.1),
        centre,
    )));
    // The background light: on the floor behind the bottle, aimed at the
    // wall, so the wall glows behind the subject and falls off around it.
    let glow = RectAreaLight::ellipse(
        Color::new(1.0, 0.9, 0.78),
        panel_radiance(0.5, 0.5, 0.5, 1.0),
        0.5,
        0.5,
    )
    .with_map(softbox_gradient(
        64,
        SoftboxFalloff::Radial {
            edge: 0.1,
            exponent: 1.5,
        },
    ));
    scene.add(hidden(studio::place(
        glow,
        "background",
        Vector3::new(0.05, 0.05, -0.45),
        Vector3::new(0.05, 0.55, -1.9),
    )));
    // Sun raking across the wall from the upper left: through blinds, or —
    // with the plants to hand (`PLANTS`) — through a monstera's leaves.
    // A patch of it behind the bottle, not the whole wall: narrow, soft at
    // its edge, dimmer, so it frames the product instead of competing.
    let plants = plants_dir();
    let mut sun = SpotLight::new(Color::new(1.0, 0.86, 0.66), 7.0);
    sun.angle = 0.13;
    sun.penumbra = 0.6;
    if plants.is_none() {
        sun.map = Some(gobo(
            512,
            Gobo::Blinds {
                slats: 11,
                open: 0.5,
                softness: 0.45,
                angle: 0.5,
            },
        ));
    } else {
        // The leaves are the gobo: a little wider, so their shapes have room.
        sun.angle = 0.16;
        sun.penumbra = 0.5;
    }
    // Aimed by the object, as the area lights are: down its local −Z.
    sun.direction = Vector3::new(0.0, 0.0, -1.0);
    let mut sun = Object3D::light(sun);
    sun.name = "blinds".into();
    sun.position = Vector3::new(-1.4, 1.6, 0.9);
    sun.look_at(Vector3::new(-0.12, 0.42, -1.85));
    scene.add(sun);
    if let Some(dir) = &plants {
        add_plants(&mut scene, dir);
    }
    // Dust drifting through the sun's beam above the plinth.
    // Dust in the sun's beam only — a few motes near the wall where the beam
    // falls, not a haze over the frame.
    scene.add(studio::dust_motes(
        Vector3::new(-0.35, 0.35, -1.1),
        Vector3::new(0.25, 0.8, -0.7),
        120,
        (0.0003, 0.0008),
        5,
    ));
    scene
}

/// The folder `PLANTS` names, if it holds the two plants the shot uses —
/// `monstera-deliciosa-potted-mid-century-plant.glb` and `rosemary-plant.glb`
/// (downloaded models, not in the repository). Without it the shot renders
/// as it always has.
fn plants_dir() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var("PLANTS").ok()?);
    let ok = [MONSTERA, ROSEMARY].iter().all(|f| dir.join(f).exists());
    if !ok {
        eprintln!(
            "PLANTS: {} lacks {MONSTERA} or {ROSEMARY}; rendering without plants",
            dir.display()
        );
    }
    ok.then_some(dir)
}

const MONSTERA: &str = "monstera-deliciosa-potted-mid-century-plant.glb";
const ROSEMARY: &str = "rosemary-plant.glb";

/// A glTF file's meshes whose names pass `keep`, each with its world matrix
/// as the file placed it, and their world bounds together. Textures over
/// 2048 are halved as they decode. (These two files' translucency colours
/// are their leaves' own greens, so `translucency_from_base_color` stays
/// off: it is for exports that carry a viewer's default instead.)
fn load_meshes(
    path: &std::path::Path,
    keep: impl Fn(&str) -> bool,
) -> (Vec<(Mesh, Matrix4)>, Vector3, Vector3) {
    use threers::loaders::{gltf_add_to_scene, GltfLoader, GltfOptions};
    let bytes = std::fs::read(path).expect("read the plant");
    let options = GltfOptions {
        max_texture_size: Some(2048),
        ..Default::default()
    };
    let loaded = GltfLoader::parse_glb_with_options(&bytes, options).expect("parse the plant");
    let mut file = Scene::new();
    let roots = gltf_add_to_scene(&mut file, loaded);
    file.update_world();
    let (mut lo, mut hi) = (
        Vector3::new(f32::MAX, f32::MAX, f32::MAX),
        Vector3::new(f32::MIN, f32::MIN, f32::MIN),
    );
    let mut out = Vec::new();
    let mut stack = roots;
    while let Some(id) = stack.pop() {
        let Some(o) = file.arena.get(id) else {
            continue;
        };
        stack.extend(o.children.iter().copied());
        if let ObjectKind::Mesh(m) = &o.kind
            && keep(&o.name)
        {
            for p in m.geometry.positions().into_iter().flatten() {
                let p = p.apply_matrix4(&o.matrix_world);
                lo = Vector3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = Vector3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
            out.push((m.clone(), o.matrix_world));
        }
    }
    (out, lo, hi)
}

/// `meshes` under one group, so the group's transform places them all.
fn grouped(
    scene: &mut Scene,
    meshes: Vec<(Mesh, Matrix4)>,
    group: Object3D,
) -> threers::core::ObjectId {
    let g = scene.add(group);
    for (m, world) in meshes {
        let mut o = Object3D::mesh(m);
        o.apply_matrix4(&world);
        scene.add_to(g, o);
    }
    g
}

/// The plants: a monstera out of frame, in the sun's beam, its leaves the
/// gobo — the shadow of real leaves on the wall, which no procedural dapple
/// quite matches — hidden from the camera; the same monstera seen, soft, in
/// the background; and a potted rosemary behind the plinth.
fn add_plants(scene: &mut Scene, dir: &std::path::Path) {
    let started = std::time::Instant::now();
    // The monstera stands on the floor along the beam, two thirds of the way
    // from the light to the wall: near enough to it that the leaves' shadows
    // are leaf-sized and crisp-edged. Shadow only: neither the camera nor
    // the glossy plinth sees it.
    let (meshes, lo, _) = load_meshes(&dir.join(MONSTERA), |_| true);
    let mut plant = Object3D::group();
    plant.name = "monstera".into();
    plant.position = Vector3::new(-0.55, -lo.y, -0.95);
    plant.quaternion = threers::math::Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.7);
    plant.path_trace = Some(Box::new(PathTraceOptions {
        visibility: threers::core::RayVisibility {
            camera: false,
            glossy: false,
            transmission: false,
            diffuse: false,
            ..threers::core::RayVisibility::ALL
        },
        ..Default::default()
    }));
    grouped(scene, meshes, plant);

    // A second of it, seen: off its tall stand, its pot on the floor at the
    // back right, where the wall is empty — cropped by the frame's edge and
    // soft in the lens's depth of field, the room the product stands in.
    let (meshes, lo, _) = load_meshes(&dir.join(MONSTERA), |n| !n.starts_with("Stand"));
    let mut seen = Object3D::group();
    seen.name = "monstera in the background".into();
    seen.position = Vector3::new(0.62, -lo.y, -1.45);
    seen.quaternion = threers::math::Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 2.3);
    grouped(scene, meshes, seen);

    // The rosemary in its terracotta pot, 22 cm tall, on the floor behind the
    // plinth's left side: a kitchen herb by the drink, a little out of focus.
    let (meshes, lo, hi) = load_meshes(&dir.join(ROSEMARY), |_| true);
    let k = 0.22 / (hi.y - lo.y).max(1e-6);
    let centre = (lo + hi) * 0.5;
    let mut pot = Object3D::group();
    pot.name = "rosemary".into();
    pot.scale = Vector3::new(k, k, k);
    pot.quaternion = threers::math::Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.6);
    let offset =
        Vector3::new(-centre.x * k, -lo.y * k, -centre.z * k).apply_quaternion(pot.quaternion);
    pot.position = Vector3::new(-0.23, 0.0, -0.32) + offset;
    grouped(scene, meshes, pot);
    eprintln!("plants: in {:.2?}", started.elapsed());
}

/// A drum's outline: `radius` wide, `height` tall, its top edge rounded by
/// `bevel` so it catches a line of light.
fn plinth_profile(radius: f32, height: f32, bevel: f32) -> Vec<Vector2> {
    let mut p = vec![
        Vector2::new(0.0, 0.0),
        Vector2::new(radius, 0.0),
        Vector2::new(radius, height - bevel),
    ];
    arc(
        &mut p,
        Vector2::new(radius - bevel, height - bevel),
        bevel,
        0.0,
        PI / 2.0,
        8,
    );
    p.push(Vector2::new(0.0, height));
    p
}

/// The bottle's outline, bottom centre to top centre, in metres: a domed
/// base (the punt) inside a rounded heel, straight walls, a shoulder that
/// rolls into the neck on one smooth curve, and a bead under the cap. No
/// edge is sharp — the highlights that run along a real bottle's curves are
/// most of what says "glass".
fn bottle_profile() -> Vec<Vector2> {
    let mut p = Vec::new();
    // The punt: the base domes up into the bottle.
    for i in 0..=8 {
        let t = i as f32 / 8.0;
        p.push(Vector2::new(0.042 * t, 0.006 * (1.0 - t * t) + 0.0012 * t));
    }
    // Out to the resting ring and round the heel (radius 8 mm).
    p.push(Vector2::new(0.050, 0.0));
    arc(
        &mut p,
        Vector2::new(0.050, 0.008),
        0.008,
        -PI / 2.0,
        0.0,
        10,
    );
    // The walls, very slightly fuller at the top.
    for i in 1..=6 {
        let t = i as f32 / 6.0;
        p.push(Vector2::new(0.058 + 0.0008 * t * t, 0.008 + 0.142 * t));
    }
    // The shoulder: one cubic from the wall into the neck.
    bezier(
        &mut p,
        [
            Vector2::new(0.0588, 0.150),
            Vector2::new(0.0590, 0.186),
            Vector2::new(0.0240, 0.188),
            Vector2::new(0.0205, 0.208),
        ],
        20,
    );
    // The neck, narrowing a little, then a rounded bead.
    p.push(Vector2::new(0.0198, 0.2205));
    arc(
        &mut p,
        Vector2::new(0.0198, 0.2245),
        0.004,
        -PI / 2.0,
        PI / 2.0,
        10,
    );
    // The finish the cap screws onto, and a rounded lip.
    p.push(Vector2::new(0.0185, 0.2290));
    p.push(Vector2::new(0.0185, 0.2480));
    arc(
        &mut p,
        Vector2::new(0.0165, 0.2480),
        0.002,
        0.0,
        PI / 2.0,
        6,
    );
    p.push(Vector2::new(0.0, 0.2500));
    p
}

/// The cap's outline: a short tube over the finish, its top edge rounded.
fn cap_profile() -> Vec<Vector2> {
    let mut p = vec![Vector2::new(0.0, 0.2310), Vector2::new(0.0240, 0.2310)];
    arc(
        &mut p,
        Vector2::new(0.0240, 0.2325),
        0.0015,
        -PI / 2.0,
        0.0,
        4,
    );
    p.push(Vector2::new(0.0255, 0.2770));
    arc(
        &mut p,
        Vector2::new(0.0215, 0.2770),
        0.004,
        0.0,
        PI / 2.0,
        10,
    );
    p.push(Vector2::new(0.0, 0.2810));
    p
}

/// Points along a circular arc from angle `a0` to `a1`, the first left out
/// (it is the previous segment's end).
fn arc(p: &mut Vec<Vector2>, centre: Vector2, r: f32, a0: f32, a1: f32, steps: usize) {
    for i in 1..=steps {
        let a = a0 + (a1 - a0) * i as f32 / steps as f32;
        p.push(Vector2::new(centre.x + r * a.cos(), centre.y + r * a.sin()));
    }
}

/// Points along a cubic Bézier, the first left out.
fn bezier(p: &mut Vec<Vector2>, c: [Vector2; 4], steps: usize) {
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        p.push(Vector2::new(
            c.iter().zip(w).map(|(v, k)| v.x * k).sum(),
            c.iter().zip(w).map(|(v, k)| v.y * k).sum(),
        ));
    }
}

/// The label's artwork and its foil: cream paper with a fine grain, a deep
/// red band, lines of small type above and below it, and — in the second
/// texture, as an alpha mask — the gold rules, border, ring and engraved
/// medallion that are foil-stamped over the print. Drawn texel by texel, as
/// a stand-in for a designer's files.
fn label_textures() -> (
    std::sync::Arc<threers::textures::Texture>,
    std::sync::Arc<threers::textures::Texture>,
) {
    let (w, h) = (1024u32, 512u32);
    let mut art = Vec::with_capacity((w * h * 4) as usize);
    let mut foil = Vec::with_capacity((w * h * 4) as usize);
    let hash = |x: u32, y: u32| {
        let mut v = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841);
        v ^= v >> 15;
        v = v.wrapping_mul(0x2c1b_3c6d);
        v ^= v >> 12;
        (v >> 8) as f32 / (1u32 << 24) as f32
    };
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let band = (v - 0.5).abs() < 0.2;
            let rule = ((v - 0.5).abs() - 0.24).abs() < 0.008;
            let (dx, dy) = ((u - 0.5) * 2.0, (v - 0.5) * 1.0);
            let r = (dx * dx + dy * dy).sqrt();
            let medallion = r < 0.15;
            let engraved = medallion && (r * 140.0).sin() > 0.6;
            let ring = (r - 0.17).abs() < 0.006;
            let edge = u < 0.015 || u > 0.985 || v < 0.03 || v > 0.97;
            // Lines of type: short dark dashes in rows, words of random
            // length, centred, in the cream bands.
            let row = |centre: f32, half: f32| (v - centre).abs() < 0.012 && (u - 0.5).abs() < half;
            let in_type = row(0.84, 0.28) || row(0.80, 0.2) || row(0.16, 0.24) || row(0.12, 0.16);
            let glyph = in_type && {
                let word = (u * 40.0).floor() as u32;
                let gap = hash(word, (v * 50.0) as u32) < 0.18;
                let stroke = (u * 260.0).fract() < 0.55;
                !gap && stroke
            };
            let grain = 1.0 + (hash(x, y) - 0.5) * 0.06 + (hash(x / 6, y / 6) - 0.5) * 0.05;
            let paper = [0.86 * grain, 0.81 * grain, 0.70 * grain];
            let red = [0.22 * grain, 0.025, 0.022];
            let ink = [0.18, 0.12, 0.09];
            let c = if (medallion && !engraved) || (band && !medallion) {
                red
            } else if glyph {
                ink
            } else {
                paper
            };
            let enc = |v: f32| ((v.clamp(0.0, 1.0).powf(1.0 / 2.2)) * 255.0 + 0.5) as u8;
            art.extend_from_slice(&[enc(c[0]), enc(c[1]), enc(c[2]), 255]);
            let gold = ring || rule || engraved || edge;
            foil.extend_from_slice(&[214, 172, 92, if gold { 255 } else { 0 }]);
        }
    }
    let make = |data: Vec<u8>| {
        let mut t = threers::textures::Texture::new(
            w,
            h,
            threers::textures::TextureFormat::Rgba8UnormSrgb,
            data,
        );
        t.flip_y = false;
        std::sync::Arc::new(t)
    };
    (make(art), make(foil))
}

/// The frosting on the bottle as a roughness map in the lathe's UVs: for
/// each texel, the point of the glass it lands on (u round the axis, v
/// through the profile's points, as `LatheGeometry` lays them), and how
/// much mist covers it there (`condensation_haze`) — clear glass at 0.02,
/// frosted up to 0.16, mottled. Misted glass still mirrors the softboxes as
/// soft bars; frost it much further and the bottle loses its highlights.
fn haze_map(
    profile: &[Vector2],
    physics: &DropPhysics,
    runs: &[Run],
    w: u32,
    h: u32,
) -> std::sync::Arc<threers::textures::Texture> {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32 * (profile.len() - 1) as f32;
        let j = (v.floor() as usize).min(profile.len() - 2);
        let t = v - j as f32;
        let p = Vector2::new(
            profile[j].x + (profile[j + 1].x - profile[j].x) * t,
            profile[j].y + (profile[j + 1].y - profile[j].y) * t,
        );
        for x in 0..w {
            let phi = (x as f32 + 0.5) / w as f32 * 2.0 * PI;
            let world = Vector3::new(p.x * phi.sin(), p.y + PLINTH, p.x * phi.cos());
            let k = condensation_haze(world, physics, runs);
            let mottle = 0.65
                + 0.35
                    * ((world.y * 410.0 + 3.0 * phi).sin() * (world.y * 170.0 - 7.0 * phi).sin())
                        .abs();
            let b = ((0.02 + 0.14 * k * mottle) * 255.0 + 0.5) as u8;
            data.extend_from_slice(&[b, b, b, 255]);
        }
    }
    let mut t =
        threers::textures::Texture::new(w, h, threers::textures::TextureFormat::Rgba8Unorm, data);
    t.flip_y = false;
    std::sync::Arc::new(t)
}

/// `t` repeated `rx × ry` times across its surface.
fn tiled(
    t: std::sync::Arc<threers::textures::Texture>,
    rx: f32,
    ry: f32,
) -> std::sync::Arc<threers::textures::Texture> {
    let mut t = std::sync::Arc::unwrap_or_clone(t);
    t.repeat = Vector2::new(rx, ry);
    std::sync::Arc::new(t)
}
