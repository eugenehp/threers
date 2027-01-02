use super::super::{FlatColors, FlatWeights};
use super::*;

const XY: [f64; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn near(a: f64, b: f64, by: f64) {
    assert!((a - b).abs() < by, "{a} is not {b}");
}

fn thick(v: f64) -> Vec<(String, f64)> {
    vec![("thick".to_string(), v)]
}

/// A plate 40 by 30 with one hole of 4 through it.
fn plate() -> Design {
    let mut d = Design::new(1e-3).unwrap();
    let outline = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
    let s = d.sketch("outline", &XY, &[outline], &[], &[]).unwrap();
    d.extrude("block", s, &"thick".into()).unwrap();
    // Holes go down from their sketch, which is over the plate.
    let over = [0.0, 0.0, 20.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let at = d.sketch("places", &over, &[], &[], &[[8.0, 10.0]]).unwrap();
    d.hole("hole", at, &4.0.into(), None).unwrap();
    d
}

#[test]
fn a_part_is_made_step_by_step() {
    let mut d = plate();
    assert_eq!(d.features(), ["outline", "block", "places", "hole"]);
    assert!(d.edges().is_err());
    let hole = std::f64::consts::PI * 4.0 * 5.0;
    near(
        d.rebuild(&thick(5.0)).unwrap().volume().unwrap(),
        6000.0 - hole,
        0.5,
    );
    // The hole three times in a row, and a cut from a circle.
    d.pattern("row", &[3], [1.0, 0.0, 0.0], &10.0.into(), &3.0.into())
        .unwrap();
    near(
        d.rebuild(&thick(5.0)).unwrap().volume().unwrap(),
        6000.0 - 3.0 * hole,
        1.0,
    );
    let c = d
        .sketch("ring", &XY, &[], &[[30.0, 22.0, 3.0]], &[])
        .unwrap();
    d.cut("pocket", c, &3.0.into(), &"thick".into()).unwrap();
    let pocket = std::f64::consts::PI * 9.0 * 2.0;
    let whole = 6000.0 - 3.0 * hole - pocket;
    near(
        d.rebuild(&thick(5.0)).unwrap().volume().unwrap(),
        whole,
        1.0,
    );
    // An upright edge at a corner, rounded.
    let edges = d.edges().unwrap();
    let upright = |e: &[f64; 6]| e[0] == 0.0 && e[1] == 0.0 && e[3] == 0.0 && e[4] == 0.0;
    let corner = edges.iter().position(upright).unwrap();
    d.fillet("round", &[corner], &2.0.into()).unwrap();
    let off = (4.0 - std::f64::consts::PI) * 5.0;
    near(
        d.rebuild(&thick(5.0)).unwrap().volume().unwrap(),
        whole - off,
        1.0,
    );
    // Left out, it is as before; and it is the same read again, thicker.
    d.suppress(7, true).unwrap();
    near(
        d.rebuild(&thick(5.0)).unwrap().volume().unwrap(),
        whole,
        1.0,
    );
    let mut again = Design::from_json(&d.to_json()).unwrap();
    let thicker = again.rebuild(&thick(10.0)).unwrap().volume().unwrap();
    near(thicker, 12000.0 - 6.0 * hole - pocket * 3.5, 2.0);
    assert!(d.fillet("no", &[999], &1.0.into()).is_err());
    assert!(d.extrude("no", 99, &1.0.into()).is_err());
    d.remove(7).unwrap();
    assert_eq!(d.features().len(), 7);
}

#[test]
fn parts_are_mated_and_drawn() {
    let (base, lid) = (
        Solid::cuboid([40.0, 30.0, 10.0]),
        Solid::cuboid([20.0, 20.0, 4.0]),
    );
    let mut a = FlatAssembly::new();
    let (b, l) = (a.add("base", &base), a.add("lid", &lid));
    a.fix(b, true).unwrap();
    a.place(l, [100.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]).unwrap();
    // The lid's underside on the base's top: the two planes face each
    // other, so the one under the lid looks down.
    let top = [0.0, 0.0, 5.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let under = [0.0, 0.0, -2.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0];
    let m = a.mate("on", "fastened", b, &top, l, &under).unwrap();
    assert!(a.mate("no", "glued", b, &top, l, &under).is_err());
    let s = a.solve(&[]).unwrap();
    assert_eq!((s.freedom, s.poses.len(), m), (0, 2, 0));
    near(s.poses[1][0], 0.0, 1e-6);
    near(s.poses[1][2], 7.0, 1e-6);
    assert!(a.clashes(1e-3).is_empty());
    assert_eq!(a.names(), ["base", "lid"]);
    assert_eq!(a.parts_list().len(), 2);
    // A slider instead lets it move, until it is held.
    let mut b2 = FlatAssembly::from_json(&a.to_json()).unwrap();
    assert_eq!(b2.solve(&[]).unwrap().freedom, 0);
    let mut c = FlatAssembly::new();
    let (b, l) = (c.add("base", &base), c.add("lid", &lid));
    c.fix(b, true).unwrap();
    let m = c.mate("slides", "slider", b, &top, l, &under).unwrap();
    assert_eq!(c.solve(&[]).unwrap().freedom, 1);
    c.hold(m, "z", &"lift".into()).unwrap();
    let s = c.solve(&[("lift".to_string(), 3.0)]).unwrap();
    assert_eq!(s.freedom, 0);
    near(s.poses[1][2], 10.0, 1e-6);
    assert!(c.hold(m, "w", &1.0.into()).is_err());

    let sheet = a.drawing([420.0, 297.0], false);
    let [lines, _] = sheet.counts();
    assert!(lines > 20, "{lines}");
    assert!(sheet.to_svg().contains("<svg") && sheet.to_dxf().contains("ENTITIES"));
    assert!(sheet.to_pdf().starts_with(b"%PDF"));
    assert!(base.drawing([297.0, 210.0], true).counts()[0] >= 12);
}

#[test]
fn sheet_metal_is_bent_and_laid_flat() {
    let mut d = Design::new(1e-3).unwrap();
    let outline = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
    let s = d.sketch("outline", &XY, &[outline], &[], &[]).unwrap();
    d.extrude("plate", s, &1.0.into()).unwrap();
    let flat = d.rebuild(&[]).unwrap();
    near(flat.volume().unwrap(), 1200.0, 1e-6);
    // The top edge along x at y = 0.
    let edges = d.edges().unwrap();
    let front = |e: &[f64; 6]| e[1] == 0.0 && e[4] == 0.0 && e[2] == 1.0 && e[5] == 1.0;
    let edge = edges.iter().position(front).unwrap();
    d.flange("wall", &[edge], &10.0.into(), &1.0.into(), None)
        .unwrap();
    let bent = d.rebuild(&[]).unwrap();
    assert!(bent.volume().unwrap() > 1200.0 + 300.0);
    let laid = (0..bent.face_count()).find_map(|f| bent.unfold(f, 0.4).ok());
    let laid = laid.expect("no face to lay it flat from");
    assert_eq!((laid.bends.len(), laid.thickness), (1, 1.0));
    near(laid.bends[0][5], 1.0, 1e-9);
    near(laid.bends[0][4].abs(), std::f64::consts::FRAC_PI_2, 1e-6);
    // As wide as the plate, and as long as it and the wall, less what the
    // bend saves.
    let (long, short) = (
        laid.size[0].max(laid.size[1]),
        laid.size[0].min(laid.size[1]),
    );
    near(short, 40.0, 1e-6);
    assert!(long > 41.0 && long < 43.0, "{long}");
    near(laid.area, long * short, 1.0);
    assert!(laid.outlines[0].len() >= 4 && laid.dxf.contains("ENTITIES"));
    assert!(flat.unfold(0, 2.0).is_err());
}

#[test]
fn a_part_gets_a_mould_and_paths() {
    let cup = Solid::cuboid([30.0, 30.0, 20.0]);
    let inside = Solid::cuboid([26.0, 26.0, 18.0])
        .moved([0.0, 0.0, -1.0])
        .unwrap();
    let cup = cup.subtract(&inside).unwrap();
    let m = cup.mould([0.0, 0.0, 1.0], 5.0, &[], &[]).unwrap();
    let all = m.cavity.volume().unwrap() + m.core.volume().unwrap() + cup.volume().unwrap();
    near(all, 40.0 * 40.0 * 30.0, 1.0);
    assert!(m.slides.is_empty());
    near(m.height, -10.0, 1e-6);

    // Upside down it is a pocket to mill.
    let block = Solid::cuboid([30.0, 30.0, 20.0]);
    let pocket = Solid::cuboid([20.0, 20.0, 10.0])
        .moved([0.0, 0.0, 5.0])
        .unwrap();
    let part = block.subtract(&pocket).unwrap();
    let mill = FlatMilling::new(&part, None).unwrap();
    assert_eq!(mill.bounds()[1], [15.0, 15.0, 10.0]);
    let rough = mill.rough(6.0, false, 2.5, 3.0).unwrap();
    let even = mill.adaptive(6.0, false, 5.0, 1.5).unwrap();
    let walls = mill.contour(6.0, false, 5.0).unwrap();
    let over = mill.parallel(6.0, true, 2.0, 0.0).unwrap();
    assert!(!rough.is_empty() && !even.is_empty() && !walls.is_empty() && !over.is_empty());
    // Over the pocket nothing goes under its floor, and it is reached.
    let low = |p: &Paths| {
        let inside = p
            .iter()
            .flatten()
            .filter(|q| q[0].abs() < 7.0 && q[1].abs() < 7.0);
        inside.map(|q| q[2]).fold(f64::MAX, f64::min)
    };
    assert!(
        low(&rough) < 0.5 && low(&even) < 0.5,
        "{} {}",
        low(&rough),
        low(&even)
    );
    assert!(
        low(&rough) > -1e-6 && low(&even) > -1e-6,
        "{} {}",
        low(&rough),
        low(&even)
    );
    assert!(mill.rough(0.0, false, 2.5, 3.0).is_err());
    let code = gcode(&rough, 600.0, Some(25.0)).unwrap();
    assert!(
        code.contains("G1") && code.contains("F600"),
        "{}",
        &code[..200.min(code.len())]
    );
    assert!(gcode(&rough, 0.0, None).is_err());
}

#[test]
fn a_mesh_is_painted() {
    // A strip of squares along x.
    let (mut positions, mut indices) = (Vec::new(), Vec::new());
    for i in 0..=10u32 {
        positions.extend([i as f32, 0.0, 0.0, i as f32, 1.0, 0.0]);
        if i < 10 {
            let a = i * 2;
            indices.extend([a, a + 2, a + 1, a + 1, a + 2, a + 3]);
        }
    }
    let mut paint = FlatColors::new(&positions, &indices, None).unwrap();
    paint
        .paint([0.0, 0.5, 0.0], 3.0, 1.0, [1.0, 0.0, 0.0])
        .unwrap();
    let c = paint.colors(&positions, &indices).unwrap();
    assert_eq!(c.len(), positions.len());
    // Red where the brush was, white far from it.
    assert!(c[1] < 0.3 && c[0] > 0.99, "{:?}", &c[..3]);
    assert_eq!(&c[c.len() - 3..], [1.0, 1.0, 1.0]);
    assert!(paint.paint([0.0; 3], 0.0, 1.0, [0.0; 3]).is_err());
    assert!(FlatColors::new(&positions, &indices, Some(&[0.0; 4])).is_err());

    // All of it follows joint 0; the far end is painted over to joint 1.
    let n = positions.len() / 3;
    let joints: Vec<u16> = (0..n).flat_map(|_| [0, 1, 0, 0]).collect();
    let weights: Vec<f32> = (0..n).flat_map(|_| [1.0, 0.0, 0.0, 0.0]).collect();
    let mut w = FlatWeights::new(&positions, &indices, &joints, &weights).unwrap();
    for _ in 0..8 {
        w.paint([10.0, 0.5, 0.0], 3.0, 1.0, 1, 1.0).unwrap();
    }
    let share = w.shares(1);
    assert!(share[n - 1] > 0.9 && share[0] == 0.0, "{share:?}");
    let (j, v) = w.weights(&positions, &indices).unwrap();
    assert_eq!((j.len(), v.len()), (n * 4, n * 4));
    let sum: f32 = v[v.len() - 4..].iter().sum();
    assert!((sum - 1.0).abs() < 1e-5);
    w.lock(1, true);
    w.smooth([10.0, 0.5, 0.0], 3.0, 1.0, 1).unwrap();
    assert_eq!(w.shares(1), share);
    assert!(FlatWeights::new(&positions, &indices, &joints[1..], &weights).is_err());
}

#[test]
fn a_design_is_shared() {
    let host = FlatHost::open("127.0.0.1:0", "word").unwrap();
    host.share("plate", &plate(), &thick(5.0)).unwrap();
    let at = host.address();
    assert!(FlatMeeting::join(&at, "other", "plate").is_err());
    let mut a = FlatMeeting::join(&at, "word", "plate").unwrap();
    let mut b = FlatMeeting::join(&at, "word", "plate").unwrap();
    assert_ne!(a.site(), b.site());
    assert_eq!(host.guests("plate"), 2);
    let before = b.rebuild().unwrap().volume().unwrap();
    // One adds a cut, and the other has it.
    let mut d = a.design();
    let c = d
        .sketch("ring", &XY, &[], &[[30.0, 22.0, 3.0]], &[])
        .unwrap();
    d.cut("pocket", c, &3.0.into(), &"thick".into()).unwrap();
    a.set_design(&d);
    a.sync().unwrap();
    assert!(b.wait(20.0).unwrap() > 0);
    assert_eq!(b.design().features().len(), 6);
    let after = b.rebuild().unwrap().volume().unwrap();
    near(before - after, std::f64::consts::PI * 9.0 * 2.0, 0.5);
    let saved = host.save("plate").unwrap();
    assert!(saved.contains("pocket") && host.resume("again", &saved).is_ok());
    assert!(b.wait(-1.0).is_err());
}

#[cfg(feature = "sealed")]
#[test]
fn a_design_is_shared_on_a_sealed_line() {
    let (host_secret, host_public) = new_key().unwrap();
    let (ann, ann_public) = new_key().unwrap();
    let (eve, _) = new_key().unwrap();
    assert_eq!(public_key(ann).unwrap(), ann_public);
    let host = FlatHost::open_sealed("127.0.0.1:0", "a long word", host_secret, &[ann_public]);
    let host = host.unwrap();
    host.share("plate", &plate(), &thick(5.0)).unwrap();
    let at = host.address();
    let a = FlatMeeting::join_sealed(&at, "a long word", "plate", ann, Some(host_public));
    let a = a.unwrap();
    assert_eq!(host.who("plate"), [(a.site(), ann_public)]);
    assert!(FlatMeeting::join_sealed(&at, "a long word", "plate", eve, None).is_err());
    assert!(FlatMeeting::join_sealed(&at, "another", "plate", ann, None).is_err());
    assert!(FlatMeeting::join(&at, "a long word", "plate").is_err());
}
