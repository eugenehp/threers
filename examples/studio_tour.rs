//! Tools for shaping, rigging and burning things, and for making parts, in one
//! program and one picture.
//!
//! A drawing bent by pins, a figure given a skeleton, a ball sculpted and
//! painted, a fire; a part with a spring and lettering, one pin in many sizes,
//! a frame with its cut list, a mould; milling paths, parts nested on a sheet,
//! a tray folded with closed corners, and two people's versions merged.
//!
//! ```bash
//! cargo run --release --example studio_tour --features render,brep-kernel,captions
//! ```
//!
//! Writes `out/studio_tour.png`, and `out/studio_tour.gcode`.

use std::f64::consts::{FRAC_PI_6, TAU};
use threers::brep::{Body, BooleanOp};
use threers::brush::{Brush, ColorPainter, Sculptor, Tool};
use threers::cad::{
    mould, nest, unfold, Along, Combine, Configurations, Corner, Corners, Cutter, EdgeRef, Feature,
    Flange, Frame, FrameDesign, History, Lettering, Milling, MouldOptions, NestPart, Nesting,
    Roughing, Sketch, Stock, Versions,
};
use threers::exporters::{write_gcode, GcodeOptions};
use threers::fire::{Feed, Fire, FireOptions};
use threers::geometries::finger_box::PlanarRegion;
use threers::nurbs::V3;
use threers::overlay::Overlay;
use threers::prelude::*;
use threers::rigging::{FitOptions, Rig};
use threers::utils::sdf_mesh::{capsule_union_mesh, Capsule};
use threers::warp::{Pin, Puppet};
use threers::Params;

const CELL: [u32; 2] = [560, 420];
const CELLS: [u32; 2] = [4, 3];
const STEEL: u32 = 0x9fb2c6;
const BRASS: u32 = 0xd9a441;
const RED: u32 = 0xc8553d;
const TEAL: u32 = 0x4f9d95;
const BLUE: u32 = 0x3f7fbf;
const INK: u32 = 0x26303a;

type Failure = Box<dyn std::error::Error>;

fn main() -> Result<(), Failure> {
    std::fs::create_dir_all("out")?;
    let mut page = Page::new()?;
    puppet(&mut page)?;
    rigged(&mut page)?;
    sculpted(&mut page)?;
    burning(&mut page);
    lettered(&mut page)?;
    sizes(&mut page)?;
    framed(&mut page)?;
    moulded(&mut page)?;
    milled(&mut page)?;
    nested(&mut page)?;
    folded(&mut page)?;
    merged(&mut page)?;
    let [w, h] = [0, 1].map(|k| CELL[k] * CELLS[k]);
    let png = threers::encode_png(w, h, page.paper.pixels());
    std::fs::write("out/studio_tour.png", png)?;
    println!("wrote out/studio_tour.png");
    Ok(())
}

/// A figure drawn flat, and the same bent by five pins.
fn puppet(page: &mut Page) -> Result<(), Failure> {
    let (w, h) = (280u32, 340u32);
    let limbs: [([f32; 2], [f32; 2], f32, u32); 6] = [
        ([140.0, 130.0], [140.0, 210.0], 30.0, TEAL),
        ([118.0, 118.0], [40.0, 118.0], 13.0, BRASS),
        ([162.0, 118.0], [240.0, 118.0], 13.0, BRASS),
        ([126.0, 230.0], [108.0, 315.0], 15.0, STEEL),
        ([154.0, 230.0], [172.0, 315.0], 15.0, STEEL),
        ([140.0, 62.0], [140.0, 64.0], 32.0, RED),
    ];
    let mut image = vec![0u8; (w * h * 4) as usize];
    for (i, px) in image.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let p = [(i as u32 % w) as f32, (i as u32 / w) as f32];
        for (a, b, r, color) in limbs {
            let (d, e) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
            let t = (d[0] * e[0] + d[1] * e[1]) / (d[0] * d[0] + d[1] * d[1]);
            let t = t.clamp(0.0, 1.0);
            if (e[0] - d[0] * t).hypot(e[1] - d[1] * t) < r {
                let [_, r, g, b] = color.to_be_bytes();
                // Chequered, so that the bending shows.
                let dark = ((p[0] / 12.0) as u32 + (p[1] / 12.0) as u32).is_multiple_of(2);
                let c = [r, g, b].map(|c| if dark { c / 4 * 3 } else { c });
                px.copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }
    let mut puppet = Puppet::new(w, h, &image, 9.0)?;
    puppet.pins = vec![
        Pin::new([140.0, 170.0]),
        Pin::new([45.0, 118.0]).to([62.0, 35.0]),
        Pin::new([235.0, 118.0]).to([215.0, 190.0]),
        Pin::new([108.0, 312.0]),
        Pin::new([172.0, 312.0]).to([215.0, 280.0]),
        Pin::new([140.0, 50.0]).to([152.0, 55.0]),
    ];
    let bent = puppet.pose().draw(w, h, &image);
    let cell = [0, 0];
    page.blank(cell);
    for (x, px) in [(0, &image), (280, &bent)] {
        let over: Vec<u8> = px.as_chunks::<4>().0.iter().flat_map(paper).collect();
        page.paper.put_image_data(x, 75, w, h, &over);
    }
    page.title(cell, "Puppet", "One picture, six pins");
    Ok(())
}

/// A pixel over the page.
fn paper(p: &[u8; 4]) -> [u8; 4] {
    let a = u32::from(p[3]);
    let on = |c: u8, back: u32| ((u32::from(c) * a + back * (255 - a)) / 255) as u8;
    [on(p[0], 0xfa), on(p[1], 0xfb), on(p[2], 0xfc), 255]
}

/// Two units high, looking along z with y up.
fn figure() -> BufferGeometry {
    let cap = |a: V3, b: V3, ra: f64, rb: f64| Capsule { a, b, ra, rb };
    let mut all = vec![
        cap([0.0, 1.0, 0.0], [0.0, 1.45, 0.0], 0.17, 0.2),
        cap([0.0, 1.5, 0.0], [0.0, 1.72, 0.0], 0.07, 0.07),
        cap([0.0, 1.82, 0.01], [0.0, 1.88, 0.01], 0.13, 0.12),
    ];
    for s in [-1.0, 1.0] {
        let at = |x: f64, y: f64, z: f64| [x * s, y, z];
        all.push(cap(at(0.24, 1.52, 0.0), at(0.67, 1.26, 0.0), 0.065, 0.05));
        all.push(cap(at(0.67, 1.26, 0.0), at(0.86, 1.15, 0.0), 0.05, 0.035));
        all.push(cap(at(0.11, 1.0, 0.0), at(0.13, 0.1, 0.0), 0.1, 0.05));
        all.push(cap(at(0.13, 0.05, -0.02), at(0.14, 0.05, 0.17), 0.05, 0.04));
    }
    capsule_union_mesh(&all, 0.02)
}

/// A mesh with no skeleton gets one, and waves.
fn rigged(page: &mut Page) -> Result<(), Failure> {
    let skin = figure();
    let rig = Rig::fit(&skin, &FitOptions::default())?;
    let mut scene = lit();
    let mut root = |x: f32| {
        let mut o = Object3D::group();
        o.position = Vector3::new(x, 0.0, -1.0);
        o.rotate_x(std::f32::consts::FRAC_PI_2);
        scene.add(o)
    };
    let (still, moved) = (root(-0.95), root(0.95));
    let mut glass = StandardMaterial::new(Color::from_hex(STEEL));
    glass.transparent = Some(true);
    glass.opacity = 0.3;
    let mut plain = Object3D::mesh(Mesh::new(skin.clone(), glass.into()));
    plain.render_order = 1;
    scene.add_to(still, plain);
    let bones: Vec<[V3; 2]> = rig.bones().iter().map(|b| [b.1, b.2]).collect();
    scene.add_to(still, wires(bones, RED));
    let one = rig.add_to(&mut scene, moved, &skin, paint(TEAL))?;
    let turns = [
        ("LeftArm", 1.3),
        ("LeftForeArm", 0.7),
        ("RightArm", 0.5),
        ("LeftUpLeg", 0.45),
        ("Spine", -0.15),
        ("Head", 0.25),
    ];
    for (name, by) in turns {
        let joint = rig.joint(name).ok_or("the figure lacks a joint")?;
        if let Some(o) = scene.get_mut(one.joints[joint]) {
            o.rotate_z(by);
        }
    }
    page.scene([1, 0], &mut scene, &eye([0.0, 0.0, 0.15], 5.0));
    let below = format!(
        "{} joints found, and how the skin follows them",
        rig.joints().len()
    );
    page.title([1, 0], "A skeleton by itself", &below);
    Ok(())
}

/// A ball pulled, creased and painted with brushes.
fn sculpted(page: &mut Page) -> Result<(), Failure> {
    let mut s = Sculptor::new(&SphereGeometry::new(1.0, 96, 64))?;
    s.detail = Some(0.035);
    let on = |s: &Sculptor, x: f32, z: f32| {
        let hit = s
            .surface()
            .cast(Vector3::new(x, -5.0, z), Vector3::new(0.0, 1.0, 0.0));
        hit.map(|h| h.at).ok_or("the brush missed")
    };
    // A nose, two eyes, a mouth and ears.
    let mut stroke = |tool, radius, strength, invert, way: &[[f32; 2]]| -> Result<(), Failure> {
        s.tool = tool;
        s.invert = invert;
        s.brush = Brush::new(radius)
            .strength(strength)
            .mirror(true, false, false);
        s.start(on(&s, way[0][0], way[0][1])?);
        for w in &way[1..] {
            s.move_to(on(&s, w[0], w[1])?);
        }
        s.end();
        Ok(())
    };
    stroke(Tool::Grab, 0.45, 1.0, false, &[[0.0, 0.0], [0.0, -0.06]])?;
    for _ in 0..3 {
        stroke(Tool::Draw, 0.25, 0.9, false, &[[0.0, -0.02], [0.0, 0.05]])?;
    }
    for _ in 0..3 {
        stroke(Tool::Draw, 0.26, 0.9, true, &[[0.36, 0.28], [0.4, 0.28]])?;
    }
    let smile = [[0.0, -0.5], [0.15, -0.48], [0.3, -0.42], [0.42, -0.32]];
    for _ in 0..2 {
        stroke(Tool::Crease, 0.16, 1.0, false, &smile)?;
    }
    let mut mesh = s.geometry();
    let mut paint = ColorPainter::new(&mesh)?;
    let all = Brush::new(9.0).strength(1.0);
    paint.paint(&all, Vector3::ZERO, Color::from_hex(0xe9c9a4));
    for (x, z, r, color) in [
        (0.0, 0.0, 0.3, RED),
        (0.38, 0.28, 0.15, INK),
        (0.55, -0.15, 0.3, 0xd98d7a),
    ] {
        let brush = Brush::new(r).strength(0.9).mirror(true, false, false);
        paint.paint(&brush, on(&s, x, z)?, Color::from_hex(color));
    }
    paint.apply(&mut mesh);
    let triangles = mesh.triangle_count();
    let look = StandardMaterial::new(Color::WHITE).with_roughness(0.6);
    let mut scene = lit();
    scene.add(Object3D::mesh(Mesh::new(mesh, look.into())));
    let mut camera = eye([0.0, 0.0, 0.0], 4.2);
    camera.position = Vector3::new(1.2, -4.5, 0.8);
    camera.target = Vector3::new(0.0, 0.0, 0.12);
    page.scene([2, 0], &mut scene, &camera);
    let below = format!("Brushes on a ball, which has {triangles} triangles by now");
    page.title([2, 0], "Sculpted and painted", &below);
    Ok(())
}

/// A slice through a fire and one through an explosion.
fn burning(page: &mut Page) {
    let cell = [3, 0];
    page.blank(cell);
    let (lo, hi) = (Vector3::new(-1.0, 0.0, -1.0), Vector3::new(1.0, 2.5, 1.0));
    let make = |options, feed: Feed, seconds: f32, fed: f32, size: f32| {
        let mut f = Fire::new(lo, hi, 0.04, options);
        let step = 1.0 / 30.0;
        let mut t = 0.0;
        while t < seconds {
            if t < fed {
                // Never quite in one place, as no fire is.
                let at = Vector3::new(0.1 * (t * 11.0).sin(), size, 0.1 * (t * 7.0).cos());
                f.feed(&|p| (p - at).length() - size, &feed, step);
            }
            f.step(step);
            t += step;
        }
        f
    };
    let calm = FireOptions {
        swirl: 0.9,
        cooling: 2600.0,
        ..FireOptions::default()
    };
    let flame = make(calm, Feed::flame(2.5), 2.2, 9.0, 0.2);
    let blast = make(FireOptions::explosion(), Feed::flame(5.0), 0.55, 0.1, 0.2);
    for (x, f) in [(0, &flame), (280, &blast)] {
        let (soot, heat) = (f.soot(), f.temperature());
        let mut px = Vec::new();
        for y in 0..345 {
            for i in 0..280 {
                let u = (i as f32 + 0.5) / 280.0;
                let v = 1.0 - (y as f32 + 0.5) / 345.0;
                // Seen through: each layer glows and hides what is behind it.
                let (mut light, mut clear) = ([0.0f32; 3], 1.0f32);
                for k in 0..40 {
                    // By shares of the grid.
                    let p = Vector3::new(u, v * 0.96, 1.0 - (k as f32 + 0.5) / 40.0);
                    let (s, t) = (soot.sample(p).max(0.0), heat.sample(p));
                    let hot = ((t - 650.0) / 1000.0).clamp(0.0, 1.0);
                    let glow = [1.0, 0.5 * hot, 0.16 * hot * hot];
                    for c in 0..3 {
                        light[c] += clear * (glow[c] * hot * hot * 0.5 + 0.02 * s);
                    }
                    clear *= (-s * 0.35).exp();
                }
                let back = [0.07, 0.08, 0.11];
                let c = [0, 1, 2].map(|c| {
                    let v = light[c] + back[c] * clear;
                    (255.0 * (1.0 - (-v * 1.6).exp())) as u8
                });
                px.extend([c[0], c[1], c[2], 255]);
            }
        }
        page.paper
            .put_image_data(3 * CELL[0] as i32 + x, 75, 280, 345, &px);
    }
    page.title(cell, "Fuel that burns", "A flame, and much fuel at once");
}

/// A spring along a helix, a rib and raised letters.
fn lettered(page: &mut Page) -> Result<(), Failure> {
    let none = Params::new();
    let mut h = History::new(5e-3);
    let plate = rect([0.0, 0.0], [60.0, 30.0]);
    let s = h.add("plate", Feature::sketch(plate, Frame::XY));
    h.add("plate", Feature::extrude(s, 4.0));
    let wall = rect([0.0, 26.0], [60.0, 30.0]);
    let s = h.add("wall", Feature::sketch(wall, Frame::XY));
    h.add("wall", Feature::extrude(s, 26.0));
    // A line from the plate to the wall, thickened.
    for x in [8.0, 52.0] {
        let mut s = Sketch::new();
        let (a, b) = (s.point([8.0, 4.0]), s.point([26.0, 22.0]));
        s.line(a, b);
        let on = Frame {
            origin: [x, 0.0, 0.0],
            x: [0.0, 1.0, 0.0],
            y: [0.0, 0.0, 1.0],
        };
        let s = h.add("line", Feature::sketch(s, on));
        let mut rib = Feature::rib(s, 3.0);
        if let Feature::Rib { flipped, .. } = &mut rib {
            *flipped = true;
        }
        h.add("rib", rib);
    }
    let mut s = Sketch::new();
    s.text("M8", &Lettering::new(15.0, [20.0, 7.0]));
    let s = h.add("text", Feature::sketch(s, Frame::XY.offset(4.0)));
    h.add("text", Feature::extrude(s, 1.5));
    let part = h.rebuild(&none)?.body.clone();

    let mut h = History::new(1e-2);
    let mut wire = Sketch::new();
    let middle = wire.point([0.0, 0.0]);
    wire.circle(middle, 1.3);
    let s = h.add("wire", Feature::sketch(wire, Frame::XY));
    let along = Along::helix([0.0; 3], [0.0, 0.0, 1.0], 7.0, 4.5, 6.0);
    h.add("spring", Feature::along(s, along));
    let spring = h.rebuild(&none)?.body.clone();
    let mut scene = lit();
    add(&mut scene, &part, [-42.0, -14.0, -12.0], STEEL);
    add(&mut scene, &spring, [34.0, 0.0, -12.0], BRASS);
    page.scene([0, 1], &mut scene, &eye([0.0; 3], 130.0));
    page.title(
        [0, 1],
        "Ribs, letters and a helix",
        "All solids with exact faces",
    );
    Ok(())
}

/// One pin, and a table of its sizes.
fn sizes(page: &mut Page) -> Result<(), Failure> {
    let mut pin = History::new(5e-3);
    let mut round = |name: &str, d: &str, l: &str| {
        let mut s = Sketch::new();
        let c = s.point([0.0, 0.0]);
        let rim = s.circle(c, 5.0);
        s.radius(rim, d);
        let s = pin.add(&format!("{name} outline"), Feature::sketch(s, Frame::XY));
        pin.add(name, Feature::extrude(s, l));
    };
    round("shank", "d / 2", "l");
    round("head", "0.8 * d", "0.5 * d");
    round("collar", "0.65 * d", "0.75 * d");
    let csv = "size, d, l, collar\nA, 5, 30, no\nB, 8, 22, yes\nC, 8, 34, no\nD, 12, 28, yes\n";
    let table = Configurations::from_csv(csv, &pin)?;
    let mut scene = lit();
    let mut x = -33.0;
    for (i, (_, part)) in table.build(&pin, &Params::new()).into_iter().enumerate() {
        let color = [STEEL, BRASS, TEAL, RED][i];
        add(&mut scene, &part?.body, [x, 0.0, -14.0], color);
        x += 21.0;
    }
    page.scene([1, 1], &mut scene, &eye([0.0; 3], 120.0));
    page.title(
        [1, 1],
        "One part, four sizes",
        "From a table of comma-separated values",
    );
    Ok(())
}

/// A frame of square tube with its cut list.
fn framed(page: &mut Page) -> Result<(), Failure> {
    let tube = Stock::named("SHS 40x3").ok_or("no such tube")?;
    let mut f = FrameDesign::new(Corner::Mitre);
    let (w, d, h) = (700.0, 400.0, 450.0);
    let at = |i: usize, z: f64| {
        [
            if i == 1 || i == 2 { w } else { 0.0 },
            if i > 1 { d } else { 0.0 },
            z,
        ]
    };
    for i in 0..4 {
        f.bar("top", at(i, h), at((i + 1) % 4, h), tube.clone());
    }
    for i in 0..4 {
        f.bar("leg", at(i, h), at(i, 0.0), tube.clone());
    }
    f.bar("across", [w / 2.0, 0.0, h], [w / 2.0, d, h], tube.clone());
    f.bar("low", [0.0, 0.0, 120.0], [0.0, d, 120.0], tube.clone());
    f.bar("low", [w, 0.0, 120.0], [w, d, 120.0], tube);
    let made = f.build(0.05)?;
    let mut scene = lit();
    for b in &made.bars {
        add(
            &mut scene,
            &b.body,
            [-w / 2.0, -d / 2.0, -h / 2.0 - 30.0],
            TEAL,
        );
    }
    let cell = [2, 1];
    page.scene(cell, &mut scene, &eye([-130.0, 0.0, 60.0], 1800.0));
    page.title(
        cell,
        "A frame of stock tube",
        "Cut to fit, with what to saw:",
    );
    for (i, l) in made.cut_list(0.1).iter().enumerate() {
        let cuts = l.cuts.map(|c| format!("{:.0}°", c.to_degrees()));
        let text = format!(
            "{} × {}  {:.0} mm  {} {}",
            l.count, l.stock, l.length, cuts[0], cuts[1]
        );
        page.words(cell, [16.0, 62.0 + 17.0 * i as f64], &text, INK);
    }
    Ok(())
}

/// A cup, and the two halves that make it.
fn moulded(page: &mut Page) -> Result<(), Failure> {
    let up = [0.0, 0.0, 1.0];
    let outer = Body::frustum([0.0; 3], up, 12.0, 10.0, 18.0);
    let inner = Body::frustum([0.0, 0.0, -1.0], up, 10.6, 8.6, 17.5);
    let cup = outer
        .boolean(&inner, BooleanOp::Difference, 1e-2)
        .map_err(|e| format!("{e:?}"))?;
    let options = MouldOptions {
        shrink: 0.005,
        ..MouldOptions::new(up, 7.0)
    };
    let m = mould(&cup, &options, 1e-2)?;
    // The upper half cut open, to look in.
    let away = Matrix4::translation(Vector3::new(0.0, -15.0, 0.0));
    let knife = Body::cuboid([60.0, 30.0, 60.0])
        .transform(&away)
        .ok_or("not moved")?;
    let half = m
        .cavity
        .boolean(&knife, BooleanOp::Difference, 1e-2)
        .map_err(|e| format!("{e:?}"))?;
    let mut scene = lit();
    add(&mut scene, &m.core, [0.0, 0.0, -24.0], STEEL);
    add(&mut scene, &m.part, [0.0, 0.0, -2.0], BRASS);
    add(&mut scene, &half, [0.0, 0.0, 14.0], TEAL);
    page.scene([3, 1], &mut scene, &eye([0.0, 0.0, 10.0], 175.0));
    page.title([3, 1], "A mould", "Core, cup and cavity, the last cut open");
    Ok(())
}

/// Roughing and finishing paths on a part with a dome and a pocket.
fn milled(page: &mut Page) -> Result<(), Failure> {
    let mut h = History::new(5e-3);
    let s = h.add(
        "block",
        Feature::sketch(rect([0.0, 0.0], [70.0, 44.0]), Frame::XY),
    );
    h.add("block", Feature::extrude(s, 10.0));
    let ball = Body::sphere([24.0, 22.0, 4.0], 15.0);
    let body = Box::new(ball);
    h.add(
        "dome",
        Feature::Solid {
            body,
            combine: Combine::Add,
        },
    );
    let under = rect([-5.0, -5.0], [75.0, 49.0]);
    let s = h.add("flat", Feature::sketch(under, Frame::XY));
    h.add("flat", Feature::cut(s, -20.0, 0.0));
    let s = h.add(
        "pocket",
        Feature::sketch(rect([46.0, 8.0], [64.0, 36.0]), Frame::XY),
    );
    h.add("pocket", Feature::cut(s, 4.0, 11.0));
    let part = h.rebuild(&Params::new())?.body.clone();
    let mill = Milling::new(&part, &Frame::XY, 0.02)?;
    let rough = Roughing {
        left: 0.4,
        ..Roughing::new(4.0, 3.5)
    };
    let first = mill.rough(&Cutter::flat(8.0), &rough)?;
    let last = mill.parallel(&Cutter::ball(6.0), 1.6, 0.0)?;
    let all: Vec<_> = first.iter().chain(&last).cloned().collect();
    std::fs::write(
        "out/studio_tour.gcode",
        write_gcode(&all, &GcodeOptions::default()),
    )?;
    let mut scene = lit();
    add(&mut scene, &part, [-35.0, -22.0, -8.0], STEEL);
    for (paths, color) in [(&first, BLUE), (&last, RED)] {
        let lines = paths.iter().flat_map(|p| p.points.windows(2));
        // The finishing path over one half only, so that both are seen.
        let lines = lines.filter(|w| color == BLUE || w[0][1] > 22.0);
        let mut o = wires(lines.map(|w| [w[0], w[1]]).collect(), color);
        o.position = Vector3::new(-35.0, -22.0, -8.0);
        scene.add(o);
    }
    page.scene([0, 2], &mut scene, &eye([0.0, 0.0, 0.0], 128.0));
    let long: f64 = (all.iter().flat_map(|p| p.points.windows(2)))
        .map(|w| {
            (0..3)
                .map(|k| (w[0][k] - w[1][k]).powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .sum();
    let below = format!(
        "Roughing in levels, then a ball to and fro: {:.1} m",
        long / 1000.0
    );
    page.title([0, 2], "Milling paths", &below);
    Ok(())
}

/// Brackets, rings and discs laid on a sheet.
fn nested(page: &mut Page) -> Result<(), Failure> {
    let ring = |r: f64| -> Vec<[f64; 2]> {
        (0..40)
            .map(|i| f64::from(i) / 40.0 * TAU)
            .map(|a| [r * a.cos(), r * a.sin()])
            .collect()
    };
    let region = |outer, holes| PlanarRegion { outer, holes };
    let bracket = vec![
        [0.0, 0.0],
        [90.0, 0.0],
        [90.0, 25.0],
        [25.0, 25.0],
        [25.0, 70.0],
        [0.0, 70.0],
    ];
    let wedge = vec![[0.0, 0.0], [60.0, 0.0], [20.0, 45.0]];
    let parts = [
        NestPart::new(region(bracket, vec![]), 8),
        NestPart::new(region(ring(38.0), vec![ring(25.0)]), 4),
        NestPart::new(region(ring(11.0), vec![]), 16),
        NestPart::new(region(wedge, vec![]), 10),
    ];
    let sheet = Nesting {
        size: [420.0, 260.0],
        gap: 4.0,
        margin: 6.0,
        tolerance: 0.05,
    };
    let done = nest(&parts, &sheet)?;
    let cell = [1, 2];
    page.blank(cell);
    let at = |p: [f64; 2]| [20.0 + p[0] * 1.235, 400.0 - p[1] * 1.235];
    let [w, h] = sheet.size;
    page.fill(
        cell,
        &[[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]].map(at),
        0xe3e8ed,
    );
    // The large ones first, and small ones in their holes after.
    for l in done.laid.iter().filter(|l| l.sheet == 0) {
        let o = l.outline(&parts[l.part]);
        let color = [STEEL, TEAL, BRASS, RED][l.part];
        page.fill(
            cell,
            &o.outer.iter().map(|p| at(*p)).collect::<Vec<_>>(),
            color,
        );
        for h in &o.holes {
            page.fill(
                cell,
                &h.iter().map(|p| at(*p)).collect::<Vec<_>>(),
                0xe3e8ed,
            );
        }
    }
    let on = done.laid.iter().filter(|l| l.sheet == 0).count();
    let below = format!(
        "{on} parts on the first sheet, {:.0} % of it used",
        100.0 * done.used[0]
    );
    page.title(cell, "Nested", &below);
    Ok(())
}

/// A tray with mitred corners, a bead and its flat sheet.
fn folded(page: &mut Page) -> Result<(), Failure> {
    let none = Params::new();
    let mut h = History::new(2e-3);
    let s = h.add(
        "plate",
        Feature::sketch(rect([0.0, 0.0], [60.0, 40.0]), Frame::XY),
    );
    h.add("plate", Feature::extrude(s, 1.5));
    let part = h.rebuild(&none)?;
    // The top edges all round.
    let mut edges: Vec<EdgeRef> = Vec::new();
    for (i, e) in part.body.edges().iter().enumerate() {
        let mut p = e.vertices.iter().map(|v| part.body.vertices()[*v]);
        if p.all(|p| (p[2] - 1.5).abs() < 1e-6) {
            edges.extend(part.edge_ref(i));
        }
    }
    let wall = Flange::new(edges, 14.0, 2.0).corners(Corners::Meet { gap: 0.4.into() });
    h.add("walls", Feature::Flange(wall));
    let bead = rect([15.0, 15.0], [45.0, 25.0]);
    let s = h.add("bead", Feature::sketch(bead, Frame::XY.offset(1.5)));
    h.add("bead", Feature::form(s, 3.0, 0.5));
    let part = h.rebuild(&none)?.clone();
    let mut scene = lit();
    add(&mut scene, &part.body, [-30.0, -20.0, -6.0], STEEL);
    page.scene([2, 2], &mut scene, &eye([0.0; 3], 130.0));
    // Any flat face under the walls will do to lay it from.
    let face = (0..part.body.faces().len()).find_map(|f| unfold(&part.body, f, 0.4, 2e-3).ok());
    let below = match face.map(|f| f.size()) {
        Some([w, h]) => format!("Mitred walls and a bead, from {w:.1} × {h:.1} mm of sheet"),
        None => "Mitred walls and a bead".into(),
    };
    page.title([2, 2], "Folded", &below);
    Ok(())
}

/// Two branches of one part, and both in one.
fn merged(page: &mut Page) -> Result<(), Failure> {
    let mut h = History::new(5e-3);
    let s = h.add(
        "outline",
        Feature::sketch(rect([-12.0, -9.0], [12.0, 9.0]), Frame::XY),
    );
    h.add("block", Feature::extrude(s, "height"));
    let mut params = Params::new();
    params.set("height", 5.0)?;
    let mut all = Versions::new(&h, &params, "Ann", "a block")?;
    let first = all.head("main").ok_or("no branch")?;
    all.branch("peg", first)?;
    let (h, mut params) = all.open(first)?;
    params.set("height", 10.0)?;
    let higher = all.save("main", first, &h, &params, "Ann", "higher")?;
    let (mut h, params) = all.open(first)?;
    let mut s = Sketch::new();
    let c = s.point([0.0, 0.0]);
    s.circle(c, 5.0);
    let s = h.add("round", Feature::sketch(s, Frame::XY));
    h.add("peg", Feature::extrude(s, "height + 9"));
    let pegged = all.save("peg", first, &h, &params, "Ben", "with a peg")?;
    let merge = all.merge("main", pegged)?;
    let both = all.save_merge("main", &merge, "Ann", "both")?;
    let mut scene = lit();
    let places = [
        (first, [-36.0, 0.0, -6.0], STEEL),
        (higher, [2.0, 20.0, -6.0], BLUE),
        (pegged, [-4.0, -22.0, -6.0], BRASS),
        (both, [36.0, 0.0, -6.0], TEAL),
    ];
    for (version, at, color) in places {
        let (mut h, mut params) = all.open(version)?;
        params.update(0.0)?;
        add(&mut scene, &h.rebuild(&params)?.body, at, color);
    }
    let flow = [(0, 1), (0, 2), (1, 3), (2, 3)].map(|(a, b)| [places[a].1, places[b].1]);
    scene.add(wires(flow.to_vec(), INK));
    page.scene([3, 2], &mut scene, &eye([0.0; 3], 150.0));
    page.title(
        [3, 2],
        "Two versions merged",
        "One made it higher, the other put a peg on",
    );
    Ok(())
}

fn rect(a: [f64; 2], b: [f64; 2]) -> Sketch {
    let mut s = Sketch::new();
    s.polygon(&[a, [b[0], a[1]], b, [a[0], b[1]]]);
    s
}

// Scenes, in which z is up.

fn vector(p: V3) -> Vector3 {
    let [x, y, z] = p.map(|c| c as f32);
    Vector3::new(x, y, z)
}

fn paint(hex: u32) -> Material {
    let mut m = StandardMaterial::new(Color::from_hex(hex)).with_roughness(0.45);
    m.side = 2;
    // A little back, so that lines on it are whole.
    m.polygon_offset = Some(threers::materials::PolygonOffset {
        factor: 1.0,
        units: 1.0,
    });
    m.into()
}

fn lit() -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0xeef1f4);
    scene.add_light(AmbientLight::new(Color::WHITE, 0.75));
    for (at, power) in [([-1.0, -2.0, 3.0], 2.0), ([3.0, 0.5, 1.0], 0.8)] {
        let mut light = Object3D::light(DirectionalLight::new(Color::WHITE, power));
        light.position = vector(at);
        scene.add(light);
    }
    scene
}

/// Looks at a point from the front, the right and above.
fn eye(at: V3, away: f32) -> PerspectiveCamera {
    let aspect = CELL[0] as f32 / CELL[1] as f32;
    let mut c = PerspectiveCamera::new(35.0, aspect, 0.1, 5000.0);
    let way = Vector3::new(0.45, -1.0, 0.85);
    c.up = Vector3::new(0.0, 0.0, 1.0);
    c.target = vector(at);
    c.position = c.target + way * (away / way.length());
    c
}

/// A body and its edges: those between two faces, not a face's own seam.
fn add(scene: &mut Scene, body: &Body, at: V3, color: u32) {
    let (mesh, _) = body.tessellate_shaded(0.03, FRAC_PI_6);
    let mut mesh = Object3D::mesh(Mesh::new(mesh, paint(color)));
    mesh.position = vector(at);
    let mut lines = Vec::new();
    for (i, e) in body.edges().iter().enumerate() {
        let uses = body.faces().iter().flat_map(|f| {
            let n = f.edges.iter().filter(|&&k| k == i).count();
            (n > 0).then_some(n)
        });
        if uses.max() == Some(1) {
            let p = |v: usize| body.vertices()[v];
            lines.extend(e.vertices.windows(2).map(|w| [p(w[0]), p(w[1])]));
        }
    }
    let mut edges = wires(lines, INK);
    edges.position = vector(at);
    scene.add(mesh);
    scene.add(edges);
}

fn wires(lines: Vec<[V3; 2]>, color: u32) -> Object3D {
    let p = lines
        .iter()
        .flatten()
        .flatten()
        .map(|c| *c as f32)
        .collect();
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(p, 3));
    let ink = LineBasicMaterial::new(Color::from_hex(color));
    Object3D::line_segments(LineSegments::new(g, Material::Line(ink)))
}

// The picture.

struct Page {
    paper: Overlay,
    renderer: HeadlessRenderer,
}

impl Page {
    fn new() -> Result<Page, Failure> {
        let renderer = HeadlessRenderer::builder()
            .size(CELL[0], CELL[1])
            .supersample(2)
            .build()?;
        let [w, h] = [0, 1].map(|k| CELL[k] * CELLS[k]);
        let mut paper = Overlay::new(w, h);
        paper.no_stroke();
        Ok(Page { paper, renderer })
    }

    fn at(&self, cell: [u32; 2], p: [f64; 2]) -> [f32; 2] {
        [0, 1].map(|k| (cell[k] * CELL[k]) as f32 + p[k] as f32)
    }

    fn blank(&mut self, cell: [u32; 2]) {
        let [x, y] = self.at(cell, [0.0; 2]);
        self.paper.no_stroke();
        self.paper.fill(Color::from_hex(0xfafbfc));
        self.paper.rect(x, y, CELL[0] as f32, CELL[1] as f32);
    }

    fn scene(&mut self, cell: [u32; 2], scene: &mut Scene, camera: &PerspectiveCamera) {
        let px = self.renderer.render_to_rgba_resolved(scene, camera);
        let [x, y] = self.at(cell, [0.0; 2]);
        self.paper
            .put_image_data(x as i32, y as i32, CELL[0], CELL[1], &px);
    }

    fn title(&mut self, cell: [u32; 2], title: &str, below: &str) {
        let [x, y] = self.at(cell, [16.0, 14.0]);
        self.paper.no_stroke();
        self.paper.fill(Color::from_hex(INK));
        self.paper.text_size(20.0);
        self.paper.text(x, y, title);
        self.words(cell, [16.0, 39.0], below, 0x5a6672);
    }

    fn words(&mut self, cell: [u32; 2], p: [f64; 2], text: &str, color: u32) {
        let [x, y] = self.at(cell, p);
        self.paper.no_stroke();
        self.paper.fill(Color::from_hex(color));
        self.paper.text_size(13.0);
        self.paper.text(x, y, text);
    }

    fn fill(&mut self, cell: [u32; 2], p: &[[f64; 2]], color: u32) {
        let on = p.iter().map(|p| self.at(cell, *p));
        let p: Vec<Vector2> = on.map(|[x, y]| Vector2::new(x, y)).collect();
        self.paper.no_stroke();
        self.paper.fill(Color::from_hex(color));
        self.paper.polygon(&p);
    }
}
