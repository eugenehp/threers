use super::*;
use crate::nurbs::V3;
use crate::params::Params;
use std::f64::consts::{FRAC_PI_2, PI};

fn outline(points: &[[f64; 2]]) -> Sketch {
    let mut s = Sketch::new();
    s.polygon(points);
    s
}

fn block(w: f64, d: f64, h: f64) -> Part {
    let mut part = History::new(1e-3);
    let s = outline(&[[0.0, 0.0], [w, 0.0], [w, d], [0.0, d]]);
    let s = part.add("", Feature::sketch(s, Frame::XY));
    part.add("", Feature::extrude(s, h));
    part.rebuild(&Params::new()).unwrap().clone()
}

/// A plate 60 × 40 × 12 with a hole of 10 through it at (20, 15), one corner
/// rounded.
fn plate(hole: f64) -> Part {
    let mut part = History::new(1e-3);
    let s = outline(&[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]]);
    let s = part.add("", Feature::sketch(s, Frame::XY));
    part.add("", Feature::extrude(s, 12.0));
    let mut spot = Sketch::new();
    spot.point([20.0, 15.0]);
    let spot = part.add("", Feature::sketch(spot, Frame::XY.offset(12.0)));
    part.add("", Feature::hole(spot, Hole::through(hole)));
    let made = part.rebuild(&Params::new()).unwrap();
    let e = edge(made, |a, b| {
        [a, b].iter().all(|p| p[0] == 60.0 && p[1] == 40.0)
    });
    let e = made.edge_ref(e).unwrap();
    part.add("", Feature::fillet(vec![e], 8.0));
    part.rebuild(&Params::new()).unwrap().clone()
}

/// The edge whose ends pass.
fn edge(p: &Part, is: impl Fn(V3, V3) -> bool) -> usize {
    let at = |v: usize| p.body.vertices()[v];
    let all = p.body.edges();
    let found = all.iter().position(|e| {
        let v = &e.vertices;
        is(at(v[0]), at(v[v.len() - 1])) && (e.closed || v[0] != v[v.len() - 1])
    });
    found.expect("an edge")
}

fn rim(p: &Part, z: f64) -> EdgeRef {
    let all = p.body.edges();
    let e = all
        .iter()
        .position(|e| e.closed && (p.body.vertices()[e.vertices[0]][2] - z).abs() < 1e-9);
    p.edge_ref(e.unwrap()).unwrap()
}

fn length(p: &[[f64; 2]]) -> f64 {
    p.windows(2)
        .map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]))
        .sum()
}

fn sum(p: &Projection, of: LineOf) -> f64 {
    let own = p.lines.iter().filter(|l| l.of == of);
    own.map(|l| length(&l.points)).sum()
}

const FINE: ProjectOptions = ProjectOptions {
    tolerance: 1e-3,
    cut: None,
};

#[track_caller]
fn close(a: f64, b: f64, within: f64) {
    assert!((a - b).abs() < within, "{a} for {b}");
}

#[test]
fn a_block_from_each_side() {
    let b = block(6.0, 4.0, 2.0);
    for (look, w, h) in [
        (Look::Front, 6.0, 2.0),
        (Look::Back, 6.0, 2.0),
        (Look::Left, 4.0, 2.0),
        (Look::Right, 4.0, 2.0),
        (Look::Top, 6.0, 4.0),
        (Look::Bottom, 6.0, 4.0),
    ] {
        let p = project(&[(&b).into()], &look.frame(), &FINE);
        // Its outline once, and nothing behind that is not under it.
        close(sum(&p, LineOf::Visible), 2.0 * (w + h), 1e-6);
        assert_eq!(sum(&p, LineOf::Hidden), 0.0, "{look:?}");
        let (lo, hi) = p.bounds.unwrap();
        close(hi[0] - lo[0], w, 1e-5);
        close(hi[1] - lo[1], h, 1e-5);
    }
    // From a corner, nine edges in front and three behind.
    let p = project(&[(&b).into()], &Look::Iso.frame(), &FINE);
    let short = (2.0f64 / 3.0).sqrt();
    close(sum(&p, LineOf::Visible), 3.0 * 12.0 * short, 1e-2);
    close(sum(&p, LineOf::Hidden), 12.0 * short, 1e-2);
}

#[test]
fn what_is_in_front_hides() {
    // A small block behind half of a large one.
    let (big, small) = (block(4.0, 1.0, 4.0), block(2.0, 1.0, 1.0));
    let behind = Shown {
        part: &small,
        pose: Pose::at([3.0, 5.0, 1.0]),
    };
    let p = project(&[(&big).into(), behind], &Look::Front.frame(), &FINE);
    close(sum(&p, LineOf::Visible), 16.0 + 1.0 + 1.0 + 1.0, 0.02);
    close(sum(&p, LineOf::Hidden), 1.0 + 1.0 + 1.0, 0.02);
    // Turned about, it is in front.
    let p = project(&[(&big).into(), behind], &Look::Back.frame(), &FINE);
    close(sum(&p, LineOf::Visible), 16.0 + 6.0 - 1.0, 0.02);
    close(sum(&p, LineOf::Hidden), 1.0, 0.02);
}

#[test]
fn a_hole_shows_as_a_circle_and_as_dashes() {
    let part = plate(10.0);
    let top = project(&[(&part).into()], &Look::Top.frame(), &FINE);
    let round: Vec<_> = top.lines.iter().filter_map(|l| l.round).collect();
    // The hole, once, and the rounded corner.
    assert_eq!(round.len(), 2, "{round:?}");
    let hole = round.iter().find(|r| (r.1 - 5.0).abs() < 1e-9).unwrap();
    close(hole.0[0], 20.0, 1e-9);
    close(hole.0[1], 15.0, 1e-9);
    assert!(round.iter().any(|r| (r.1 - 8.0).abs() < 1e-6));
    assert_eq!(sum(&top, LineOf::Hidden), 0.0);
    assert!(
        matches!(top.axes[..], [Axis::End { radius, hidden: false, .. }] if (radius - 5.0).abs() < 1e-9)
    );

    let front = project(&[(&part).into()], &Look::Front.frame(), &FINE);
    // The hole's two sides; where the round corner starts is no line.
    close(sum(&front, LineOf::Hidden), 2.0 * 12.0, 0.05);
    close(sum(&front, LineOf::Smooth), 0.0, 1e-9);
    close(sum(&front, LineOf::Visible), 2.0 * 72.0, 0.05);
    let Axis::Side {
        from,
        to,
        hidden: true,
    } = front.axes[0]
    else {
        panic!("{:?}", front.axes)
    };
    close(from[0], 20.0, 1e-9);
    close((to[1] - from[1]).abs(), 12.0, 1e-9);
}

#[test]
fn round_things_have_outlines() {
    let mut h = History::new(1e-3);
    let mut s = Sketch::new();
    let c = s.point([0.0, 0.0]);
    s.circle(c, 3.0);
    let s = h.add("", Feature::sketch(s, Frame::XY));
    h.add("", Feature::extrude(s, 10.0));
    let rod = h.rebuild(&Params::new()).unwrap().clone();
    // From the side, whichever, a box.
    for a in [0.0f64, 0.3, 1.1] {
        let look = Frame {
            origin: [0.0; 3],
            x: [a.cos(), a.sin(), 0.0],
            y: [0.0, 0.0, 1.0],
        };
        let p = project(&[(&rod).into()], &look, &FINE);
        close(sum(&p, LineOf::Visible), 2.0 * 16.0, 0.05);
        assert_eq!(sum(&p, LineOf::Hidden), 0.0);
        let (lo, hi) = p.bounds.unwrap();
        close(hi[0] - lo[0], 6.0, 2e-3);
    }
    // From above at a slant: one end whole, half of the other, two sides.
    let t = 0.6f64;
    let look = Frame {
        origin: [0.0; 3],
        x: [1.0, 0.0, 0.0],
        y: [0.0, t.sin(), t.cos()],
    };
    let p = project(&[(&rod).into()], &look, &FINE);
    let n = 20000;
    let oval: f64 = (0..n)
        .map(|i| {
            let a = (i as f64 + 0.5) * 2.0 * PI / n as f64;
            3.0 * a.sin().hypot(t.sin() * a.cos()) * 2.0 * PI / n as f64
        })
        .sum();
    close(
        sum(&p, LineOf::Visible),
        1.5 * oval + 2.0 * 10.0 * t.cos(),
        0.3,
    );
    close(sum(&p, LineOf::Hidden), 0.5 * oval, 0.3);
    // A ball is a circle from anywhere.
    let ball = Part {
        body: crate::brep::Body::sphere([1.0, 2.0, 3.0], 2.0),
        names: Vec::new(),
        threads: Vec::new(),
    };
    let p = project(&[(&ball).into()], &Look::Iso.frame(), &FINE);
    close(sum(&p, LineOf::Visible), 4.0 * PI, 0.05);
    assert!(sum(&p, LineOf::Hidden) < 0.05);
}

#[test]
fn a_section_is_hatched() {
    let part = plate(10.0);
    let plane = Frame {
        origin: [0.0, 15.0, 0.0],
        ..Look::Front.frame()
    };
    let cut = ProjectOptions {
        cut: Some(0.5),
        ..FINE
    };
    let p = project(&[(&part).into()], &plane, &cut);
    // Its outline, and the hole's two sides now to be seen.
    close(sum(&p, LineOf::Visible), 2.0 * 72.0 + 2.0 * 12.0, 0.1);
    let filled: f64 = p.hatch.iter().map(|h| length(h)).sum::<f64>() * 0.5;
    close(filled, 50.0 * 12.0, 6.0);
    for h in &p.hatch {
        let d = [h[1][0] - h[0][0], h[1][1] - h[0][1]];
        close(d[0], d[1], 1e-4);
        assert!(h.iter().all(|q| q[0] < 15.0 + 1e-3 || q[0] > 25.0 - 1e-3));
    }
    assert!(!p.axes[0].is_hidden() && p.axes.len() == 1);
    // A cut that misses leaves it whole, or nothing.
    let at = |y: f64| Frame {
        origin: [0.0, y, 0.0],
        ..Look::Front.frame()
    };
    let whole = project(&[(&part).into()], &at(-5.0), &cut);
    assert!(whole.hatch.is_empty());
    close(sum(&whole, LineOf::Visible), 144.0, 0.1);
    assert!(project(&[(&part).into()], &at(99.0), &cut).bounds.is_none());
}

fn texts(d: &Drawing) -> Vec<&str> {
    d.texts.iter().map(|t| t.text.as_str()).collect()
}

/// A sheet of the plate with a dimension of each kind.
fn sheet(part: &Part) -> (Sheet, [ViewId; 4]) {
    let mut s = Sheet::new([420.0, 297.0]);
    s.title = ["Title", "Drawn by", "Material", "Scale"]
        .map(|t| (t.to_string(), format!("{t} here")))
        .to_vec();
    let views = s.standard_views(&[part.into()], Angle::Third);
    let [front, _, top, _] = views;
    let find = |is: &dyn Fn(V3, V3) -> bool| part.edge_ref(edge(part, is)).unwrap();
    let left = find(&|a, b| a[0] == 0.0 && b[0] == 0.0 && a[2] == 12.0 && b[2] == 12.0);
    let bottom = find(&|a, b| a[1] == 0.0 && b[1] == 0.0 && a[2] == 12.0 && b[2] == 12.0);
    let right = find(&|a, b| a[0] == 60.0 && b[0] == 60.0 && a[2] == 12.0 && b[2] == 12.0);
    let corner = find(&|a, b| {
        a[2] == 12.0 && b[2] == 12.0 && (a[0] - b[0]).abs() > 7.0 && (a[1] - b[1]).abs() > 7.0
    });
    let high = find(&|a, b| a[0] == 0.0 && b[0] == 0.0 && a[1] == 0.0 && b[1] == 0.0);
    let hole = rim(part, 12.0);
    let of = |e: &EdgeRef| Spot::from(e.clone());
    for m in [
        Measure::Across {
            from: of(&left),
            to: of(&right),
            out: 20.0,
        },
        Measure::Across {
            from: of(&left),
            to: of(&hole),
            out: 10.0,
        },
        Measure::Up {
            from: of(&bottom),
            to: of(&hole),
            out: -10.0,
        },
        Measure::Apart {
            from: Spot::Corner(left.clone(), bottom.clone()),
            to: of(&hole),
            out: 5.0,
        },
        Measure::Diameter {
            of: hole.clone(),
            towards: 0.7,
            out: 12.0,
        },
        Measure::Radius {
            of: corner,
            towards: 0.8,
            out: 8.0,
        },
        Measure::Angle {
            a: left.clone(),
            b: bottom.clone(),
            out: 12.0,
        },
    ] {
        s.dimension(top, m);
    }
    s.dimension(
        front,
        Measure::Length {
            of: high,
            out: 10.0,
        },
    );
    let plane = Frame {
        origin: [0.0, 15.0, 0.0],
        ..Look::Front.frame()
    };
    s.section("A", plane, 1.0, [330.0, 60.0], Some(top));
    s.note(Note::Leader {
        view: top,
        part: 0,
        to: of(&hole),
        by: [30.0, 40.0],
        text: "3".into(),
        ringed: true,
    });
    s.tables.push(SheetTable {
        at: [300.0, 280.0],
        widths: vec![10.0, 60.0, 15.0],
        rows: vec![
            vec!["No".into(), "Name".into(), "Count".into()],
            vec!["3".into(), "Plate".into(), "1".into()],
        ],
    });
    (s, views)
}

#[test]
fn dimensions_follow_the_part() {
    let part = plate(10.0);
    let (mut s, [_, _, top, _]) = sheet(&part);
    let d = s.draw(&[(&part).into()]);
    assert_eq!(d.missing, vec![]);
    for t in [
        "60",
        "20",
        "15",
        "25",
        "⌀10",
        "R8",
        "90°",
        "12",
        "A–A (1:1)",
        "A",
        "3",
        "Plate",
    ] {
        assert!(texts(&d).contains(&t), "{t} in {:?}", texts(&d));
    }
    // All on the paper.
    let points = d.lines.iter().flat_map(|l| &l.points);
    for p in points
        .chain(d.arrows.iter().flatten())
        .chain(d.texts.iter().map(|t| &t.at))
    {
        assert!(
            p[0] > 0.0 && p[0] < 420.0 && p[1] > 0.0 && p[1] < 297.0,
            "{p:?}"
        );
    }
    // Another part of the same making.
    let d = s.draw(&[(&plate(14.0)).into()]);
    assert_eq!(d.missing, vec![]);
    assert!(texts(&d).contains(&"⌀14") && !texts(&d).contains(&"⌀10"));

    // In inches, with words.
    s.style.unit = (1.0 / 25.4, "in".into());
    let hole = rim(&part, 12.0);
    let id = s.dimension(
        top,
        Measure::Diameter {
            of: hole.clone(),
            towards: 0.0,
            out: 9.0,
        },
    );
    if let Some(Note::Dimension { text, .. }) = s.edit_note(id) {
        *text = "4× <> H7".into();
    }
    assert!(texts(&s.draw(&[(&part).into()])).contains(&"4× ⌀0.39 in H7"));
    // Another without the hole: only what was about it is missing.
    let gone = s.draw(&[(&block(60.0, 40.0, 12.0)).into()]);
    assert!(gone
        .missing
        .iter()
        .any(|m| m.0 == id && m.1.contains("gone")));
    assert!(texts(&gone).iter().any(|t| t.starts_with("2.36")));
}

#[test]
fn what_a_view_cannot_show_is_not_measured() {
    let part = plate(10.0);
    let mut s = Sheet::new([420.0, 297.0]);
    let [front, _, top, iso] = s.standard_views(&[(&part).into()], Angle::First);
    let find = |is: &dyn Fn(V3, V3) -> bool| part.edge_ref(edge(&part, is)).unwrap();
    let left = find(&|a, b| a[0] == 0.0 && b[0] == 0.0 && a[2] == 12.0 && b[2] == 12.0);
    let bottom = find(&|a, b| a[1] == 0.0 && b[1] == 0.0 && a[2] == 12.0 && b[2] == 12.0);
    let hole = rim(&part, 12.0);
    for (view, m, says) in [
        (
            iso,
            Measure::Length {
                of: left.clone(),
                out: 5.0,
            },
            "shortened",
        ),
        (
            front,
            Measure::Length {
                of: left.clone(),
                out: 5.0,
            },
            "shortened",
        ),
        (
            front,
            Measure::Diameter {
                of: hole.clone(),
                towards: 0.0,
                out: 5.0,
            },
            "square on",
        ),
        (
            top,
            Measure::Radius {
                of: left.clone(),
                towards: 0.0,
                out: 5.0,
            },
            "not round",
        ),
        (
            top,
            Measure::Length {
                of: hole.clone(),
                out: 5.0,
            },
            "not straight",
        ),
        (
            top,
            Measure::Across {
                from: bottom.clone().into(),
                to: hole.clone().into(),
                out: 5.0,
            },
            "not square",
        ),
        (
            top,
            Measure::Angle {
                a: left.clone(),
                b: left.clone(),
                out: 5.0,
            },
            "parallel",
        ),
    ] {
        let id = s.dimension(view, m.clone());
        let d = s.draw(&[(&part).into()]);
        assert!(
            matches!(&d.missing[..], [(i, why)] if *i == id && why.contains(says)),
            "{m:?} {:?}",
            d.missing
        );
        s.remove_note(id);
    }
    s.dimension(top, Measure::Length { of: left, out: 5.0 });
    s.remove_view(top);
    assert_eq!((s.notes().count(), s.views().count()), (0, 3));
}

#[test]
fn views_line_up_clear_of_each_other() {
    for (w, d, h) in [(6.0, 4.0, 2.0), (300.0, 20.0, 5.0), (1.0, 1.0, 40.0)] {
        for angle in [Angle::First, Angle::Third] {
            let part = block(w, d, h);
            let mut s = Sheet::new([297.0, 210.0]);
            s.title = vec![("Title".into(), "Block".into()); 5];
            let ids = s.standard_views(&[(&part).into()], angle);
            let v = ids.map(|i| s.views().find(|v| v.0 == i).unwrap().1.clone());
            assert_eq!(v[0].at[1], v[1].at[1]);
            assert_eq!(v[0].at[0], v[2].at[0]);
            assert_eq!(v[2].at[1] > v[0].at[1], angle == Angle::Third);
            // A usual scale.
            let k = v[0].scale.log10().rem_euclid(1.0);
            let usual = [0.0, 2f64.log10(), 5f64.log10(), 1.0];
            assert!(usual.iter().any(|u| (u - k).abs() < 1e-9), "{}", v[0].scale);
            let boxes: Vec<_> = v
                .iter()
                .map(|v| s.lay(v, &[(&part).into()]).map(|l| (l.lo, l.hi)).unwrap())
                .collect();
            for (i, a) in boxes.iter().enumerate() {
                assert!(a.0[0] > 10.0 && a.1[0] < 287.0 && a.1[1] < 200.0, "{a:?}");
                assert!(a.0[1] > 10.0 + 27.0, "{a:?}");
                for b in &boxes[..i] {
                    let clear = (0..2).any(|k| a.1[k] < b.0[k] || b.1[k] < a.0[k]);
                    assert!(clear, "{w} {d} {h} {angle:?} {a:?} {b:?}");
                }
            }
        }
    }
}

#[test]
fn it_is_written_three_ways() {
    let part = plate(10.0);
    let (s, _) = sheet(&part);
    let d = s.draw(&[(&part).into()]);
    let svg = crate::exporters::write_svg(&d.to_svg());
    assert!(svg.contains("420mm") && svg.contains("⌀10") && svg.contains("dasharray"));
    assert!(d.to_pdf().starts_with(b"%PDF"));
    let dxf = crate::exporters::write_dxf(&d.to_dxf());
    for s in ["%%c10", "90%%d", "A\\U+2013A", "DASHED", "CENTER", "HATCH"] {
        assert!(dxf.contains(s), "{s}");
    }
    let read = crate::loaders::parse_dxf(&dxf).unwrap().document;
    assert_eq!(read.layers[1..], d.to_dxf().layers[..]);
    use crate::exporters::DxfEntity;
    let scale = s.views().next().unwrap().1.scale;
    let round = |r: f64| {
        read.entities.iter().any(|e| match e {
            DxfEntity::Circle { layer, radius, .. } => {
                layer == "VISIBLE" && (radius - r * scale).abs() < 1e-6
            }
            _ => false,
        })
    };
    assert!(round(5.0));
    // The corner is an arc, a quarter, the right way round.
    let arc = read.entities.iter().find_map(|e| match e {
        DxfEntity::Arc {
            start_angle,
            end_angle,
            radius,
            ..
        } if (radius - 8.0 * scale).abs() < 1e-6 => Some((*start_angle, *end_angle)),
        _ => None,
    });
    let (a, b) = arc.unwrap();
    close(a, 0.0, 1e-3);
    close(b, 90.0, 1e-3);
}

#[test]
fn a_sheet_is_saved() {
    let part = plate(10.0);
    let (mut s, views) = sheet(&part);
    s.style.unit = (0.1, "cm".into());
    let extra = s.view(Look::Bottom, 1.0, [50.0, 50.0]);
    s.remove_view(extra);
    s.view(Look::Back, 0.5, [50.0, 50.0]);
    if let Some(v) = s.edit_view(views[3]) {
        v.smooth = true;
    }
    let src = s.to_json();
    let read = Sheet::from_json(&src).unwrap();
    assert_eq!(read, s);
    assert_eq!(read.draw(&[(&part).into()]), s.draw(&[(&part).into()]));
    for (from, to, says) in [
        ("\"version\":1", "\"version\":7", "version 7"),
        ("\"diameter\"", "\"girth\"", "girth"),
        ("\"decimals\":2", "\"decimals\":99999", "99999"),
        ("\"view\":2", "\"view\":77", "77"),
    ] {
        assert!(src.contains(from), "{from}");
        let e = Sheet::from_json(&src.replacen(from, to, 1)).unwrap_err();
        assert!(e.0.contains(says), "{e}");
    }
}

#[test]
fn an_assembly_on_a_sheet() {
    let (base, lid) = (block(40.0, 30.0, 10.0), block(40.0, 30.0, 4.0));
    let mut a = Assembly::new();
    let b = a.add("base", base);
    let l = a.add("lid", lid.clone());
    a.add("lid", lid);
    a.set_pose(l, Pose::turned([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], 0.0));
    let third = a.components().last().unwrap().0;
    a.set_pose(
        third,
        Pose::turned([40.0, 0.0, 14.0], [0.0, 0.0, 1.0], FRAC_PI_2),
    );
    assert_eq!(a.parts_list(), vec![("base".into(), 1), ("lid".into(), 2)]);
    let mut s = Sheet::new([420.0, 297.0]);
    let [front, ..] = s.standard_views(&a.shown(), Angle::Third);
    // From the base's floor to the lid's top.
    let face = |c: ComponentId, z: f64| {
        let p = a.part(c).unwrap();
        let f = (0..p.names.len()).find(|&f| {
            let f = p.face_frame(f).unwrap();
            f.normal()[2].abs() > 0.9 && (f.origin[2] - z).abs() < 1e-9
        });
        p.face_ref(f.unwrap()).unwrap()
    };
    let measure = Measure::Up {
        from: face(b, 0.0).into(),
        to: face(l, 4.0).into(),
        out: 10.0,
    };
    s.note(Note::Dimension {
        view: front,
        parts: [0, 1],
        measure,
        text: "<>".into(),
    });
    let d = s.draw(&a.shown());
    assert_eq!(d.missing, vec![]);
    assert!(texts(&d).contains(&"14"), "{:?}", texts(&d));
}
#[test]
fn a_part_with_much_on_it_is_drawn_cleanly() {
    // A rounded flange with a boss, bored, drilled across, and four holes.
    let mut h = History::new(1e-3);
    let s = h.add(
        "",
        Feature::sketch(
            outline(&[[0.0, 0.0], [80.0, 0.0], [80.0, 50.0], [0.0, 50.0]]),
            Frame::XY,
        ),
    );
    h.add("", Feature::extrude(s, 10.0));
    let made = h.rebuild(&Params::new()).unwrap();
    let up: Vec<EdgeRef> = (0..made.body.edges().len())
        .filter(|&e| {
            let v = &made.body.edges()[e].vertices;
            let p = |i: usize| made.body.vertices()[v[i]];
            (p(0)[2] - p(v.len() - 1)[2]).abs() > 1.0
        })
        .map(|e| made.edge_ref(e).unwrap())
        .collect();
    h.add("", Feature::fillet(up, 10.0));
    let mut sk = Sketch::new();
    let c = sk.point([40.0, 25.0]);
    sk.circle(c, 14.0);
    let sk = h.add("", Feature::sketch(sk, Frame::XY.offset(10.0)));
    let mut boss = Feature::extrude(sk, 25.0);
    if let Feature::Extrude { combine, .. } = &mut boss {
        *combine = Combine::Add;
    }
    h.add("", boss);
    let mut spot = Sketch::new();
    spot.point([40.0, 25.0]);
    let spot = h.add("", Feature::sketch(spot, Frame::XY.offset(35.0)));
    h.add("", Feature::hole(spot, Hole::through(16.0)));
    let mut spot = Sketch::new();
    for p in [[10.0, 10.0], [70.0, 10.0], [70.0, 40.0], [10.0, 40.0]] {
        spot.point(p);
    }
    let spot = h.add("", Feature::sketch(spot, Frame::XY.offset(10.0)));
    h.add("", Feature::hole(spot, Hole::through(7.0)));
    let mut side = Sketch::new();
    side.point([40.0, 24.0]);
    let side = h.add("", Feature::sketch(side, Frame::XZ.offset(0.0)));
    h.add("", Feature::hole(side, Hole::through(9.0)));
    let made = h.rebuild(&Params::new()).unwrap().clone();
    let views = [Look::Front, Look::Top, Look::Right].map(|l| {
        let p = project(
            &[(&made).into()],
            &l.frame(),
            &ProjectOptions {
                tolerance: 0.01,
                cut: None,
            },
        );
        let count = |of| p.lines.iter().filter(|l| l.of == of).count();
        let axes = p.axes.iter().filter(|a| !a.is_hidden()).count();
        (
            count(LineOf::Visible),
            count(LineOf::Hidden),
            p.axes.len(),
            axes,
        )
    });
    let [front, top, side] = views;
    // The flange's two sides, its top and bottom in three pieces each for the
    // corners, the boss's three and the cross hole. The hole's own middle is
    // seen, and the boss's.
    assert_eq!((front.0, front.3), (12, 2));
    // Four sides, four corners, six circles.
    assert_eq!((top.0, top.1), (14, 4));
    // The cross hole is one on each side of the bore.
    assert_eq!((top.2, top.3), (7, 5));
    assert!(side.0 <= 20 && side.1 <= 20, "{side:?}");
}

// Details and tolerance frames.

/// The plate on a sheet, with a detail of its hole.
fn detailed(hole: f64) -> (Part, Sheet, ViewId, ViewId) {
    let part = plate(hole);
    let mut s = Sheet::new([297.0, 210.0]);
    let top = s.view(Look::Top, 1.0, [90.0, 120.0]);
    let of = Place::Edge(rim(&part, 12.0));
    let d = s.detail("A", top, of, 9.0, 4.0, [220.0, 120.0]);
    (part, s, top, d)
}

#[test]
fn a_detail_is_the_same_thing_larger() {
    let (part, mut s, top, d) = detailed(10.0);
    let edge_of = |z| rim(&part, z);
    s.dimension(
        d,
        Measure::Diameter {
            of: edge_of(12.0),
            towards: 0.8,
            out: 25.0,
        },
    );
    let wide = s.dimension(
        d,
        Measure::Length {
            of: part
                .edge_ref(edge(&part, |a, b| {
                    [a, b].iter().all(|p| p[1] == 0.0 && p[2] == 12.0)
                }))
                .unwrap(),
            out: 5.0,
        },
    );
    let got = s.draw(&[(&part).into()]);
    assert!(got.unseen.is_empty());
    // The true size, not four times that; and an edge that is not in it.
    assert!(got.texts.iter().any(|t| t.text == "⌀10"));
    assert_eq!(got.missing.len(), 1);
    assert_eq!(got.missing[0].0, wide);
    assert!(got.texts.iter().any(|t| t.text == "A (4:1)"));
    assert_eq!(got.texts.iter().filter(|t| t.text == "A").count(), 1);
    // The hole at 20 there and at 5 here, each within its own circle.
    let rings = |r: f64| {
        let own = got.lines.iter().filter_map(|l| l.round);
        own.filter(|c| (c.1 - r).abs() < 1e-6).map(|c| c.0).next()
    };
    // The plate is 60 by 40, its hole at (20, 15).
    let there = [90.0 - 30.0 + 20.0, 120.0 - 20.0 + 15.0];
    for (r, at) in [
        (5.0, there),
        (9.0, there),
        (20.0, [220.0, 120.0]),
        (36.0, [220.0, 120.0]),
    ] {
        let c = rings(r).unwrap_or_else(|| panic!("{r}"));
        close(c[0], at[0], 1e-6);
        close(c[1], at[1], 1e-6);
    }
    for l in got.lines.iter().filter(|l| l.kind == LineKind::Visible) {
        for p in l.points.iter().filter(|p| p[0] > 160.0) {
            assert!((p[0] - 220.0).hypot(p[1] - 120.0) < 36.0 + 1e-6);
        }
    }

    // It follows the part, and what it is of can go.
    let large = plate(14.0);
    let got = s.draw(&[(&large).into()]);
    assert!(got.texts.iter().any(|t| t.text == "⌀14"));
    let again = s.detail("B", d, Place::Edge(edge_of(12.0)), 1.0, 10.0, [100.0, 50.0]);
    assert_eq!(s.draw(&[(&part).into()]).unseen[0].0, again);
    s.remove_view(top);
    assert_eq!(s.draw(&[(&part).into()]).unseen.len(), 2);
}

#[test]
fn a_detail_cuts_edges_and_hatching_at_its_circle() {
    let part = plate(10.0);
    let mut s = Sheet::new([297.0, 210.0]);
    let through = Frame {
        origin: [0.0, 15.0, 0.0],
        x: [1.0, 0.0, 0.0],
        y: [0.0, 0.0, 1.0],
    };
    let cut = s.section("C", through, 1.0, [90.0, 120.0], None);
    let corner = Place::Frame(Frame {
        origin: [60.0, 15.0, 12.0],
        ..Frame::XY
    });
    s.detail("A", cut, corner, 5.0, 5.0, [220.0, 120.0]);
    let got = s.draw(&[(&part).into()]);
    let own = |k: LineKind| {
        let own = got
            .lines
            .iter()
            .filter(move |l| l.kind == k && l.points[0][0] > 160.0);
        own.map(|l| length(&l.points)).sum::<f64>()
    };
    // Two edges from the corner out to the circle.
    close(own(LineKind::Visible), 50.0, 0.1);
    // A quarter of the circle, hatched 2.5 apart.
    let area = std::f64::consts::PI * 625.0 / 4.0;
    close(own(LineKind::Hatch) * 2.5, area, 0.06 * area);
}

#[test]
fn tolerances_and_what_they_are_from() {
    let (part, mut s, top, _) = detailed(10.0);
    let on = |x: f64| {
        let e = edge(&part, |a, b| {
            [a, b].iter().all(|p| p[0] == x && p[2] == 12.0)
        });
        Spot::At(Place::Edge(part.edge_ref(e).unwrap()))
    };
    s.note(Note::Datum {
        view: top,
        part: 0,
        on: on(0.0),
        by: [-14.0, 0.0],
        name: "A".into(),
    });
    let place = Tolerance::new(Characteristic::Position, 0.1).around();
    let frames = vec![
        place
            .at(Condition::Most)
            .datum("A")
            .datum_at("B", Condition::Least),
        Tolerance::new(Characteristic::Perpendicularity, 0.05).datum("A"),
    ];
    let n = s.note(Note::Tolerance {
        view: top,
        part: 0,
        to: Place::Edge(rim(&part, 12.0)).into(),
        by: [30.0, 40.0],
        frames,
    });
    let got = s.draw(&[(&part).into()]);
    assert!(got.missing.is_empty(), "{:?}", got.missing);
    for (text, times) in [
        ("⌀0.1", 1),
        ("0.05", 1),
        ("A", 4),
        ("B", 1),
        ("M", 1),
        ("L", 1),
    ] {
        let n = got.texts.iter().filter(|t| t.text == text).count();
        assert_eq!(n, times, "{text}");
    }
    // The arrow is on the hole's rim, the hole being at (80, 115).
    let tip = got.arrows.iter().map(|a| a[0]);
    let off = tip.map(|t| ((t[0] - 80.0).hypot(t[1] - 115.0) - 5.0).abs());
    assert!(off.fold(f64::MAX, f64::min) < 1e-6);
    // The rows start level, one under the other.
    let at = |text: &str| got.texts.iter().find(|t| t.text == text).unwrap().at;
    close(at("⌀0.1")[1] - at("0.05")[1], 2.0 * s.lettering, 1e-9);

    let src = s.to_json();
    let read = Sheet::from_json(&src).unwrap();
    assert_eq!(read, s);
    assert!(Sheet::from_json(&src.replace("\"position\"", "\"poise\"")).is_err());

    // What means nothing is not drawn, and says so.
    let one = |t: Characteristic| Tolerance::new(t, 0.1);
    for (t, says) in [
        (one(Characteristic::Flatness).datum("A"), "from nothing"),
        (one(Characteristic::Parallelism), "from a datum"),
        (one(Characteristic::Flatness).around(), "no round zone"),
        (one(Characteristic::Circularity).at(Condition::Most), "size"),
        (
            one(Characteristic::Position).datum("A").datum("A"),
            "says nothing",
        ),
        (Tolerance::new(Characteristic::Flatness, 0.0), "0 wide"),
        (
            Tolerance::new(Characteristic::Flatness, 1e-7),
            "as many places",
        ),
    ] {
        if let Some(Note::Tolerance { frames, .. }) = s.edit_note(n) {
            *frames = vec![t];
        }
        let got = s.draw(&[(&part).into()]);
        assert!(
            got.missing.len() == 1 && got.missing[0].1.contains(says),
            "{:?}",
            got.missing
        );
    }
}

#[test]
fn holes_are_found_and_listed() {
    let mut h = History::new(1e-3);
    let s = outline(&[[0.0, 0.0], [80.0, 0.0], [80.0, 50.0], [0.0, 50.0]]);
    let s = h.add("", Feature::sketch(s, Frame::XY));
    h.add("", Feature::extrude(s, 20.0));
    let mut drill = |points: &[[f64; 2]], hole: Hole| {
        let mut s = Sketch::new();
        points.iter().for_each(|p| {
            s.point(*p);
        });
        let s = h.add("", Feature::sketch(s, Frame::XY.offset(20.0)));
        h.add("", Feature::hole(s, hole));
    };
    drill(&[[10.0, 10.0], [10.0, 40.0]], Hole::through(6.0));
    drill(&[[30.0, 25.0]], Hole::through(6.0).counterbore(11.0, 5.0));
    drill(&[[50.0, 25.0]], Hole::blind(8.0, 12.0));
    drill(
        &[[70.0, 10.0]],
        Hole::through(5.0).countersink(10.0, FRAC_PI_2),
    );
    // A slot is none.
    let mut slot = Sketch::new();
    let p = [[60.0, 38.0], [70.0, 38.0], [70.0, 44.0], [60.0, 44.0]].map(|p| slot.point(p));
    let c = [[70.0, 41.0], [60.0, 41.0]].map(|p| slot.point(p));
    slot.line(p[0], p[1]);
    slot.arc(c[0], p[1], p[2]);
    slot.line(p[2], p[3]);
    slot.arc(c[1], p[3], p[0]);
    let slot = h.add("", Feature::sketch(slot, Frame::XY));
    h.add("", Feature::cut(slot, 0.0, 20.0));
    let part = h.rebuild(&Params::new()).unwrap().clone();
    let all = holes(&part, 1e-3);
    let style = DimensionStyle::default();
    let mut says: Vec<String> = all.iter().map(|h| h.says(&style)).collect();
    says.sort();
    assert_eq!(
        says,
        [
            "⌀5 through, ⌀10 × 90°",
            "⌀6 through",
            "⌀6 through",
            "⌀6 through, ⌀11 × 5 deep",
            "⌀8 × 12 deep",
        ]
    );
    assert!(all
        .iter()
        .filter(|h| h.steps.len() == 2)
        .all(|h| h.axis[2] > 0.5));

    let mut sheet = Sheet::new([420.0, 297.0]);
    let [_, _, top, _] = sheet.standard_views(&[(&part).into()], Angle::First);
    let corner = Frame::XY;
    sheet.note(Note::Holes {
        view: top,
        part: 0,
        from: Spot::At(Place::Frame(corner)),
        at: [20.0, 280.0],
    });
    let d = sheet.draw(&[(&part).into()]);
    assert!(d.missing.is_empty(), "{:?}", d.missing);
    let t = texts(&d);
    for name in ["A1", "B1", "B2", "C1", "D1"] {
        assert_eq!(t.iter().filter(|t| **t == name).count(), 2, "{name} {t:?}");
    }
    let k = t.iter().rposition(|t| *t == "B2").unwrap();
    assert_eq!(&t[k..k + 4], ["B2", "10", "40", "⌀6 through"]);
    let again = Sheet::from_json(&sheet.to_json()).unwrap();
    assert_eq!(again, sheet);
}

#[test]
fn welds_and_finishes_are_marked() {
    let part = plate(10.0);
    let (mut s, [front, _, top, _]) = sheet(&part);
    let corner = || Spot::At(Place::Frame(Frame::XY));
    let weld = |near, far| Weld {
        near,
        far,
        round: true,
        site: true,
        process: "135".into(),
    };
    let one = s.note(Note::Weld {
        view: front,
        part: 0,
        to: corner(),
        by: [-12.0, 14.0],
        weld: weld(Some(Bead::new(WeldKind::Fillet, "a5")), None),
    });
    s.note(Note::Weld {
        view: front,
        part: 0,
        to: corner(),
        by: [14.0, -14.0],
        weld: weld(
            Some(Bead::new(WeldKind::V, "8")),
            Some(Bead::new(WeldKind::Back, "")),
        ),
    });
    for (by, removal) in [
        ([0.0, 0.0], Removal::Needed),
        ([9.0, 12.0], Removal::Barred),
    ] {
        s.note(Note::Finish {
            view: top,
            part: 0,
            on: Spot::At(Place::Edge(rim(&part, 12.0))),
            by,
            finish: Finish {
                removal,
                says: "Ra 1.6".into(),
                lay: "M".into(),
                round: false,
            },
        });
    }
    let d = s.draw(&[(&part).into()]);
    assert!(d.missing.is_empty(), "{:?}", d.missing);
    let t = texts(&d);
    for (says, n) in [("a5", 1), ("135", 2), ("Ra 1.6", 2), ("M", 2)] {
        assert_eq!(t.iter().filter(|t| **t == says).count(), n, "{says}");
    }
    assert_eq!(Sheet::from_json(&s.to_json()).unwrap(), s);
    if let Some(Note::Weld { weld, .. }) = s.edit_note(one) {
        weld.near = None;
    }
    assert_eq!(s.draw(&[(&part).into()]).missing.len(), 1);
}
