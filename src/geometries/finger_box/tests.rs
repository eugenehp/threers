use super::*;

fn lift() -> FingerBoxLid {
    FingerBoxLid::LiftOff {
        height: 24.0,
        clearance: 0.4,
    }
}

/// Boxes covering both shapes, every lid, dividers one way, both ways and
/// none, handles and the notch, thick boards on a small box and thin ones on
/// a big one.
fn designs() -> Vec<FingerBox> {
    let lids = [
        FingerBoxLid::Open,
        FingerBoxLid::Closed,
        lift(),
        FingerBoxLid::Inset { clearance: 0.5 },
        FingerBoxLid::Sliding { clearance: 0.4 },
    ];
    let mut out = Vec::new();
    for shape in [
        FingerBoxShape::Square,
        FingerBoxShape::Rounded { radius: 22.0 },
    ] {
        for lid in lids {
            for (rows, columns) in [(0, 0), (1, 0), (0, 2), (2, 3)] {
                for (handles, notch) in [(false, false), (true, true)] {
                    for (width, depth, height, thickness, finger) in [
                        (160.0, 110.0, 70.0, 4.0, 12.0),
                        (90.0, 64.0, 40.0, 6.0, 9.5),
                        (420.0, 300.0, 180.0, 3.0, 15.0),
                    ] {
                        for divider_height in [0.6, 1.0] {
                            out.push(FingerBox {
                                width,
                                depth,
                                height,
                                thickness,
                                finger,
                                shape,
                                lid,
                                rows,
                                columns,
                                divider_height,
                                handles,
                                notch,
                                ..FingerBox::default()
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

/// Points spread through a cuboid, off every grid a joint could sit on.
fn samples(min: [f64; 3], max: [f64; 3]) -> impl Iterator<Item = [f64; 3]> {
    const N: usize = 7;
    // Irrational offsets: no sample lands on a cell boundary.
    let f = |k: usize, o: f64| (k as f64 + 0.5 + o) / (N as f64 + 1.0);
    (0..N * N * N).map(move |i| {
        let (a, b, c) = (i % N, (i / N) % N, i / (N * N));
        [
            min[0] + (max[0] - min[0]) * f(a, 0.1234),
            min[1] + (max[1] - min[1]) * f(b, 0.2718),
            min[2] + (max[2] - min[2]) * f(c, 0.3141),
        ]
    })
}

#[test]
fn every_overlap_has_exactly_one_owner() {
    for b in designs() {
        let solved = solve_slabs(&b.design().slabs);
        let parts = &solved.parts;
        for i in 0..parts.len() {
            for j in i + 1..parts.len() {
                let Some((lo, hi)) = intersect(parts[i].slab.bounds(), parts[j].slab.bounds())
                else {
                    continue;
                };
                // A corner block belongs to a third board, so count them all.
                for p in samples(lo, hi) {
                    let owners: Vec<&str> = parts
                        .iter()
                        .filter(|q| q.contains(p))
                        .map(|q| q.slab.name.as_str())
                        .collect();
                    assert_eq!(
                        owners.len(),
                        1,
                        "{b:?}: at {p:?} in {} x {}, kept by {owners:?}",
                        parts[i].slab.name,
                        parts[j].slab.name
                    );
                }
            }
        }
    }
}

#[test]
fn every_part_is_one_piece() {
    // Every third design: solving plans the assembly too, slow in debug.
    for b in designs().into_iter().step_by(3) {
        let solved = b.solve();
        // Notes about settings that gave way are fine; broken parts are not.
        let broken: Vec<_> = solved
            .warnings
            .iter()
            .filter(|w| {
                w.contains("pieces") || w.contains("nothing is left") || w.contains("overlap")
            })
            .collect();
        assert!(broken.is_empty(), "{b:?}: {broken:?}");
        for p in &solved.parts {
            assert_eq!(p.regions.len(), 1, "{b:?}: {}", p.name);
        }
    }
}

#[test]
fn finger_counts_are_odd_and_narrow_on_short_joints() {
    for (len, fw) in [
        (100.0, 10.0),
        (99.0, 10.0),
        (30.0, 12.0),
        (7.0, 12.0),
        (4.0, 12.0),
        (1.0, 5.0),
    ] {
        let n = finger_count(len, fw);
        assert_eq!(n % 2, 1, "{len} {fw}");
        assert!(
            len / n as f64 >= MIN_FINGER_LENGTH.min(len) - 1e-9,
            "{len} {fw}: {n}"
        );
    }
    assert_eq!(finger_count(100.0, 10.0), 9);
    // Too short for one 12 mm finger, long enough for three narrow ones.
    assert_eq!(finger_count(7.0, 12.0), 3);
    assert_eq!(finger_count(4.0, 12.0), 1);
}

#[test]
fn walls_interlock() {
    let solved = FingerBox::default().solve();
    let find = |n: &str| solved.parts.iter().find(|p| p.name == n).unwrap();
    // A wall with fingers has many more corners than its rectangle.
    assert!(find("front").regions[0].outer.len() > 20);
    // The bottom keeps its corners: its box is the whole footprint.
    let b = bounds2(&find("bottom").regions);
    assert!((b[1][0] - b[0][0] - 160.0).abs() < 1e-6);
    assert!((b[1][1] - b[0][1] - 110.0).abs() < 1e-6);
}

#[test]
fn a_lid_that_rests_on_the_walls_is_not_joined_to_them() {
    for shape in [
        FingerBoxShape::Square,
        FingerBoxShape::Rounded { radius: 20.0 },
    ] {
        let b = FingerBox {
            shape,
            lid: FingerBoxLid::LiftOff {
                height: 20.0,
                clearance: 0.0,
            },
            ..FingerBox::default()
        };
        let design = b.design();
        let solved = solve_slabs(&design.slabs);
        let slabs = &design.slabs.slabs;
        for c in &solved.cells {
            for (k, s) in slabs.iter().enumerate() {
                if k == c.owner || intersect((c.min, c.max), s.bounds()).is_none() {
                    continue;
                }
                let owner = &slabs[c.owner];
                assert_eq!(
                    owner.group == SlabGroup::Lid,
                    s.group == SlabGroup::Lid,
                    "{} cuts into {}",
                    owner.name,
                    s.name
                );
            }
        }
    }
}

#[test]
fn dividers_go_through_slots_and_cross_by_halving() {
    let b = FingerBox {
        rows: 1,
        columns: 1,
        ..FingerBox::default()
    };
    let solved = solve_slabs(&b.design().slabs);
    let find = |n: &str| solved.parts.iter().find(|p| p.slab.name == n).unwrap();
    // The dividers' tabs leave slots inside the bottom and the walls: holes.
    assert!(!find("bottom").regions[0].holes.is_empty());
    assert!(!find("left").regions[0].holes.is_empty());
    assert!(!find("front").regions[0].holes.is_empty());
    // Where the two cross, each is slotted halfway: one from the top, one
    // from below. Sample either side of mid-height there.
    let across = find("divider 1 (across)");
    let along = find("divider 1 (along)");
    let x = 0.5 * (along.slab.min[0] + along.slab.max[0]);
    let z = 0.5 * (across.slab.min[2] + across.slab.max[2]);
    let (y0, y1) = (b.thickness, across.slab.max[1]);
    let low = [x, y0 + 0.25 * (y1 - y0), z];
    let high = [x, y0 + 0.75 * (y1 - y0), z];
    assert!(across.contains(low) && !along.contains(low));
    assert!(along.contains(high) && !across.contains(high));
}

#[test]
fn a_rounded_box_is_one_strip_with_slots_and_a_comb() {
    let b = FingerBox {
        shape: FingerBoxShape::Rounded { radius: 25.0 },
        lid: FingerBoxLid::Closed,
        rows: 1,
        columns: 1,
        ..FingerBox::default()
    };
    let solved = b.solve();
    assert!(solved.warnings.is_empty(), "{:?}", solved.warnings);
    let strip = solved
        .parts
        .iter()
        .find(|p| p.name == "wall strip")
        .unwrap();
    let Placement::Wrapped(w) = &strip.place else {
        panic!("the wall is not bent");
    };
    // As long as the way round plus the comb, as tall as the box.
    let bb = bounds2(&strip.regions);
    // To the polygon booleans' grid, a sixty-fifth of a micrometre.
    assert!(
        (bb[1][0] - bb[0][0] - w.length()).abs() < 1e-4,
        "{bb:?} {}",
        w.length()
    );
    assert!((bb[1][1] - bb[0][1] - 70.0).abs() < 1e-6);
    // Slots for the floor, the top and the dividers' tabs.
    assert!(
        strip.regions[0].holes.len() >= 8,
        "{}",
        strip.regions[0].holes.len()
    );
    // Hinge cuts at all four corners, and only there.
    assert!(!strip.lines.is_empty());
    let arcs = w.arc_starts();
    for q in strip.lines.iter().flatten() {
        let near = arcs
            .iter()
            .any(|&a| q[0] >= a - 0.5 && q[0] <= a + w.arc_length() + 0.5);
        assert!(near, "hinge cut at {} outside every corner", q[0]);
    }
    // The bent strip's outside sits on the box's outline.
    for x in [0.0, 30.0, w.arc_starts()[1] + 0.5 * w.arc_length()] {
        let p = w.world(x, 10.0, 0.0);
        let corner = [
            (p[0].abs() - (w.hw - w.radius)).max(0.0),
            (p[2].abs() - (w.hd - w.radius)).max(0.0),
        ];
        let edge = if corner[0] > 0.0 && corner[1] > 0.0 {
            corner[0].hypot(corner[1]) - w.radius
        } else {
            (p[0].abs() - w.hw).max(p[2].abs() - w.hd)
        };
        assert!(edge.abs() < 1e-6, "{x}: {p:?} off the outline by {edge}");
    }
}

#[test]
fn the_hinge_gets_more_lines_and_thinner_webs_for_a_tighter_bend() {
    let plan = |r: f64| plan_hinge(&HingeInput::new(r, std::f64::consts::FRAC_PI_2, 3.0, 60.0));
    let (gentle, tight) = (plan(60.0), plan(15.0));
    assert!(gentle.holds && tight.holds, "{gentle:?} {tight:?}");
    assert!(tight.web < gentle.web, "{} {}", tight.web, gentle.web);
    // The webs, not the radius, set how many lines a quarter turn takes:
    // thinner webs twist further, so a tight bend needs no more of them.
    assert!(
        tight.lines <= gentle.lines,
        "{} {}",
        tight.lines,
        gentle.lines
    );
    // The first and last lines at the ends of the bend.
    let xs: Vec<f64> = tight
        .cuts
        .iter()
        .filter(|c| c.len() == 2)
        .map(|c| c[0][0])
        .collect();
    assert!(xs.iter().any(|&x| x.abs() < 1e-9));
    assert!(xs.iter().any(|&x| (x - tight.length).abs() < 1e-9));
    // Too tight for the wood: says so, and how tight it can go.
    let too = plan(1.0);
    assert!(!too.holds);
    assert!(
        too.min_radius > 1.0 && too.min_radius < 15.0,
        "{}",
        too.min_radius
    );
    // An estimate (lines come in whole numbers): a little above it holds.
    assert!(plan(too.min_radius * 1.2).holds);
    // Each web twists within the wood's shear, with the safety to spare.
    let per_web = (std::f64::consts::FRAC_PI_2 / (tight.lines - 1) as f64).to_degrees();
    assert!(
        per_web * HINGE_SAFETY <= tight.twist + 1e-9,
        "{per_web} {}",
        tight.twist
    );
}

#[test]
fn hinge_cuts_stay_off_the_edges_and_stagger() {
    let i = HingeInput::new(30.0, std::f64::consts::FRAC_PI_2, 4.0, 70.0);
    let plan = plan_hinge(&i);
    let lines: Vec<&Vec<[f64; 2]>> = plan.cuts.iter().filter(|c| c.len() == 2).collect();
    for c in &lines {
        assert!(c[0][1] >= i.edge - 1e-9 && c[1][1] <= i.height - i.edge + 1e-9);
        assert!(c[1][1] - c[0][1] >= plan.bridge - 1e-9);
    }
    // Neighbouring lines' bridges fall in each other's cuts: at a bridge of
    // line 0, line 1 is cut.
    let at = |x: f64, y: f64| {
        lines
            .iter()
            .any(|c| (c[0][0] - x).abs() < 1e-9 && y > c[0][1] && y < c[1][1])
    };
    let bridge = i.edge + 0.5 * plan.bridge + plan.cut + 0.5 * plan.bridge;
    assert!(!at(0.0, bridge));
    assert!(at(plan.spacing, bridge));
}

#[test]
fn handles_and_the_notch_are_cut_clear_of_the_dividers() {
    for shape in [
        FingerBoxShape::Square,
        FingerBoxShape::Rounded { radius: 20.0 },
    ] {
        let b = FingerBox {
            shape,
            handles: true,
            notch: true,
            rows: 2,
            columns: 1,
            divider_height: 1.0,
            lid: FingerBoxLid::Inset { clearance: 0.5 },
            ..FingerBox::default()
        };
        let design = b.design();
        assert!(design.notes.is_empty(), "{:?}", design.notes);
        let slabs = &design.slabs.slabs;
        let lowest_cut = slabs
            .iter()
            .filter(|s| s.group == SlabGroup::Body)
            .flat_map(|s| s.cutouts.iter().flatten().map(|p| p[1]))
            .fold(f64::INFINITY, f64::min);
        let top = slabs
            .iter()
            .filter(|s| s.group == SlabGroup::Divider)
            .map(|s| s.max[1])
            .fold(0.0, f64::max);
        assert!(
            top <= lowest_cut - DIVIDER_GAP + 1e-9,
            "{shape:?}: {top} {lowest_cut}"
        );
    }
}

#[test]
fn a_sliding_lid_runs_in_slots_out_over_a_lower_front() {
    let b = FingerBox {
        lid: FingerBoxLid::Sliding { clearance: 0.4 },
        ..FingerBox::default()
    };
    let solved = b.solve();
    assert!(solved.warnings.is_empty(), "{:?}", solved.warnings);
    let find = |n: &str| solved.parts.iter().find(|p| p.name == n).unwrap();
    let Placement::Flat { min, max, .. } = find("sliding lid").place else {
        panic!()
    };
    let Placement::Flat { max: front, .. } = find("front").place else {
        panic!()
    };
    assert!(front[1] < min[1], "the front stops the lid");
    // The side walls are still one piece each, the slot open to the front.
    for side in ["left", "right"] {
        let r = &find(side).regions;
        assert_eq!(r.len(), 1);
        assert!(!region_contains(
            &r[0],
            [0.5 * (min[2] + max[2]), 0.5 * (min[1] + max[1])]
        ));
    }
    assert_eq!(find("sliding lid").approach, [0.0, 0.0, 1.0]);
    // On a rounded box it becomes an inset lid, and says so.
    let r = FingerBox {
        shape: FingerBoxShape::Rounded { radius: 20.0 },
        ..b
    }
    .solve();
    assert!(r.warnings.iter().any(|w| w.contains("sliding")));
    assert!(r.parts.iter().any(|p| p.name == "lid plug"));
}

/// Whether a world point is in a flat part's wood.
fn flat_contains(p: &BoxPart, w: [f64; 3]) -> bool {
    let Placement::Flat { normal, min, max } = p.place else {
        return false;
    };
    let (u, v) = plane_axes(normal);
    w[normal] > min[normal] + 1e-6
        && w[normal] < max[normal] - 1e-6
        && p.regions.iter().any(|r| region_contains(r, [w[u], w[v]]))
}

/// Points through a flat part's wood, every `step` mm in its plane, at the
/// middle of the board.
fn flat_points(p: &BoxPart, step: f64) -> Vec<[f64; 3]> {
    let Placement::Flat { normal, min, max } = p.place else {
        return Vec::new();
    };
    let (u, v) = plane_axes(normal);
    let b = bounds2(&p.regions);
    let mut out = Vec::new();
    let mut a = b[0][0] + 0.37 * step;
    while a < b[1][0] {
        let mut c = b[0][1] + 0.41 * step;
        while c < b[1][1] {
            if p.regions.iter().any(|r| region_contains(r, [a, c])) {
                let mut w = [0.0; 3];
                w[u] = a;
                w[v] = c;
                w[normal] = 0.5 * (min[normal] + max[normal]);
                out.push(w);
            }
            c += step;
        }
        a += step;
    }
    out
}

#[test]
fn every_step_slides_in_clear_of_the_parts_before_it() {
    // Checked apart from the planner's own columns: each part moved in along
    // its path, a little at a time, its wood tested against the solids of
    // every part already in.
    for b in [
        FingerBox {
            rows: 1,
            columns: 2,
            lid: lift(),
            handles: true,
            ..FingerBox::default()
        },
        FingerBox {
            rows: 2,
            columns: 1,
            lid: FingerBoxLid::Closed,
            divider_height: 1.0,
            ..FingerBox::default()
        },
        FingerBox {
            lid: FingerBoxLid::Sliding { clearance: 0.4 },
            columns: 1,
            ..FingerBox::default()
        },
        FingerBox {
            lid: FingerBoxLid::Inset { clearance: 0.5 },
            notch: true,
            ..FingerBox::default()
        },
    ] {
        let solved = b.solve();
        let steps = &solved.assembly.steps;
        let reach = 200.0;
        for (k, step) in steps.iter().enumerate() {
            let before: Vec<&BoxPart> = steps[..k]
                .iter()
                .flat_map(|s| s.parts.iter().map(|&i| &solved.parts[i]))
                .collect();
            for &i in &step.parts {
                let part = &solved.parts[i];
                for p in flat_points(part, 4.0) {
                    let mut s = 0.0;
                    while s < reach {
                        let q = [0, 1, 2].map(|a| p[a] + step.approach[a] * s);
                        for o in &before {
                            assert!(
                                !flat_contains(o, q),
                                "{b:?}: step {k} ({}) runs into {} at {q:?}",
                                step.text,
                                o.name
                            );
                        }
                        s += 3.0;
                    }
                }
            }
        }
    }
}

#[test]
fn the_assembly_goes_the_way_the_joints_allow_and_gravity_holds() {
    let solved = FingerBox {
        rows: 1,
        columns: 1,
        lid: lift(),
        ..FingerBox::default()
    }
    .solve();
    let steps = &solved.assembly.steps;
    let at = |n: &str| {
        steps
            .iter()
            .position(|s| s.parts.iter().any(|&i| solved.parts[i].name == n))
            .unwrap()
    };
    // Down first, then the dividers: their tabs go through slots in the
    // walls, so the walls can only be pushed on over them afterwards.
    assert_eq!(at("bottom"), 0);
    assert_eq!(steps[0].motion, Motion::Place);
    assert!(at("divider 1 (across)") < at("front"));
    assert!(at("divider 1 (along)") < at("left"));
    // Across is slotted from the top: it has to be in before along comes
    // down over it.
    assert!(at("divider 1 (across)") < at("divider 1 (along)"));
    for wall in ["front", "back", "left", "right"] {
        let s = &steps[at(wall)];
        assert_eq!(s.motion, Motion::Push, "{wall}");
        assert_eq!(s.approach[1], 0.0, "{wall} comes in from the side");
    }
    // The lid glued up and lowered on, last, as one.
    let lid = steps.last().unwrap();
    assert_eq!(lid.parts.len(), 5);
    assert_eq!(lid.approach, [0.0, 1.0, 0.0]);
    // Everything rests on the ground or on what is in already.
    assert!(
        steps.iter().all(|s| !s.held),
        "{:?}",
        steps.iter().map(|s| &s.text).collect::<Vec<_>>()
    );
    // Each part's step agrees with the plan.
    for (k, s) in steps.iter().enumerate() {
        assert!(s.parts.iter().all(|&i| solved.parts[i].step as usize == k));
    }
    // Weighed: 680 kg/m³ birch, every part's wood.
    let volume: f64 = solved.parts.iter().map(|p| p.area() * p.thickness).sum();
    assert!((solved.assembly.mass - volume * 680.0 * 1e-6).abs() < 1e-6);
    assert!(solved.assembly.centre[1] > 0.0 && solved.assembly.centre[1] < 94.0);
}

#[test]
fn a_rounded_box_wraps_its_strip_round_the_boards_it_holds() {
    let solved = FingerBox {
        shape: FingerBoxShape::Rounded { radius: 25.0 },
        lid: FingerBoxLid::Closed,
        rows: 1,
        divider_height: 1.0,
        ..FingerBox::default()
    }
    .solve();
    let steps = &solved.assembly.steps;
    let at = |n: &str| {
        steps
            .iter()
            .position(|s| s.parts.iter().any(|&i| solved.parts[i].name == n))
            .unwrap()
    };
    let wrap = &steps[at("wall strip")];
    assert_eq!(wrap.motion, Motion::Wrap);
    // Its slots hold the floor, the top and the divider: they are in first.
    for n in ["bottom", "top", "divider 1 (across)"] {
        assert!(at(n) < at("wall strip"), "{n}");
    }
    // Nothing holds the floor up before the wall does.
    assert!(steps[0].held);
}

#[test]
fn a_strip_bends_corner_by_corner_without_stretching() {
    let w = Wrap {
        hw: 80.0,
        hd: 55.0,
        radius: 20.0,
        thickness: 4.0,
        y0: 0.0,
        y1: 70.0,
        seam: 8.0,
    };
    // Fully bent is the box.
    let full = w.bent(1.0);
    for k in 0..200 {
        let x = w.length() * k as f64 / 199.0;
        for d in [0.0, 2.0, 4.0] {
            let (a, b) = (full.world(x, 10.0, d), w.world(x, 10.0, d));
            assert!(
                (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6),
                "{x} {d}: {a:?} {b:?}"
            );
        }
    }
    // Flat, it runs straight out along the back.
    let flat = w.bent(0.0);
    for x in [0.0, 100.0, 300.0] {
        let p = flat.world(x, 5.0, 0.0);
        assert!(
            (p[0] - x).abs() < 1e-9 && (p[2] + 55.0).abs() < 1e-9,
            "{p:?}"
        );
    }
    // Part way, the middle of the board keeps its length.
    let half = w.bent(0.4);
    let n = 2000;
    let mut length = 0.0;
    let mut prev = half.world(0.0, 0.0, 2.0);
    for k in 1..=n {
        let p = half.world(w.length() * k as f64 / n as f64, 0.0, 2.0);
        length += ((p[0] - prev[0]).powi(2) + (p[2] - prev[2]).powi(2)).sqrt();
        prev = p;
    }
    assert!(
        (length - w.length()).abs() < 1e-3,
        "{length} {}",
        w.length()
    );
    // The bent mesh holds the part's wood at any stage.
    let part = FingerBox {
        shape: FingerBoxShape::Rounded { radius: 20.0 },
        ..FingerBox::default()
    }
    .solve()
    .parts
    .into_iter()
    .find(|p| p.name == "wall strip")
    .unwrap();
    let bent = BentMesh::new(&part).unwrap();
    let expect = part.area() * part.thickness;
    for f in [0.0, 0.3, 0.7, 1.0] {
        let v = mesh_volume(&bent.geometry(f));
        assert!((v - expect).abs() < 0.01 * expect, "{f}: {v} {expect}");
    }
}

#[test]
fn inside_sizes_leave_that_much_room() {
    let b = FingerBox {
        inside: true,
        width: 100.0,
        depth: 80.0,
        height: 50.0,
        lid: FingerBoxLid::Closed,
        ..FingerBox::default()
    };
    let c = b.clamped();
    assert_eq!((c.width, c.depth), (108.0, 88.0));
    assert_eq!(c.height, 58.0);
}

#[test]
fn kerf_grows_each_part_by_half_the_beam_all_round() {
    let solved = FingerBox::default().solve();
    let bottom = &solved.parts[0].regions;
    let grown = offset_regions(bottom, 0.1);
    let (a, b) = (bounds2(bottom), bounds2(&grown));
    for k in 0..2 {
        assert!((a[0][k] - b[0][k] - 0.1).abs() < 1e-3);
        assert!((b[1][k] - a[1][k] - 0.1).abs() < 1e-3);
    }
}

fn mesh_volume(g: &BufferGeometry) -> f64 {
    let pos = &g.attributes["position"].array;
    let mut volume = 0.0f64;
    for t in pos.as_chunks::<9>().0 {
        let p = |k: usize| [t[k] as f64, t[k + 1] as f64, t[k + 2] as f64];
        let (a, b, c) = (p(0), p(3), p(6));
        volume += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]))
            / 6.0;
    }
    volume
}

#[test]
fn meshes_are_closed_and_hold_the_part_volume() {
    for b in designs().into_iter().step_by(11) {
        for part in b.solve().parts {
            let volume = mesh_volume(&part.geometry());
            // Bent about its middle, a strip keeps its volume (Pappus); the
            // corners are chords, a little short of the arc.
            let expect = part.area() * part.thickness;
            let tol = if matches!(part.place, Placement::Wrapped(_)) {
                0.01
            } else {
                1e-3
            };
            assert!(
                (volume - expect).abs() < tol * expect + 1e-2,
                "{}: mesh {volume}, outline {expect}",
                part.name
            );
        }
    }
}

#[test]
fn sheets_never_overlap_and_keep_to_the_bed() {
    let b = FingerBox {
        shape: FingerBoxShape::Rounded { radius: 20.0 },
        rows: 2,
        columns: 2,
        lid: lift(),
        ..FingerBox::default()
    };
    let parts = b.solve().parts;
    let apart = |a: [[f64; 2]; 2], c: [[f64; 2]; 2]| {
        a[1][0] <= c[0][0] + 1e-9
            || c[1][0] <= a[0][0] + 1e-9
            || a[1][1] <= c[0][1] + 1e-9
            || c[1][1] <= a[0][1] + 1e-9
    };
    for bed in [None, Some([600.0, 400.0]), Some([300.0, 200.0])] {
        let o = SheetOptions {
            bed,
            ..SheetOptions::default()
        };
        let sheets = pack_sheets(&parts, &o);
        let count: usize = sheets.iter().map(|s| s.placed.len()).sum();
        assert_eq!(count, parts.len(), "{bed:?}");
        for s in &sheets {
            for (i, p) in s.placed.iter().enumerate() {
                let pb = bounds2(&p.regions);
                if !s.oversize {
                    assert!(
                        pb[0][0] >= o.margin - 1e-6 && pb[0][1] >= o.margin - 1e-6,
                        "{bed:?}"
                    );
                    assert!(
                        pb[1][0] <= s.width - o.margin + 1e-6
                            && pb[1][1] <= s.height - o.margin + 1e-6,
                        "{bed:?}: {pb:?} on {}x{}",
                        s.width,
                        s.height
                    );
                }
                for q in &s.placed[i + 1..] {
                    assert!(
                        apart(pb, bounds2(&q.regions)),
                        "{bed:?}: {} and {}",
                        parts[p.part].name,
                        parts[q.part].name
                    );
                }
            }
        }
        if bed == Some([300.0, 200.0]) {
            assert!(sheets.len() > 1);
        }
    }
    // Packed with turning, the single sheet is at least as small as without.
    let area = |rotate| {
        let s = &pack_sheets(
            &parts,
            &SheetOptions {
                rotate,
                ..SheetOptions::default()
            },
        )[0];
        s.width * s.height
    };
    assert!(area(true) <= area(false) * 1.0001);
}

#[test]
fn the_cut_file_has_a_path_per_part_and_the_hinge_on_its_own_layer() {
    let b = FingerBox {
        shape: FingerBoxShape::Rounded { radius: 20.0 },
        columns: 2,
        ..FingerBox::default()
    };
    let parts = b.solve().parts;
    let svgs = cut_svgs(&parts, &SheetOptions::default(), true);
    assert_eq!(svgs.len(), 1);
    let svg = &svgs[0];
    assert_eq!(svg.matches("<path id").count(), parts.len());
    assert_eq!(svg.matches("<text").count(), parts.len());
    assert!(svg.contains(HINGE_COLOR));
    assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
    let test = sheet_svg(
        &[hinge_test_part(20.0, 4.0, 0.15, 0.02)],
        &pack_sheets(
            &[hinge_test_part(20.0, 4.0, 0.15, 0.02)],
            &SheetOptions::default(),
        )[0],
        false,
    );
    assert!(test.contains(HINGE_COLOR));
}

#[test]
fn nonsense_sizes_are_clamped() {
    for shape in [
        FingerBoxShape::Square,
        FingerBoxShape::Rounded { radius: f64::NAN },
    ] {
        let b = FingerBox {
            width: f64::NAN,
            depth: -5.0,
            height: 0.0,
            thickness: 1e9,
            finger: 0.0,
            rows: 1000,
            shape,
            ..FingerBox::default()
        };
        let solved = b.solve();
        assert!(solved.parts.iter().all(|p| !p.regions.is_empty()));
    }
}
