//! What `threers::cad` and its neighbours do, in one program and one picture.
//!
//! A cam that moves a lever is drawn, made, put together and put on paper:
//! a sketch held by constraints, a part with holes repeated and mirrored that
//! follows its parameters, a section and a measurement, keyframes, an
//! assembly with another in it, and a drawing with a detail and tolerances.
//! Then shapes that are not planes and cylinders: pipes blended and sewn into
//! a solid, sheets trimmed where they cross, a mesh made of quads, a pattern
//! laid flat, and a Rhino file. Last a screw in its thread, parts that clash, a
//! freeform sheet thickened and looked over, and a bracket bent of sheet metal.
//!
//! ```bash
//! cargo run --release --example cad_tour --features ui,step,three-dm
//! ```
//!
//! Writes `out/cad_tour.png`, and beside it the drawing (`cad_tour.pdf`,
//! `.dxf`), the plate (`.step`), its history (`_plate.json`), the pattern
//! (`_pattern.dxf`) and the flat sheet (`_sheet.dxf`).

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI, TAU};
use threers::brep::{enclose, sew, Body, SewOptions, Surface};
use threers::cad::{
    clashes, inspect, mass, thicken, unfold, zebra, Assembly, Bent, Characteristic, Check, Combine,
    Condition, Constraint, Dimension, DimensionStyle, Drawing, EdgeRef, FaceRef, Feature, Flange,
    Frame, History, Hole, Layout, LineKind, Look, Mate, MateId, MateKind, Measure, MeasureTool,
    Note, Part, Place, PointId, Pose, Row, SectionView, Sheet, SheetTable, Shown, Sketch,
    SketchCurve, SnapOptions, SnapSet, Thread, Tolerance, Travel,
};
use threers::cameras::Camera;
use threers::exporters::{write_dxf, DxfUnits};
use threers::flatten::FlattenOptions;
use threers::geometries::subdivision::Cage;
use threers::geometries::{quad_remesh, QuadRemeshOptions};
use threers::loaders::rhino::RhinoFile;
use threers::nurbs::construct::{cylinder, interpolate, plane};
use threers::nurbs::{
    blend, joint, loft, network, uniform_clamped_knots, BlendOptions, NurbsCurve, NurbsSurface,
    Side, V3,
};
use threers::overlay::Overlay;
use threers::params::editor::{KeyEditor, Mods};
use threers::params::{Ease, Keys};
use threers::prelude::*;
use threers::ui::{OverlayPainter, Ui};
use threers::Params;

/// One picture of those the sheet is divided into, and how many there are.
const CELL: [u32; 2] = [560, 420];
const CELLS: [u32; 2] = [4, 5];
const FINE: f64 = 0.02;
const STEEL: u32 = 0x9fb2c6;
const BRASS: u32 = 0xd9a441;
const RED: u32 = 0xc8553d;
const TEAL: u32 = 0x4f9d95;
const INK: u32 = 0x26303a;

type Failure = Box<dyn std::error::Error>;

fn main() -> Result<(), Failure> {
    std::fs::create_dir_all("out")?;
    let mut page = Page::new()?;

    // What there is to set, and what follows from it.
    let mut params = Params::new();
    params.set("width", 150.0)?;
    params.set("holes", 3.0)?;
    params.set("reach", 45.0)?;
    params.set_expr("depth", "0.6 * width")?;
    params.set_expr("pitch", "(width - 24) / (holes - 1)")?;
    let slow = Ease::Bezier(0.6, 0.0, 0.2, 1.0);
    params.set_keys(
        "cam",
        Keys::new()
            .eased(0.0, 0.0, slow)
            .eased(1.0, PI, slow)
            .key(2.0, TAU),
    )?;
    params.update(0.0)?;

    sketched(&mut page, &params)?;
    let plate = plate_history(&params)?;
    let plate = saved_and_changed(&mut page, plate, &mut params)?;
    sectioned(&mut page, &plate)?;
    keyed(&mut page, &params);
    let mut machine = Machine::new(plate.clone(), &params)?;
    for (cell, time) in [([0, 1], 0.0), ([1, 1], 1.0)] {
        machine.shown_at(&mut page, cell, time, &mut params)?;
    }
    drawn(&mut page, &plate, &machine.whole)?;

    let pipe = piped(&mut page)?;
    let pebble = trimmed(&mut page)?;
    quads(&mut page, &pebble)?;
    laid_flat(&mut page, &pipe)?;
    from_rhino(&mut page)?;

    screwed(&mut page)?;
    looked_over(&mut page)?;
    bent(&mut page)?;

    let [w, h] = [0, 1].map(|k| CELL[k] * CELLS[k]);
    std::fs::write(
        "out/cad_tour.png",
        threers::encode_png(w, h, page.paper.pixels()),
    )?;
    println!("wrote out/cad_tour.png");
    Ok(())
}

// Parts.

/// The lever's outline: two round ends and the lines that touch both, drawn
/// roughly and then solved.
fn lever_sketch() -> (Sketch, [PointId; 2]) {
    let mut s = Sketch::new();
    let [near, far] = [[2.0, -3.0], [38.0, 6.0]].map(|p| s.point(p));
    let [a, b] = [[0.0, -12.0], [40.0, -4.0]].map(|p| s.point(p));
    let [c, d] = [[37.0, 14.0], [4.0, 5.0]].map(|p| s.point(p));
    let below = s.line(a, b);
    let above = s.line(c, d);
    let tip = s.arc(far, b, c);
    let heel = s.arc(near, d, a);
    s.fix(near, [0.0, 0.0]);
    s.constrain(Constraint::Level(near, far));
    s.distance(near, far, "reach");
    s.radius(heel, 9.0);
    s.radius(tip, 7.0);
    for (line, arc) in [(below, tip), (below, heel), (above, tip), (above, heel)] {
        s.tangent(line, arc);
    }
    (s, [near, far])
}

/// A disc about a point.
fn disc(at: [f64; 2], radius: f64) -> Sketch {
    let mut s = Sketch::new();
    let c = s.point(at);
    s.circle(c, radius);
    s
}

fn plate_history(params: &Params) -> Result<History, Failure> {
    let mut s = Sketch::new();
    // Drawn by eye; the constraints put it right.
    let (p, lines) = s.polygon(&[[-70.0, -40.0], [72.0, -42.0], [70.0, 44.0], [-74.0, 41.0]]);
    let [low, high] = [[0.0, -10.0], [0.0, 10.0]].map(|p| {
        let q = s.point(p);
        s.fix(q, p);
        q
    });
    let middle = s.line(low, high);
    s.set_construction(middle, true);
    s.symmetric(p[0], p[1], middle);
    s.symmetric(p[3], p[2], middle);
    s.length(lines[0], "width");
    s.equal(lines[0], lines[2]);
    s.length(lines[1], "depth");
    // The fixed point is 10 below the middle.
    s.constrain(Constraint::DistanceY(p[0], low, "depth / 2 - 10".into()));

    let mut h = History::new(1e-3);
    let outline = h.add("outline", Feature::sketch(s, Frame::XY));
    h.add("plate", Feature::extrude(outline, 8.0));
    for (name, at) in [("cam pin", CAM), ("lever pin", LEVER)] {
        let on = Feature::sketch(disc(at, 5.0), Frame::XY.offset(8.0));
        let on = h.add(name, on);
        h.add(name, Feature::extrude(on, 16.0));
    }
    // One hole, repeated along the plate, and that mirrored.
    let mut s = Sketch::new();
    let o = s.point([0.0, 0.0]);
    s.fix(o, [0.0, 0.0]);
    let spot = s.point([-60.0, -30.0]);
    s.constrain(Constraint::DistanceX(spot, o, "width / 2 - 12".into()));
    s.constrain(Constraint::DistanceY(spot, o, "depth / 2 - 10".into()));
    let sketch = h.add("spot", Feature::sketch(s, Frame::XY.offset(8.0)));
    let hole = Feature::Hole {
        sketch,
        points: vec![spot],
        hole: Hole::through(6.0).countersink(11.0, "tau / 4"),
    };
    let hole = h.add("hole", hole);
    let row = Layout::Grid(vec![Row::new([1.0, 0.0, 0.0], "pitch", "holes")]);
    let row = h.add("row", Feature::pattern(vec![hole], row));
    h.add("mirror", Feature::mirror(vec![hole, row], Frame::XZ));

    let part = h.rebuild(params)?;
    let corners: Vec<EdgeRef> = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
        .iter()
        .map(|c| {
            let upright = |a: V3, b: V3| {
                a[..2] == b[..2] && a[0] * c[0] > 70.0 && a[1] * c[1] > 40.0 && a[2] != b[2]
            };
            edge(part, upright)
        })
        .collect::<Result<_, _>>()?;
    h.add("corners", Feature::fillet(corners, 8.0));
    h.rebuild(params)?;
    Ok(h)
}

/// Where the pins are on the plate.
const CAM: [f64; 2] = [-30.0, -4.0];
const LEVER: [f64; 2] = [26.0, -14.0];

/// The edge whose ends pass, by a name that lasts.
fn edge(p: &Part, is: impl Fn(V3, V3) -> bool) -> Result<EdgeRef, Failure> {
    let at = |v: usize| p.body.vertices()[v];
    let ends = |v: &[usize]| is(at(v[0]), at(v[v.len() - 1]));
    let mut all = p.body.edges().iter();
    let found = all.position(|e| ends(&e.vertices));
    let found = found.and_then(|e| p.edge_ref(e));
    Ok(found.ok_or("there is no such edge")?)
}

/// A whole circle about a point.
fn rim(p: &Part, about: [f64; 2], radius: f64, z: f64) -> Result<EdgeRef, Failure> {
    let all = p.body.edges().iter();
    let mut round = all.enumerate().filter(|(_, e)| e.closed);
    let found = round.find(|(_, e)| {
        e.vertices.iter().all(|&v| {
            let q = p.body.vertices()[v];
            let r = (q[0] - about[0]).hypot(q[1] - about[1]);
            (r - radius).abs() < 0.01 && (q[2] - z).abs() < 0.01
        })
    });
    let found = found.and_then(|(e, _)| p.edge_ref(e));
    Ok(found.ok_or("there is no such circle")?)
}

/// The face whose frame passes.
fn face(p: &Part, is: impl Fn(&Frame, &Surface) -> bool) -> Result<FaceRef, Failure> {
    let found = (0..p.body.faces().len()).find(|&f| {
        let surface = &p.body.surfaces()[p.body.faces()[f].surface];
        p.face_frame(f).is_ok_and(|at| is(&at, surface))
    });
    let found = found.and_then(|f| p.face_ref(f));
    Ok(found.ok_or("there is no such face")?)
}

// Pictures of parts.

fn sketched(page: &mut Page, params: &Params) -> Result<(), Failure> {
    let (mut sketch, [_, far]) = lever_sketch();
    let at = |p: [f64; 2]| [95.0 + p[0] * 8.0, 250.0 - p[1] * 8.0];
    page.blank([0, 0]);
    page.sketch([0, 0], &sketch, at, 0xd0a090, 1.5);
    let found = sketch.solve(params)?;
    page.sketch([0, 0], &sketch, at, INK, 3.0);
    let end = at(sketch.position(far));
    page.line([0, 0], &[[95.0, 350.0], [end[0], 350.0]], TEAL, 1.5);
    for x in [95.0, end[0]] {
        page.line([0, 0], &[[x, 250.0], [x, 358.0]], TEAL, 1.0);
    }
    let reach = params.number("reach").unwrap_or(0.0);
    let middle = 0.5 * (95.0 + end[0]);
    page.words([0, 0], [middle, 336.0], &format!("reach = {reach}"), TEAL);
    let said = format!(
        "Drawn roughly, then solved: {} ways left to move",
        found.freedom
    );
    println!("sketch: {said}");
    page.title([0, 0], "Sketch held by constraints", &said);
    Ok(())
}

/// Saves the part and reads it back, then makes it again larger: the plate
/// that the rest is about is the smaller one.
fn saved_and_changed(
    page: &mut Page,
    history: History,
    params: &mut Params,
) -> Result<Part, Failure> {
    std::fs::write("out/cad_tour_plate.json", history.to_json())?;
    let src = std::fs::read_to_string("out/cad_tour_plate.json")?;
    let mut history = History::from_json(&src)?;
    let small = history.rebuild(params)?.clone();
    params.set("width", 210.0)?;
    params.set("holes", 5.0)?;
    params.update(0.0)?;
    let large = history.rebuild(params)?.clone();
    params.set("width", 150.0)?;
    params.set("holes", 3.0)?;
    params.update(0.0)?;

    let (step, written) = threers::step::export(&small.body, "plate", 1e-3);
    std::fs::write("out/cad_tour.step", &step)?;
    let (back, _) = threers::step::import(&step, 1e-3)?;
    let volume = |b: &Body| mass(b, FINE).map_or(f64::NAN, |m| m.volume);
    println!(
        "plate: {} features, {:.0} mm³; from STEP {:.0} mm³, all exact: {}",
        history.len(),
        volume(&small.body),
        volume(&back),
        written.is_exact()
    );

    let mut scene = lit();
    add(&mut scene, &small.body, [0.0, -75.0, 0.0], STEEL);
    add(&mut scene, &large.body, [0.0, 55.0, 0.0], BRASS);
    page.scene([1, 0], &mut scene, &eye([0.0, -6.0, 12.0], 400.0));
    page.title(
        [1, 0],
        "One part, two widths",
        "width 150 → 210, holes 3 → 5; read back from its saved history",
    );
    Ok(small)
}

fn sectioned(page: &mut Page, plate: &Part) -> Result<(), Failure> {
    let mut scene = lit();
    let id = add(&mut scene, &plate.body, [0.0; 3], STEEL);
    let mut open = SectionView::new(&[id[0]], paint(RED));
    // Through the row of holes, along the plate.
    let area = open.set(&mut scene, [0.0, -35.0, 0.0], [0.0, 1.0, 0.0]);
    if let Some(edges) = scene.get_mut(id[1]) {
        edges.clip_plane = scene_plane([0.0, -35.0, 0.0], [0.0, 1.0, 0.0]);
    }
    let mut camera = eye([0.0, -10.0, 0.0], 215.0);
    camera.position = Vector3::new(42.0, -205.0, 125.0);
    camera.target = Vector3::new(0.0, -8.0, 14.0);

    // Two clicks near the tops of the pins: each goes to a centre.
    let mut snaps = SnapSet::new();
    snaps.add_body(&plate.body, 0.05);
    let mut tool = MeasureTool::new();
    let screen = camera.projector(CELL[0], CELL[1]);
    for [x, y] in [CAM, LEVER] {
        let pointer = Vector3::new(x as f32, y as f32, 24.0);
        let p = screen.screen(pointer).ok_or("out of sight")?;
        let options = SnapOptions::default();
        let view = (CELL[0], CELL[1]);
        let hit = snaps.pick(&camera, view, (p.x + 2.0, p.y - 2.0), &options);
        tool.clicked(hit.ok_or("nothing to snap to")?);
    }
    let between = tool.result().ok_or("nothing measured")?;
    let style = DimensionStyle {
        size: 5.0,
        unit: (1.0, "mm".into()),
        ..Default::default()
    };
    let lifted = Dimension::Linear {
        from: between.from,
        to: between.to,
        offset: [0.0, 0.0, 22.0],
    }
    .draw(&style);
    scene.add(lifted.object(Color::from_hex(INK), false));
    page.scene([2, 0], &mut scene, &camera);
    let p = screen.screen(vector(lifted.at)).ok_or("out of sight")?;
    let at = [f64::from(p.x), f64::from(p.y) - 6.0];
    page.words([2, 0], at, &lifted.text, INK);
    let said = format!("{area:.0} mm² cut; pins {} apart, by snapping", lifted.text);
    println!("section: {said}");
    page.title([2, 0], "Section and measurement", &said);
    Ok(())
}

fn scene_plane(origin: V3, normal: V3) -> Option<threers::math::Plane> {
    let (n, o) = (vector(normal), vector(origin));
    Some(threers::math::Plane::from_normal_and_coplanar_point(n, o))
}

fn keyed(page: &mut Page, params: &Params) {
    let mut keys = Params::new();
    let _ = keys.set_keys("cam", cam_keys(params));
    let mut editor = KeyEditor::new(keys);
    let size = [CELL[0], CELL[1] - 56].map(|c| c as f32);
    editor.resize(size[0], size[1]);
    editor.fit();
    editor.tracks = ["cam".to_string()].into();
    editor.key("g", Mods::default());
    editor.seek(1.0);
    let mut pane = Overlay::new(size[0] as u32, size[1] as u32);
    let mut ui = Ui::new();
    let root = ui.root();
    editor.build(&mut ui, root);
    let mut painter = OverlayPainter::with_scale(&mut pane, 1.0);
    ui.layout(size[0], size[1], &mut painter);
    ui.paint(&mut painter);
    page.blank([3, 0]);
    let at = page.at([3, 0], [0.0, 56.0]);
    let [w, h] = size.map(|s| s as u32);
    let (x, y) = (at[0] as i32, at[1] as i32);
    page.paper.put_image_data(x, y, w, h, pane.pixels());
    page.title(
        [3, 0],
        "Keyframes",
        "The cam's angle, as its curve in the key editor",
    );
}

fn cam_keys(params: &Params) -> Keys {
    match params.source("cam") {
        Some(threers::params::ParamSource::Keys(k)) => k.clone(),
        _ => Keys::new(),
    }
}

// The assembly.

struct Machine {
    whole: Assembly,
    lever: MateId,
}

impl Machine {
    fn new(plate: Part, params: &Params) -> Result<Machine, Failure> {
        // An eccentric disc.
        let mut cam = History::new(1e-3);
        let s = cam.add("disc", Feature::sketch(disc([8.0, 0.0], 22.0), Frame::XY));
        cam.add("disc", Feature::extrude(s, 12.0));
        let s = cam.add("bore", Feature::sketch(disc([0.0; 2], 5.2), Frame::XY));
        cam.add("bore", Feature::cut(s, -1.0, 13.0));
        let cam = cam.rebuild(params)?.clone();

        let mut arm = History::new(1e-3);
        let s = arm.add("outline", Feature::sketch(lever_sketch().0, Frame::XY));
        arm.add("arm", Feature::extrude(s, 5.0));
        let s = arm.add("bore", Feature::sketch(disc([0.0; 2], 5.2), Frame::XY));
        arm.add("bore", Feature::cut(s, -1.0, 6.0));
        let s = disc([params.number("reach").unwrap_or(0.0), 0.0], 3.0);
        let s = arm.add("pin", Feature::sketch(s, Frame::XY.offset(5.0)));
        arm.add("pin", Feature::extrude(s, 8.0));
        let arm = arm.rebuild(params)?.clone();

        let mut roller = History::new(1e-3);
        let s = roller.add("disc", Feature::sketch(disc([0.0; 2], 9.0), Frame::XY));
        roller.add("disc", Feature::extrude(s, 6.0));
        let s = roller.add("bore", Feature::sketch(disc([0.0; 2], 3.2), Frame::XY));
        roller.add("bore", Feature::cut(s, -1.0, 7.0));
        let roller = roller.rebuild(params)?.clone();

        // The lever and its roller are an assembly of their own.
        let reach = params.number("reach").unwrap_or(0.0);
        let mut follower = Assembly::new();
        let pin = rim(&arm, [reach, 0.0], 3.0, 5.0)?;
        let bore = rim(&arm, [0.0; 2], 5.2, 0.0)?;
        let arm = follower.add("lever", arm);
        let around = rim(&roller, [0.0; 2], 3.2, 0.0)?;
        let rolls = face(&roller, |_, s| match s {
            Surface::Cylinder { radius, .. } => *radius > 5.0,
            _ => false,
        })?;
        let roller = follower.add("roller", roller);
        let turns = Mate::new(MateKind::Revolute, arm, pin, roller, around);
        follower.mate("roller", turns.hold(Travel::Turn, 0.0));

        let mut whole = Assembly::new();
        let [cam_pin, lever_pin] = [rim(&plate, CAM, 5.0, 8.0)?, rim(&plate, LEVER, 5.0, 8.0)?];
        let plate = whole.add("plate", plate);
        let cam_bore = rim(&cam, [0.0; 2], 5.2, 0.0)?;
        let cam_side = face(&cam, |_, s| match s {
            Surface::Cylinder { radius, .. } => *radius > 10.0,
            _ => false,
        })?;
        let cam = whole.add("cam", cam);
        let follower = whole.add_assembly("follower", follower);
        // Near where it belongs, so that it goes to that side of the cam.
        let start = [LEVER[0], LEVER[1], 8.0];
        whole.set_pose(
            follower,
            threers::cad::Pose::turned(start, [0.0, 0.0, 1.0], 2.1),
        );
        let turns = Mate::new(MateKind::Revolute, plate, cam_pin, cam, cam_bore);
        whole.mate("cam", turns.hold(Travel::Turn, "cam"));
        let bore = Place::from(bore).of(arm);
        let turns = Mate::new(MateKind::Revolute, plate, lever_pin, follower, bore);
        let lever = whole.mate("lever", turns);
        let rolls = Place::from(rolls).of(roller);
        whole.mate(
            "touch",
            Mate::new(MateKind::Tangent, cam, cam_side, follower, rolls),
        );
        Ok(Machine { whole, lever })
    }

    fn shown_at(
        &mut self,
        page: &mut Page,
        cell: [u32; 2],
        time: f64,
        params: &mut Params,
    ) -> Result<(), Failure> {
        params.update(time)?;
        let found = self.whole.solve(params)?;
        let turn = self.whole.travel(self.lever, Travel::Turn);
        let turn = turn.unwrap_or(f64::NAN).to_degrees();
        let mut scene = lit();
        for (piece, color) in self.whole.shown().iter().zip([STEEL, RED, BRASS, TEAL]) {
            for id in add(&mut scene, &piece.part.body, [0.0; 3], color) {
                if let Some(o) = scene.get_mut(id) {
                    o.set_matrix(piece.pose.matrix());
                }
            }
        }
        page.scene(cell, &mut scene, &eye([0.0, 0.0, 14.0], 230.0));
        let cam = params.number("cam").unwrap_or(0.0).to_degrees();
        let said = format!(
            "cam {cam:.0}°, lever {turn:.1}°; {} ways left to move",
            found.freedom
        );
        println!("assembly at {time} s: {said}");
        let title = ["Mates, one of them tangent", "The same, a second later"];
        page.title(cell, title[(time > 0.5) as usize], &said);
        Ok(())
    }
}

// On paper.

fn drawn(page: &mut Page, plate: &Part, whole: &Assembly) -> Result<(), Failure> {
    let mut sheet = Sheet::new([420.0, 297.0]);
    sheet.title = vec![
        ("Title".into(), "Cam plate".into()),
        ("Scale".into(), "1:1".into()),
        ("Units".into(), "mm".into()),
    ];
    let top = sheet.view(Look::Top, 1.0, [115.0, 205.0]);
    sheet.view(Look::Front, 1.0, [115.0, 115.0]);
    sheet.view(Look::Iso, 0.8, [320.0, 225.0]);
    let through = Frame {
        origin: [0.0, -35.0, 0.0],
        ..Frame::XZ
    };
    let cut = sheet.section("A", through, 1.0, [115.0, 60.0], Some(top));
    let hole = [-63.0, -35.0];
    let countersink = Place::Frame(Frame {
        origin: [hole[0], hole[1], 4.0],
        ..Frame::XY
    });
    let detail = sheet.detail("B", cut, countersink, 9.0, 4.0, [262.0, 105.0]);

    let side = |n: V3| {
        face(plate, move |f, s| {
            let along = f.normal().iter().zip(n).map(|(a, b)| a * b).sum::<f64>();
            matches!(s, Surface::Plane { .. }) && along > 0.99
        })
    };
    let [left, right] = [side([-1.0, 0.0, 0.0])?, side([1.0, 0.0, 0.0])?];
    let [front, back] = [side([0.0, -1.0, 0.0])?, side([0.0, 1.0, 0.0])?];
    let datum = left.clone();
    sheet.dimension(
        top,
        Measure::Across {
            from: left.into(),
            to: right.into(),
            out: 20.0,
        },
    );
    sheet.dimension(
        top,
        Measure::Up {
            from: front.clone().into(),
            to: back.into(),
            out: 10.0,
        },
    );
    let [pin, other] = [rim(plate, CAM, 5.0, 24.0)?, rim(plate, LEVER, 5.0, 24.0)?];
    sheet.dimension(
        top,
        Measure::Across {
            from: pin.clone().into(),
            to: other.clone().into(),
            out: 10.0,
        },
    );
    let wide = rim(plate, hole, 5.5, 8.0)?;
    sheet.note(Note::Dimension {
        view: top,
        parts: [0, 0],
        measure: Measure::Diameter {
            of: other,
            towards: 0.9,
            out: 14.0,
        },
        text: "2× <>".into(),
    });
    for (on, name, by) in [
        (datum.into(), "A", [-14.0, 0.0]),
        (front.into(), "B", [0.0, -12.0]),
    ] {
        sheet.note(Note::Datum {
            view: top,
            part: 0,
            on,
            by,
            name: name.into(),
        });
    }
    sheet.note(Note::Tolerance {
        view: top,
        part: 0,
        to: pin.into(),
        by: [8.0, 20.0],
        frames: vec![Tolerance::new(Characteristic::Position, 0.1)
            .around()
            .at(Condition::Most)
            .datum("A")
            .datum("B")],
    });
    sheet.note(Note::Leader {
        view: detail,
        part: 0,
        to: Place::Edge(wide).into(),
        by: [34.0, 22.0],
        text: "6× ⌀6 through, ⌀11 × 90°".into(),
        ringed: false,
    });
    let head = ["Part", "Number"].map(String::from).to_vec();
    let rows = whole.parts_list().into_iter();
    let rows = rows.map(|(name, n)| vec![name, n.to_string()]);
    sheet.tables.push(SheetTable {
        at: [320.0, 95.0],
        widths: vec![45.0, 25.0],
        rows: std::iter::once(head).chain(rows).collect(),
    });

    let drawing = sheet.draw(&[plate.into()]);
    for (_, why) in &drawing.missing {
        println!("not on the drawing: {why}");
    }
    std::fs::write("out/cad_tour.pdf", drawing.to_pdf())?;
    std::fs::write("out/cad_tour.dxf", write_dxf(&drawing.to_dxf()))?;
    page.drawing([2, 1], &drawing);
    println!(
        "drawing: {} lines, {} words, {} left out",
        drawing.lines.len(),
        drawing.texts.len(),
        drawing.missing.len() + drawing.unseen.len()
    );
    Ok(())
}

// Freeform.

/// Two pipes that do not meet, a bend between them, and one solid of it all,
/// with a hole drilled in it by a history of its own.
fn piped(page: &mut Page) -> Result<Part, Failure> {
    let up = cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 12.0, 20.0);
    let along = cylinder([28.0, 0.0, 48.0], [1.0, 0.0, 0.0], 8.0, 24.0);
    let bend = blend(
        &up,
        Side::VHigh,
        &along,
        Side::VLow,
        &BlendOptions::default(),
    )?;
    let meets = joint(&up, Side::VHigh, &bend, Side::ULow);
    let sheets = [&up, &bend, &along].map(|s| Body::sheet(s, 1e-2));
    let sewn = sew(&sheets, &SewOptions::within(0.02).capped())?;
    println!(
        "pipe: joined to {:.0e} mm and {:.0e}°, {} open edges",
        meets.gap,
        meets.angle.to_degrees(),
        sewn.open.len()
    );
    let mut h = History::new(1e-2);
    let body = Box::new(sewn.solid()?);
    let combine = Combine::Add;
    h.add("pipe", Feature::Solid { body, combine });
    let solid = h.rebuild(&Params::new())?.clone();
    let on = Frame {
        origin: [0.0, -30.0, 9.0],
        ..Frame::XZ
    };
    let s = h.add("bolt", Feature::sketch(disc([0.0; 2], 3.5), on));
    h.add("bolt", Feature::cut(s, -60.0, 60.0));
    let drilled = h.rebuild(&Params::new())?;
    let volume = mass(&drilled.body, 0.05).ok_or("it is not closed")?.volume;

    let mut scene = lit();
    for (s, (off, color)) in sheets.iter().zip([
        ([-62.0, 0.0, 0.0], STEEL),
        ([-57.0, 0.0, 6.0], RED),
        ([-50.0, 0.0, 9.0], STEEL),
    ]) {
        add(&mut scene, s, off, color);
    }
    add(&mut scene, &drilled.body, [22.0, 0.0, 0.0], BRASS);
    page.scene([0, 2], &mut scene, &eye([8.0, 0.0, 24.0], 190.0));
    let said = format!("Sheets, and the solid sewn of them and drilled: {volume:.0} mm³");
    page.title([0, 2], "Blended and sewn", &said);
    Ok(solid)
}

/// A sheet through curves that cross both ways, `up` or down.
fn dome(up: f64) -> Result<NurbsSurface, Failure> {
    let z = |x: f64, y: f64| up * (14.0 - 0.012 * (x * x + 1.6 * y * y) + 0.05 * x);
    let line = |f: &dyn Fn(f64) -> V3| {
        let p: Vec<V3> = (0..17).map(|i| f(f64::from(i) * 5.5 - 44.0)).collect();
        interpolate(&p, false).map(|c| c.0)
    };
    let at = [-44.0, -16.0, 14.0, 44.0];
    let us: Vec<_> = at
        .iter()
        .map(|&y| line(&|x| [x, y, z(x, y)]))
        .collect::<Result<_, _>>()?;
    let vs: Vec<_> = at
        .iter()
        .map(|&x| line(&|y| [x, y, z(x, y)]))
        .collect::<Result<_, _>>()?;
    Ok(network(&us, &vs, 1e-2)?)
}

/// Two sheets and a plane that run on past each other, and what they enclose.
fn trimmed(page: &mut Page) -> Result<Body, Failure> {
    let wall = plane([8.0, -50.0, -30.0], [0.0, 100.0, 0.0], [12.0, 0.0, 60.0]);
    let sheets = [dome(1.0)?, dome(-1.0)?, wall];
    let sheets = sheets.map(|s| Body::sheet(&s, 1e-2));
    let found = enclose(&sheets, 1e-2)?;
    println!(
        "trimmed: {} spaces of {:.0?} mm³",
        found.spaces(),
        found.volumes()
    );

    let mut scene = lit();
    for (s, color) in sheets.iter().zip([STEEL, TEAL, RED]) {
        let id = add(&mut scene, s, [0.0; 3], color)[0];
        if let Some(ObjectKind::Mesh(m)) = scene.get_mut(id).map(|o| &mut o.kind) {
            let mut thin = StandardMaterial::new(Color::from_hex(color)).with_roughness(0.5);
            thin.opacity = 0.55;
            thin.transparent = Some(true);
            thin.side = 2;
            m.material = std::sync::Arc::new(thin.into());
        }
    }
    page.scene([1, 2], &mut scene, &eye([0.0, 0.0, 9.0], 270.0));
    page.title(
        [1, 2],
        "Sheets that cross",
        "Two through networks of curves, and a plane",
    );

    let mut scene = lit();
    for i in 0..found.spaces() {
        let body = found.space(&[i])?;
        let middle = mass(&body, 0.05).ok_or("it is not closed")?.center;
        let out = if middle[0] < 8.0 { -9.0 } else { 9.0 };
        let color = [BRASS, TEAL][i % 2];
        add(&mut scene, &body, [out, 0.0, 0.0], color);
    }
    page.scene([0, 3], &mut scene, &eye([0.0, 0.0, 0.0], 150.0));
    let said = format!(
        "{} spaces between them, each a solid, moved apart",
        found.spaces()
    );
    page.title([0, 3], "Trimmed where they cross", &said);
    Ok(found.solid()?)
}

fn quads(page: &mut Page, body: &Body) -> Result<(), Failure> {
    let (mesh, _) = body.tessellate(0.02);
    let options = QuadRemeshOptions {
        quads: 900,
        ..Default::default()
    };
    let cage = quad_remesh(&mesh, &options)?;
    let four = cage.counts.iter().filter(|&&n| n == 4).count();
    let mut scene = lit();
    let surface = cage.to_geometry();
    scene.add(Object3D::mesh(Mesh::new(surface, paint(STEEL))));
    scene.add(wires(cage_lines(&cage)));
    page.scene([1, 3], &mut scene, &eye([0.0, 0.0, 0.0], 130.0));
    let said = format!("{four} quads of {} faces", cage.counts.len());
    println!("remeshed: {said}");
    page.title([1, 3], "Made again of quads", &said);
    Ok(())
}

fn cage_lines(cage: &Cage) -> Vec<[V3; 2]> {
    let mut out = Vec::new();
    let mut at = 0;
    for &n in &cage.counts {
        let ring = &cage.indices[at..at + n as usize];
        at += n as usize;
        for (k, &a) in ring.iter().enumerate() {
            let b = ring[(k + 1) % ring.len()];
            if a < b {
                out.push([a, b].map(|i| cage.positions[i as usize].map(f64::from)));
            }
        }
    }
    out
}

/// The pipe's skin, slit and laid flat.
fn laid_flat(page: &mut Page, pipe: &Part) -> Result<(), Failure> {
    let flat = |f: &usize| {
        let s = pipe.body.faces()[*f].surface;
        matches!(pipe.body.surfaces()[s], Surface::Plane { .. })
    };
    let skin: Vec<usize> = (0..pipe.body.faces().len()).filter(|f| !flat(f)).collect();
    let pattern = pipe.flatten(&skin, 0.1, &FlattenOptions::default())?;
    std::fs::write(
        "out/cad_tour_pattern.dxf",
        write_dxf(&pattern.to_dxf(DxfUnits::Millimeters)),
    )?;
    let cell = [2, 3];
    page.blank(cell);
    let [w, h] = pattern.size();
    let scale = (500.0 / w).min(330.0 / h);
    let lo = [0, 1].map(|k| pattern.points.iter().map(|p| p[k]).fold(f64::MAX, f64::min));
    let at = |p: [f64; 2]| {
        [
            280.0 + (p[0] - lo[0] - w / 2.0) * scale,
            236.0 - (p[1] - lo[1] - h / 2.0) * scale,
        ]
    };
    for t in &pattern.triangles {
        page.fill(cell, &t.map(|i| at(pattern.points[i])), 0xe9d5ac);
    }
    for ring in &pattern.outlines {
        let mut p: Vec<_> = ring.iter().map(|&i| at(pattern.points[i])).collect();
        p.push(p[0]);
        page.line(cell, &p, INK, 2.0);
    }
    let [least, most] = pattern.stretch.map(|s| (s - 1.0) * 100.0);
    let said = format!("The pipe's skin, {w:.0} × {h:.0} mm; {least:+.0} to {most:+.0} % long");
    println!("pattern: {said}, overlaps: {}", pattern.overlaps);
    page.title(cell, "Laid flat to cut", &said);
    Ok(())
}

fn from_rhino(page: &mut Page) -> Result<(), Failure> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/rhino_fixtures/shapes.8.3dm"
    );
    let file = RhinoFile::parse(&std::fs::read(path)?)?;
    let mut scene = lit();
    let (_, failed) = file.add_to(&mut scene, 0.005);
    let mut camera = eye([0.0; 3], 1.0);
    let (lo, hi) = bounds(&mut scene);
    let (middle, size) = ((lo + hi) * 0.5, (hi - lo).length());
    camera.position = middle + Vector3::new(0.35, -0.95, 0.8) * size;
    camera.target = middle;
    page.scene([3, 3], &mut scene, &camera);
    let said = format!(
        "{} objects of a .3dm, {} not drawn",
        file.objects.len(),
        failed.len()
    );
    println!("rhino: {said}");
    page.title([3, 3], "Read from Rhino", &said);
    Ok(())
}

/// A screw half way into the block tapped for it, which is cut open, and
/// beside it a pin in a block that is in its way.
fn screwed(page: &mut Page) -> Result<(), Failure> {
    let square = |half: f64| {
        let mut s = Sketch::new();
        s.polygon(&[[-half, -half], [half, -half], [half, half], [-half, half]]);
        s
    };
    let m12 = Thread::metric(12.0).ok_or("no such size")?.modelled();
    let none = Params::new();

    let mut h = History::new(2e-3);
    let s = h.add("head", Feature::sketch(square(9.0), Frame::XY));
    h.add("head", Feature::extrude(s, 7.0));
    let s = h.add("shaft", Feature::sketch(disc([0.0; 2], 6.0), Frame::XY));
    h.add("shaft", Feature::extrude(s, -26.0));
    let side = |_: &Frame, s: &Surface| matches!(s, Surface::Cylinder { .. });
    let shaft = face(h.rebuild(&none)?, side)?;
    let thread = m12.clone().length(20.0);
    h.add("thread", Feature::thread(vec![shaft], thread));
    let screw = h.rebuild(&none)?.clone();

    let mut h = History::new(2e-3);
    let s = h.add("block", Feature::sketch(square(14.0), Frame::XY));
    h.add("block", Feature::extrude(s, -22.0));
    let mut spot = Sketch::new();
    spot.point([0.0; 2]);
    let s = h.add("spot", Feature::sketch(spot, Frame::XY));
    h.add("hole", Feature::hole(s, Hole::tapped(m12)));
    let block = h.rebuild(&none)?.clone();
    let mut front = Sketch::new();
    front.polygon(&[[-20.0, -20.0], [20.0, -20.0], [20.0, 0.0], [-20.0, 0.0]]);
    let s = h.add("front", Feature::sketch(front, Frame::XY));
    h.add("open", Feature::cut(s, -30.0, 5.0));
    let open = h.rebuild(&none)?.clone();

    let up = [0.0, 0.0, 9.0];
    let found = clashes(
        &[
            (&block).into(),
            Shown {
                part: &screw,
                pose: Pose::at(up),
            },
        ],
        0.01,
    );
    println!("screw: clear of its block: {}", found.is_clear());

    let mut scene = lit();
    add(&mut scene, &open.body, [-22.0, 0.0, 0.0], STEEL);
    add(&mut scene, &screw.body, [-22.0, 0.0, 9.0], BRASS);

    // The same block, and a pin that goes through its side.
    let pin = Body::cylinder([4.0, -6.0, -11.0], [1.0, 0.0, 0.35], 4.0, 22.0);
    let mut h = History::new(2e-3);
    let body = Box::new(pin);
    let combine = Combine::Add;
    h.add("pin", Feature::Solid { body, combine });
    let pin = h.rebuild(&none)?.clone();
    let found = clashes(&[(&block).into(), (&pin).into()], 0.01);
    let clash = found.found.first().ok_or("they are clear of each other")?;
    println!("clash: {:.1} mm deep, {:.0} mm³", clash.depth, clash.volume);
    let at = [18.0, 0.0, 0.0];
    for (part, color) in [(&block, STEEL), (&pin, TEAL)] {
        let id = add(&mut scene, &part.body, at, color)[0];
        see_through(&mut scene, id, color, 0.35);
    }
    let mut red = Object3D::mesh(Mesh::new(clash.overlap.clone(), glow(RED)));
    red.position = vector(at);
    scene.add(red);
    page.scene([0, 4], &mut scene, &eye([0.0, 0.0, -2.0], 135.0));
    let said = format!(
        "M12 in its thread; a pin {:.1} mm into a block",
        clash.depth
    );
    page.title([0, 4], "Threads and clashes", &said);
    Ok(())
}

fn see_through(scene: &mut Scene, id: ObjectId, color: u32, opacity: f32) {
    if let Some(ObjectKind::Mesh(m)) = scene.get_mut(id).map(|o| &mut o.kind) {
        let mut thin = StandardMaterial::new(Color::from_hex(color)).with_roughness(0.5);
        thin.opacity = opacity;
        thin.transparent = Some(true);
        thin.side = 2;
        m.material = std::sync::Arc::new(thin.into());
    }
}

/// One colour whatever the light.
fn glow(hex: u32) -> Material {
    BasicMaterial::new(Color::from_hex(hex)).into()
}

/// A saddle thickened, under striped lamps and coloured by how it bends.
fn looked_over(page: &mut Page) -> Result<(), Failure> {
    let rows: Vec<NurbsCurve> = (0..7)
        .map(|j| {
            let y = f64::from(j) * 6.0 - 18.0;
            let p: Vec<V3> = (0..7)
                .map(|i| {
                    let x = f64::from(i) * 6.0 - 18.0;
                    let bump = 9.0 * (-(x * x + y * y) / 90.0).exp();
                    [x, y, 0.02 * (x * x - y * y) + bump]
                })
                .collect();
            NurbsCurve::new(3, uniform_clamped_knots(3, 7), &p, None)
        })
        .collect::<Result<_, _>>()?;
    let sheet = Body::sheet(&loft(&rows, 3)?, 5e-3);
    let solid = thicken(&sheet, 1.5, 0.0, 5e-3)?;
    let volume = mass(&solid, 0.01).ok_or("it is not closed")?.volume;
    let check = Check::Curvature {
        of: Bent::Mean,
        most: 0.12,
    };
    let seen = inspect(&solid, check, 0.01)?;
    println!(
        "thickened: {volume:.0} mm³, mean curvature {:.3} to {:.3} per mm",
        seen.least.0, seen.most.0
    );
    let mut scene = lit();
    let mut stripes = Object3D::mesh(Mesh::new(seen.plain(), zebra(14).into()));
    stripes.position = vector([-22.0, 0.0, 0.0]);
    let colors = StandardMaterial::new(Color::WHITE).with_roughness(0.6);
    let mut colors = Object3D::mesh(Mesh::new(seen.mesh, colors.into()));
    colors.position = vector([22.0, 0.0, 0.0]);
    scene.add(stripes);
    scene.add(colors);
    page.scene([1, 4], &mut scene, &eye([0.0, 0.0, 0.0], 130.0));
    page.title(
        [1, 4],
        "Thickened and looked over",
        "A freeform sheet 1.5 mm thick: zebra stripes, and mean curvature",
    );
    Ok(())
}

/// A bracket with a lip and a hem, and the sheet to cut for it.
fn bent(page: &mut Page) -> Result<(), Failure> {
    let none = Params::new();
    let mut s = Sketch::new();
    s.polygon(&[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]]);
    for at in [[14.0, 12.0], [14.0, 28.0]] {
        let c = s.point(at);
        s.circle(c, 3.0);
    }
    let mut h = History::new(2e-3);
    let s = h.add("plate", Feature::sketch(s, Frame::XY));
    h.add("plate", Feature::extrude(s, 2.0));
    let on = |v: f64, w: f64| (v - w).abs() < 1e-6;
    // Up at one end, and short walls along both sides.
    let part = h.rebuild(&none)?;
    let end = edge(part, |a, b| {
        [a, b].iter().all(|p| on(p[0], 60.0) && on(p[2], 2.0))
    })?;
    let sides = [0.0, 40.0]
        .iter()
        .map(|&y| {
            edge(part, |a, b| {
                [a, b].iter().all(|p| on(p[1], y) && on(p[2], 2.0))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    h.add("wall", Feature::Flange(Flange::new(vec![end], 26.0, 3.0)));
    let short = Flange::new(sides, 8.0, 2.0).insets(12.0, 12.0);
    h.add("sides", Feature::Flange(short));
    // Out again at the top of the wall.
    let part = h.rebuild(&none)?;
    let top = edge(part, |a, b| {
        [a, b].iter().all(|p| on(p[0], 65.0) && on(p[2], 31.0))
    })?;
    let lip = Flange::new(vec![top], 10.0, 2.0).angle(PI / 3.0);
    h.add("lip", Feature::Flange(lip));
    let across = Frame {
        origin: [0.0, 20.0, 18.0],
        x: [0.0, 1.0, 0.0],
        y: [0.0, 0.0, 1.0],
    };
    let s = h.add("bore", Feature::sketch(disc([0.0; 2], 7.0), across));
    h.add("bore", Feature::cut(s, 50.0, 80.0));
    let part = h.rebuild(&none)?.clone();

    let mut scene = lit();
    add(&mut scene, &part.body, [-34.0, -20.0, -14.0], STEEL);
    page.scene([2, 4], &mut scene, &eye([0.0; 3], 165.0));
    page.title(
        [2, 4],
        "Bent of sheet",
        "Four flanges on a plate 2 mm thick",
    );

    let floor = face(&part, |f, s| {
        matches!(s, Surface::Plane { .. }) && on(f.origin[2], 2.0) && f.normal()[2] > 0.9
    })?;
    let floor = part.faces_of(&floor)[0];
    let flat = unfold(&part.body, floor, 0.4, 2e-3)?;
    std::fs::write("out/cad_tour_sheet.dxf", write_dxf(&flat.to_dxf()))?;
    let cell = [3, 4];
    page.blank(cell);
    let [w, h] = flat.size();
    let scale = (480.0 / w).min(310.0 / h);
    let at = |p: [f64; 2]| {
        [
            280.0 + (p[0] - w / 2.0) * scale,
            236.0 - (p[1] - h / 2.0) * scale,
        ]
    };
    for o in &flat.outlines {
        for c in o {
            let p: Vec<_> = c.points(0.02).into_iter().map(at).collect();
            page.line(cell, &p, INK, 1.6);
        }
    }
    for b in &flat.bends {
        let color = if b.up { 0x3f7fbf } else { RED };
        for d in dashes(&b.line.map(at), 8.0, 5.0) {
            page.line(cell, &d, color, 1.2);
        }
        let middle = at([0, 1].map(|k| (b.line[0][k] + b.line[1][k]) / 2.0));
        page.words(cell, middle, &b.says(), color);
    }
    let said = format!(
        "{w:.1} × {h:.1} mm, {:.0} mm to cut, {} bends",
        flat.cut_length(),
        flat.bends.len()
    );
    println!("sheet: {said}");
    page.title(cell, "Laid flat to cut", &said);
    Ok(())
}

fn bounds(scene: &mut Scene) -> (Vector3, Vector3) {
    scene.update_world();
    let mut lo = Vector3::new(f32::MAX, f32::MAX, f32::MAX);
    let mut hi = lo * -1.0;
    scene.arena.traverse_visible(scene.root, &mut |_, o| {
        let geometry = match &o.kind {
            ObjectKind::Mesh(m) => &m.geometry,
            ObjectKind::LineSegments(l) => &l.geometry,
            _ => return,
        };
        for p in geometry.positions().into_iter().flatten() {
            let p = p.apply_matrix4(&o.matrix_world);
            lo = Vector3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Vector3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
    });
    (lo, hi)
}

// Scenes.

fn vector(p: V3) -> Vector3 {
    let [x, y, z] = p.map(|c| c as f32);
    Vector3::new(x, y, z)
}

fn paint(hex: u32) -> Material {
    let mut m = StandardMaterial::new(Color::from_hex(hex)).with_roughness(0.45);
    // Both sides, for sheets and for what is cut open.
    m.side = 2;
    // A little back, so that lines on it are whole.
    m.polygon_offset = Some(threers::materials::PolygonOffset {
        factor: 1.0,
        units: 1.0,
    });
    m.into()
}

/// z is up in all of them.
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
fn add(scene: &mut Scene, body: &Body, at: V3, color: u32) -> [ObjectId; 2] {
    let (mesh, _) = body.tessellate_shaded(FINE, FRAC_PI_6);
    let mut mesh = Object3D::mesh(Mesh::new(mesh, paint(color)));
    mesh.position = vector(at);
    let mut lines = Vec::new();
    for (i, e) in body.edges().iter().enumerate() {
        let uses = body.faces().iter().flat_map(|f| {
            let n = f.edges.iter().filter(|&&k| k == i).count();
            (n > 0).then_some(n)
        });
        if uses.max() != Some(1) {
            continue;
        }
        let p = |v: usize| body.vertices()[v];
        lines.extend(e.vertices.windows(2).map(|w| [p(w[0]), p(w[1])]));
    }
    let mut edges = wires(lines);
    edges.position = vector(at);
    [scene.add(mesh), scene.add(edges)]
}

fn wires(lines: Vec<[V3; 2]>) -> Object3D {
    let p: Vec<f32> = lines
        .iter()
        .flatten()
        .flatten()
        .map(|c| *c as f32)
        .collect();
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(p, 3));
    let ink = LineBasicMaterial::new(Color::from_hex(INK));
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
        paper.fill(Color::WHITE);
        paper.rect(0.0, 0.0, w as f32, h as f32);
        Ok(Page { paper, renderer })
    }

    fn at(&self, cell: [u32; 2], p: [f64; 2]) -> [f32; 2] {
        [0, 1].map(|k| (cell[k] * CELL[k]) as f32 + p[k] as f32)
    }

    fn all(&self, cell: [u32; 2], p: &[[f64; 2]]) -> Vec<Vector2> {
        let at = p.iter().map(|p| self.at(cell, *p));
        at.map(|[x, y]| Vector2::new(x, y)).collect()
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
        let (x, y) = (x as i32, y as i32);
        self.paper.put_image_data(x, y, CELL[0], CELL[1], &px);
    }

    fn title(&mut self, cell: [u32; 2], title: &str, below: &str) {
        let [x, y] = self.at(cell, [16.0, 14.0]);
        self.paper.no_stroke();
        self.paper.fill(Color::from_hex(INK));
        self.paper.text_size(20.0);
        self.paper.text(x, y, title);
        self.paper.text_size(13.0);
        self.paper.fill(Color::from_hex(0x5a6672));
        self.paper.text(x, y + 25.0, below);
    }

    fn words(&mut self, cell: [u32; 2], p: [f64; 2], text: &str, color: u32) {
        let [x, y] = self.at(cell, p);
        self.paper.no_stroke();
        self.paper.fill(Color::from_hex(color));
        self.paper.text_size(16.0);
        self.paper.text_centered(x, y - 9.0, text);
    }

    fn line(&mut self, cell: [u32; 2], p: &[[f64; 2]], color: u32, width: f32) {
        let p = self.all(cell, p);
        self.paper.stroke(Color::from_hex(color));
        self.paper.stroke_weight(width);
        self.paper.polyline(&p);
    }

    fn fill(&mut self, cell: [u32; 2], p: &[[f64; 2]], color: u32) {
        let p = self.all(cell, p);
        // A hair of its own colour, so that no seam shows between two.
        self.paper.stroke(Color::from_hex(color));
        self.paper.stroke_weight(1.0);
        self.paper.fill(Color::from_hex(color));
        self.paper.polygon(&p);
    }

    fn sketch(
        &mut self,
        cell: [u32; 2],
        sketch: &Sketch,
        at: impl Fn([f64; 2]) -> [f64; 2],
        color: u32,
        width: f32,
    ) {
        for (_, c) in sketch.curves() {
            let points: Vec<[f64; 2]> = match c {
                SketchCurve::Line { from, to } => {
                    [from, to].map(|p| at(sketch.position(p))).to_vec()
                }
                SketchCurve::Arc { center, from, to } => {
                    let [o, a, b] = [center, from, to].map(|p| sketch.position(p));
                    let polar = |p: [f64; 2]| {
                        let d = [p[0] - o[0], p[1] - o[1]];
                        (d[0].hypot(d[1]), d[1].atan2(d[0]))
                    };
                    let ((r, start), (s, end)) = (polar(a), polar(b));
                    let turn = (end - start).rem_euclid(TAU);
                    let on = |i: i32| {
                        let t = f64::from(i) / 32.0;
                        let (r, w) = (r + (s - r) * t, start + turn * t);
                        at([o[0] + r * w.cos(), o[1] + r * w.sin()])
                    };
                    (0..=32).map(on).collect()
                }
                SketchCurve::Circle { .. } => continue,
            };
            self.line(cell, &points, color, width);
        }
    }

    /// A drawing over two cells by two.
    fn drawing(&mut self, cell: [u32; 2], drawing: &Drawing) {
        let room = CELL.map(|c| f64::from(c) * 2.0 - 20.0);
        let scale = (room[0] / drawing.size[0]).min(room[1] / drawing.size[1]);
        let margin = [0, 1].map(|k| 10.0 + (room[k] - drawing.size[k] * scale) / 2.0);
        let at = |p: [f64; 2]| {
            [
                margin[0] + p[0] * scale,
                margin[1] + (drawing.size[1] - p[1]) * scale,
            ]
        };
        let [w, h] = drawing.size;
        let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]].map(at);
        self.fill(cell, &corners, 0xffffff);
        for l in &drawing.lines {
            let (color, width, dash) = match l.kind {
                LineKind::Visible | LineKind::Border => (INK, 1.6, None),
                LineKind::Hidden => (0x7c8894, 1.0, Some([7.0, 4.0])),
                LineKind::Center => (0x3f7fbf, 0.9, Some([14.0, 4.0])),
                LineKind::Cutting => (RED, 1.4, Some([14.0, 4.0])),
                LineKind::Dimension => (0x2f7d4f, 1.0, None),
                LineKind::Smooth | LineKind::Hatch | LineKind::Thread => (0x7c8894, 0.8, None),
            };
            let p: Vec<_> = l.points.iter().map(|p| at(*p)).collect();
            let Some([on, off]) = dash else {
                self.line(cell, &p, color, width);
                continue;
            };
            for d in dashes(&p, on, off) {
                self.line(cell, &d, color, width);
            }
        }
        for a in &drawing.arrows {
            self.fill(cell, &a.map(at), 0x2f7d4f);
        }
        for t in &drawing.texts {
            let [x, y] = self.at(cell, at(t.at));
            let size = (t.height * scale) as f32 * 1.35;
            self.paper.no_stroke();
            self.paper.fill(Color::from_hex(match t.kind {
                LineKind::Dimension => 0x2f7d4f,
                _ => INK,
            }));
            self.paper.text_size(size);
            let up = size * 0.95;
            // Along the paper, or upwards.
            if (t.angle - FRAC_PI_2).abs() < 0.1 {
                let (w, _) = self.paper.measure_line(&t.text);
                self.paper.text_rotated(x - up, y - w / 2.0, &t.text, 1);
            } else {
                self.paper.text_centered(x, y - up, &t.text);
            }
        }
    }
}

/// A line as its dashes.
fn dashes(p: &[[f64; 2]], on: f64, off: f64) -> Vec<Vec<[f64; 2]>> {
    let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
    let (mut drawn, mut left) = (true, on);
    out.push(p.first().copied().into_iter().collect());
    for w in p.windows(2) {
        let long = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        let mut done = 0.0;
        while long - done > left {
            done += left;
            let t = done / long;
            let q = [0, 1].map(|k| w[0][k] + (w[1][k] - w[0][k]) * t);
            if drawn {
                out.last_mut().into_iter().for_each(|d| d.push(q));
            } else {
                out.push(vec![q]);
            }
            drawn = !drawn;
            left = if drawn { on } else { off };
        }
        left -= long - done;
        if drawn {
            out.last_mut().into_iter().for_each(|d| d.push(w[1]));
        }
    }
    out.retain(|d| d.len() > 1);
    out
}
