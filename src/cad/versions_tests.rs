use super::*;
use crate::params::Params;
use std::time::Duration;

fn plate() -> (History, Params, [FeatureId; 4]) {
    let mut h = History::new(1e-3);
    let mut s = Sketch::new();
    s.polygon(&[[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]);
    let outline = h.add("outline", Feature::sketch(s, Frame::XY));
    let block = h.add("block", Feature::extrude(outline, "thick"));
    let mut s = Sketch::new();
    s.point([10.0, 10.0]);
    let at = h.add("places", Feature::sketch(s, Frame::XY.offset(20.0)));
    let hole = h.add("hole", Feature::hole(at, Hole::through(4.0)));
    let mut p = Params::new();
    p.set("thick", 5.0).unwrap();
    (h, p, [outline, block, at, hole])
}

fn volume(p: &Part) -> f64 {
    super::rib::volume(&p.body.solid_triangles(1e-3))
}

fn to(h: &mut History, f: FeatureId, v: f64) {
    match h.edit(f) {
        Some(Feature::Extrude { to, .. }) => *to = v.into(),
        _ => panic!("no extrusion"),
    }
}

fn draft(h: &mut History, f: FeatureId, v: f64) {
    match h.edit(f) {
        Some(Feature::Extrude { draft, .. }) => *draft = v.into(),
        _ => panic!("no extrusion"),
    }
}

fn names(h: &History) -> Vec<String> {
    h.features().map(|f| f.1.to_string()).collect()
}

fn square(at: f64) -> Feature {
    let mut s = Sketch::new();
    s.polygon(&[[at, 20.0], [at + 3.0, 20.0], [at + 3.0, 23.0], [at, 23.0]]);
    Feature::sketch(s, Frame::XY)
}

#[test]
fn branches_are_merged() {
    let (h, p, [_, block, places, _]) = plate();
    let mut all = Versions::new(&h, &p, "a", "first").unwrap();
    let first = all.head("main").unwrap();
    all.branch("other", first).unwrap();
    assert!(all.branch("other", first).is_err());

    let (mut h, mut p) = all.open(first).unwrap();
    p.set("thick", 6.0).unwrap();
    let s = h.add("slot drawing", square(5.0));
    h.add("slot", Feature::cut(s, -1.0, 20.0));
    let ours = all.save("main", first, &h, &p, "a", "slot").unwrap();
    // What was saved since is not lost.
    assert!(all.save("main", first, &h, &p, "b", "late").is_err());

    let (mut h, p) = all.open(first).unwrap();
    draft(&mut h, block, 0.05);
    let s = h.add("peg drawing", square(25.0));
    h.add("peg", Feature::extrude(s, 12.0));
    h.reorder(places, 0);
    let theirs = all.save("other", first, &h, &p, "b", "peg").unwrap();

    let d = all.compare(first, theirs).unwrap();
    let said: Vec<(&str, &str)> = d.iter().map(|d| (&d.what[..], &d.place[..])).collect();
    assert_eq!(said.len(), 4, "{d:?}");
    assert!(said.contains(&("block", "draft")) && said.contains(&("places", "place")));

    let merge = all.merge("main", theirs).unwrap();
    assert_eq!(merge.conflicts().count(), 0);
    let both = all.save_merge("main", &merge, "a", "both").unwrap();
    assert_eq!(all.parents(both), [ours, theirs]);
    let (mut h, mut p) = all.open(both).unwrap();
    assert_eq!(h.len(), 8);
    p.update(0.0).unwrap();
    let v = volume(h.rebuild(&p).unwrap());
    // The peg stands 6 above the plate, which is 6 thick less slot and hole.
    let flat = 6.0 * 1200.0 - 9.0 * 6.0 - 4.0 * std::f64::consts::PI * 6.0 + 9.0 * 6.0;
    assert!(
        v < flat && v > flat - 6.0 * 6.0 * 0.5 * 0.0501 * 141.0,
        "{v} {flat}"
    );

    // A second merge has nothing left to do.
    let again = all.merge("main", theirs).unwrap();
    assert!(again.design().unwrap().0.to_json().len() > 10);
    let (mut a, mut b) = (names(&again.design().unwrap().0), names(&h));
    a.sort();
    b.sort();
    assert_eq!(a, b);

    // And all of it can be put by.
    let mut read = Versions::<History>::from_json(&all.to_json()).unwrap();
    assert_eq!(read.to_json(), all.to_json());
    assert_eq!(read.note(both), Some(("a", "both")));
    let (h2, _) = read.open(both).unwrap();
    assert_eq!(names(&h2), names(&h));
    assert!(Versions::<History>::from_json("{\"version\":1}").is_err());
}

#[test]
fn conflicts_are_told_and_settled() {
    let (h, p, [outline, block, _, hole]) = plate();
    let mut all = Versions::new(&h, &p, "a", "first").unwrap();
    let first = all.head("main").unwrap();
    all.branch("other", first).unwrap();
    let (mut h, mut p) = all.open(first).unwrap();
    to(&mut h, block, 7.0);
    p.set("thick", 1.0).unwrap();
    h.remove(hole);
    all.save("main", first, &h, &p, "a", "").unwrap();
    let (mut h, mut p) = all.open(first).unwrap();
    to(&mut h, block, 9.0);
    draft(&mut h, block, 0.01);
    p.set("thick", 1.0).unwrap();
    if let Some(Feature::Hole { hole, .. }) = h.edit(hole) {
        *hole = Hole::through(6.0);
    }
    let _ = outline;
    let theirs = all.save("other", first, &h, &p, "b", "").unwrap();

    let mut merge = all.merge("main", theirs).unwrap();
    let told: Vec<Conflict> = merge.conflicts().cloned().collect();
    assert_eq!(told.len(), 2, "{told:?}");
    let of = |n: &str| told.iter().position(|c| c.ours.what == n).unwrap();
    let c = &told[of("block")];
    assert_eq!(c.ours.place, "to");
    assert_eq!(
        (c.ours.after.as_deref(), c.theirs.after.as_deref()),
        (Some("7"), Some("9"))
    );
    assert_eq!(told[of("hole")].ours.after, None);

    let (mut h, mut p) = merge.design().unwrap();
    p.update(0.0).unwrap();
    assert_eq!(h.len(), 3);
    let v = volume(h.rebuild(&p).unwrap());
    assert!(v > 6.9 * 1200.0 && v < 7.0 * 1200.0, "{v}");
    for i in 0..2 {
        merge.take(i, true);
    }
    let (mut h, mut p) = merge.design().unwrap();
    p.update(0.0).unwrap();
    assert_eq!(names(&h), ["outline", "block", "places", "hole"]);
    let v = volume(h.rebuild(&p).unwrap());
    assert!(v > 8.8 * 1200.0 - 260.0 && v < 9.0 * 1200.0 - 250.0, "{v}");
}

/// A few numbers that are as good as random.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
}

fn meddle(s: &mut Shared, d: &mut Dice) {
    let n = s.design.len();
    let ids: Vec<FeatureId> = s.design.features().map(|f| f.0).collect();
    match d.roll(8) {
        0 | 1 => {
            let at = d.roll(n + 1);
            let x = d.roll(30) as f64;
            s.design.insert(at, &format!("s{x}"), square(x));
        }
        2 if n > 2 => {
            s.design.remove(ids[d.roll(n)]);
        }
        3 if n > 0 => {
            s.design.reorder(ids[d.roll(n)], d.roll(n));
        }
        4 if n > 0 => {
            s.design.suppress(ids[d.roll(n)], d.roll(2) == 0);
        }
        5 => {
            let name = ["thick", "x", "y"][d.roll(3)];
            if d.roll(4) == 0 {
                s.params.remove(name);
            } else {
                s.params.set(name, d.roll(9) as f64).unwrap();
            }
        }
        _ if n > 0 => match s.design.edit(ids[d.roll(n)]) {
            Some(Feature::Extrude { to, draft, .. }) => {
                let v = d.roll(20) as f64;
                *(if d.roll(2) == 0 { to } else { draft }) = v.into();
            }
            Some(Feature::Sketch { sketch, .. }) => {
                let points: Vec<PointId> = sketch.points().map(|p| p.0).collect();
                let curves: Vec<CurveId> = sketch.curves().map(|c| c.0).collect();
                let all: Vec<ConstraintId> = sketch.constraints().map(|c| c.0).collect();
                let p = sketch.point([d.roll(9) as f64, 1.0]);
                match d.roll(6) {
                    0 | 1 => {
                        let l = sketch.line(points[d.roll(points.len())], p);
                        sketch.set_construction(l, d.roll(2) == 0);
                    }
                    2 if !curves.is_empty() => {
                        sketch.length(curves[d.roll(curves.len())], 2.0);
                    }
                    3 if !all.is_empty() => {
                        sketch.remove_constraint(all[d.roll(all.len())]);
                    }
                    4 => {
                        sketch.circle(p, 1.0 + d.roll(3) as f64);
                    }
                    // Drawn anew: what there was of it may be gone.
                    5 if d.roll(4) == 0 => {
                        *sketch = Sketch::new();
                        sketch.point([1.0, 2.0]);
                    }
                    _ => {}
                }
            }
            _ => {}
        },
        _ => {}
    }
}

/// Four who do as they like at once, and hear of each other in any order, and
/// what they have at the end.
fn storm<T: Design>(
    start: impl Fn() -> (T, Params),
    meddle: fn(&mut Shared<T>, &mut Dice),
    tell: fn(&T) -> Vec<String>,
) {
    for seed in 0..40 {
        let mut d = Dice(seed);
        let (h, p) = start();
        let first = Shared::new(1, &h, &p).unwrap();
        let file = first.to_json();
        let mut all = vec![first];
        all.extend((2..5).map(|i| Shared::<T>::join(i, &file).unwrap()));
        // What is under way to each, which comes in any order and twice.
        let mut post: Vec<Vec<Change>> = vec![Vec::new(); 4];
        for _ in 0..60 {
            let i = d.roll(4);
            for _ in 0..d.roll(3) {
                meddle(&mut all[i], &mut d);
            }
            if d.roll(2) == 0 {
                for c in all[i].changes().unwrap() {
                    for (j, post) in post.iter_mut().enumerate() {
                        if j != i {
                            post.insert(d.roll(post.len() + 1), c.clone());
                        }
                    }
                }
            }
            let i = d.roll(4);
            let n = d.roll(post[i].len() + 1);
            let some: Vec<Change> = post[i].drain(..n).collect();
            // Sent as text.
            let some: Vec<Change> = some
                .iter()
                .map(|c| Change::from_json(&c.to_json()).unwrap())
                .collect();
            all[i].receive(&some).unwrap();
            assert_eq!(all[i].receive(&some).unwrap(), 0);
        }
        // One was away, and asks another for what it lacks.
        for s in &mut all {
            s.changes().unwrap();
        }
        for _ in 0..2 {
            for i in 0..4 {
                let lacks = all[(i + 1) % 4].since(&all[i].seen());
                all[i].receive(&lacks).unwrap();
            }
            for i in (0..4).rev() {
                let lacks = all[(i + 3) % 4].since(&all[i].seen());
                all[i].receive(&lacks).unwrap();
            }
        }
        for s in &all[1..] {
            assert_eq!(s.seen(), all[0].seen());
            assert_eq!(tell(&s.design), tell(&all[0].design), "{seed}");
        }
        // One who joins now has it too, and is told nothing new by it.
        let mut late = Shared::<T>::join(9, &all[2].to_json()).unwrap();
        assert_eq!(tell(&late.design), tell(&all[0].design));
        assert!(late.changes().unwrap().is_empty());
        for s in &mut all {
            assert!(s.changes().unwrap().is_empty());
        }
    }
}

#[test]
fn all_who_edit_at_once_end_with_the_same_part() {
    storm(
        || {
            let (h, p, _) = plate();
            (h, p)
        },
        meddle,
        |h| h.features().map(|f| format!("{f:?}")).collect(),
    );
    // The next feature is nobody's.
    let (h, p, _) = plate();
    let mut a = Shared::new(1, &h, &p).unwrap();
    let mut b = Shared::<History>::join(9, &a.to_json()).unwrap();
    let new = b.design.add("new", square(1.0));
    assert_ne!(a.design.add("new", square(1.0)), new);
}

/// With the members in order, which a file's are not.
fn sorted(src: &str) -> String {
    use crate::loaders::json::{parse, Value};
    fn of(v: &Value) -> String {
        match v {
            Value::Array(a) => format!("{:?}", a.iter().map(of).collect::<Vec<_>>()),
            Value::Object(o) => {
                let all: std::collections::BTreeMap<_, _> =
                    o.iter().map(|(k, v)| (k, of(v))).collect();
                format!("{all:?}")
            }
            v => v.to_json(),
        }
    }
    of(&parse(src).unwrap())
}

fn joined() -> (Assembly, Params) {
    let mut a = Assembly::new();
    let p: Vec<ComponentId> = (0..3).map(|i| a.add_bare(&format!("p{i}"))).collect();
    let on = || Mate::new(MateKind::Revolute, p[0], Frame::XY, p[1], Frame::XY);
    let (m, n) = (a.mate("m", on()), a.mate("n", on()));
    a.link(Link::gears(m, 10.0, n, 20.0));
    let mut inner = Assembly::new();
    inner.add_bare("in");
    a.add_assembly("whole", inner);
    (a, Params::new())
}

fn pick<T: Copy>(v: &[T], d: &mut Dice) -> Option<T> {
    (!v.is_empty()).then(|| v[d.roll(v.len())])
}

fn tinker(a: &mut Assembly, d: &mut Dice) {
    let parts: Vec<ComponentId> = a.components().map(|c| c.0).collect();
    let mates: Vec<MateId> = a.mates().map(|m| m.0).collect();
    let links: Vec<LinkId> = a.links().map(|l| l.0).collect();
    match d.roll(9) {
        0 => {
            a.add_bare("more");
        }
        1 => {
            pick(&parts, d).map(|p| a.remove(p));
        }
        2 | 3 => {
            if let (Some(p), Some(q)) = (pick(&parts, d), pick(&parts, d)) {
                a.mate("new", Mate::new(MateKind::Ball, p, Frame::XY, q, Frame::XY));
            }
        }
        4 => {
            if let (Some(p), Some(q)) = (pick(&mates, d), pick(&parts, d)) {
                a.edit_mate(p).unwrap().parts[0] = q;
            }
        }
        5 => {
            if let (Some(p), Some(q)) = (pick(&mates, d), pick(&mates, d)) {
                a.link(Link::gears(p, 1.0, q, 1.0 + d.roll(5) as f64));
            }
        }
        6 => {
            pick(&mates, d).map(|m| a.remove_mate(m));
            pick(&links, d).map(|l| a.remove_link(l));
        }
        7 => {
            if let Some(p) = pick(&parts, d) {
                a.set_pose(p, Pose::at([d.roll(9) as f64, 0.0, 0.0]));
                a.set_fixed(p, d.roll(2) == 0);
            }
        }
        _ => {
            let inner = parts.iter().find(|p| a.assembly(**p).is_some());
            if let Some(a) = inner.copied().and_then(|p| a.edit_assembly(p)) {
                tinker(a, d);
            }
        }
    }
}

#[test]
fn all_who_edit_at_once_end_with_the_same_assembly() {
    storm(
        joined,
        |s, d| tinker(&mut s.design, d),
        |a| vec![sorted(&a.to_json())],
    );
}

fn words(view: ViewId, text: &str) -> Note {
    Note::Leader {
        view,
        part: 0,
        to: Spot::At(Place::from(Frame::XY)),
        by: [5.0, 5.0],
        text: text.into(),
        ringed: false,
    }
}

#[test]
fn all_who_edit_at_once_end_with_the_same_drawing() {
    let start = || {
        let mut s = Sheet::new([297.0, 210.0]);
        let v = s.view(Look::Front, 1.0, [50.0, 50.0]);
        s.note(words(v, "start"));
        (s, Params::new())
    };
    let scribble = |s: &mut Shared<Sheet>, d: &mut Dice| {
        let s = &mut s.design;
        let views: Vec<ViewId> = s.views().map(|v| v.0).collect();
        let notes: Vec<NoteId> = s.notes().map(|n| n.0).collect();
        match d.roll(6) {
            0 => {
                s.view(Look::Top, 2.0, [d.roll(99) as f64, 50.0]);
            }
            1 => {
                pick(&views, d).map(|v| s.remove_view(v));
            }
            2 | 3 => {
                pick(&views, d).map(|v| s.note(words(v, &format!("n{}", d.roll(99)))));
            }
            4 => {
                pick(&notes, d).map(|n| s.remove_note(n));
            }
            _ => {
                s.lettering = 1.0 + d.roll(4) as f64;
                s.title.push(("by".into(), format!("{}", d.roll(9))));
            }
        }
    };
    storm(start, scribble, |s| vec![sorted(&s.to_json())]);
}

#[test]
fn two_who_draw_on_one_sketch_keep_both_their_lines() {
    let (h, p, [outline, ..]) = plate();
    let mut a = Shared::new(1, &h, &p).unwrap();
    let mut b = Shared::<History>::join(2, &a.to_json()).unwrap();
    fn of(s: &mut Shared, f: FeatureId) -> &mut Sketch {
        match s.design.edit(f) {
            Some(Feature::Sketch { sketch, .. }) => sketch,
            _ => panic!("no sketch"),
        }
    }
    // Each cuts a window of their own, and one moves a corner.
    let (_, one) = of(&mut a, outline).polygon(&[[1.0, 1.0], [5.0, 1.0], [5.0, 5.0], [1.0, 5.0]]);
    let (_, two) = of(&mut b, outline).polygon(&[[20.0, 20.0], [22.0, 20.0], [21.0, 22.0]]);
    let c = of(&mut b, outline).length(two[0], 2.0);
    assert!(one.iter().all(|c| !two.contains(c)));
    let (x, y) = (a.changes().unwrap(), b.changes().unwrap());
    a.receive(&y).unwrap();
    b.receive(&x).unwrap();
    for s in [&mut a, &mut b] {
        s.params.update(0.0).unwrap();
        let v = volume(s.design.rebuild(&s.params).unwrap());
        let area = 1200.0 - 16.0 - 2.0 - 4.0 * std::f64::consts::PI;
        assert!((v - 5.0 * area).abs() < 0.5, "{v}");
        assert!(of(s, outline).constraint(c).is_some());
    }
    // Saved and read, the ids are the same.
    let read = History::from_json(&a.design.to_json()).unwrap();
    assert_eq!(
        format!("{:?}", read.feature(outline)),
        format!("{:?}", b.design.feature(outline))
    );
}

#[test]
fn versions_of_an_assembly_are_merged() {
    let (a, p) = joined();
    let mut all = Versions::new(&a, &p, "a", "first").unwrap();
    let first = all.head("main").unwrap();
    all.branch("other", first).unwrap();
    let parts: Vec<ComponentId> = a.components().map(|c| c.0).collect();
    let mates: Vec<MateId> = a.mates().map(|m| m.0).collect();

    let (mut a, _) = all.open(first).unwrap();
    a.remove(parts[2]);
    a.set_pose(parts[1], Pose::at([1.0, 0.0, 0.0]));
    a.edit_mate(mates[0]).unwrap().flipped = true;
    all.save("main", first, &a, &p, "a", "less").unwrap();

    let (mut b, _) = all.open(first).unwrap();
    // Put where a solve has it: no conflict. One on what is gone: one.
    b.set_pose(parts[1], Pose::at([2.0, 0.0, 0.0]));
    let on = Mate::new(MateKind::Ball, parts[0], Frame::XY, parts[2], Frame::XY);
    b.mate("late", on);
    let theirs = all.save("other", first, &b, &p, "b", "more").unwrap();

    let mut merge = all.merge("main", theirs).unwrap();
    assert_eq!(
        merge.conflicts().count(),
        1,
        "{:?}",
        merge.conflicts().collect::<Vec<_>>()
    );
    let (m, _) = merge.design().unwrap();
    assert_eq!((m.components().count(), m.mates().count()), (3, 2));
    assert_eq!(m.pose(parts[1]).unwrap().origin[0], 1.0);
    merge.take(0, true);
    let (m, _) = merge.design().unwrap();
    assert_eq!((m.components().count(), m.mates().count()), (4, 3));
    assert!(m.mates().next().unwrap().2.flipped);
    let src = all.to_json();
    assert!(Versions::<Assembly>::from_json(&src).is_ok());
    assert!(Versions::<History>::from_json(&src).is_err());
}

#[test]
fn people_meet_over_a_network() {
    let (h, p, [_, block, ..]) = plate();
    let host = Host::open("127.0.0.1:0", "word").unwrap();
    host.share("plate", &h, &p).unwrap();
    assert!(host.share("plate", &h, &p).is_err());
    let join = |w: &str, n: &str| Meeting::<History>::join(host.address(), w, n);
    assert!(join("other", "plate").err().unwrap().0.contains("word"));
    assert!(join("word", "cup").err().unwrap().0.contains("cup"));
    assert!(Meeting::<Assembly>::join(host.address(), "word", "plate").is_err());
    let (mut a, mut b) = (
        join("word", "plate").unwrap(),
        join("word", "plate").unwrap(),
    );
    let long = Duration::from_secs(20);
    to(&mut a.shared.design, block, 8.0);
    assert_eq!(a.sync().unwrap(), 0);
    assert_eq!(b.wait(long).unwrap(), 1);
    // One loses the line, and works on.
    let site = b.site();
    b.line_for_tests()
        .shutdown(std::net::Shutdown::Both)
        .unwrap();
    b.shared.design.add("mine", square(3.0));
    a.shared.design.add("yours", square(6.0));
    a.sync().unwrap();
    while b.sync().is_ok() {
        std::thread::sleep(Duration::from_millis(5));
    }
    b.rejoin().unwrap();
    assert_eq!(b.site(), site);
    for _ in 0..50 {
        if a.shared.design.len() == 6 && b.shared.design.len() == 6 {
            break;
        }
        a.wait(Duration::from_millis(100)).unwrap();
        b.wait(Duration::from_millis(100)).unwrap();
    }
    assert_eq!(names(&a.shared.design), names(&b.shared.design));
    assert_eq!(a.shared.design.len(), 6);
    // Another day.
    let saved = host.save("plate").unwrap();
    host.resume::<History>("again", &saved).unwrap();
    let c = join("word", "again").unwrap();
    assert_eq!(names(&c.shared.design), names(&a.shared.design));
    assert!(c.site() > b.site());
    drop(host);
    while a.sync().is_ok() {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn others_changes_keep_what_is_done_here() {
    let (h, p, [_, block, _, hole]) = plate();
    let mut a = Shared::new(1, &h, &p).unwrap();
    let mut b = Shared::<History>::join(2, &a.to_json()).unwrap();
    // Not sent yet when the other's comes.
    to(&mut a.design, block, 8.0);
    if let Some(Feature::Hole { hole, .. }) = b.design.edit(hole) {
        *hole = Hole::through(6.0);
    }
    b.params.set("more", 1.0).unwrap();
    a.receive(&b.changes().unwrap()).unwrap();
    b.receive(&a.changes().unwrap()).unwrap();
    for s in [&mut a, &mut b] {
        s.params.update(0.0).unwrap();
        let v = volume(s.design.rebuild(&s.params).unwrap());
        let own = 8.0 * (1200.0 - 9.0 * std::f64::consts::PI);
        assert!((v - own).abs() < 0.5, "{v} {own}");
        assert_eq!(s.params.number("more"), Some(1.0));
    }
    assert!(Shared::<History>::join(1, &b.to_json()).is_err());
    assert!(Shared::<History>::join(0, &b.to_json()).is_err());
    // What cannot be shared is an error and not lost.
    to(&mut a.design, block, f64::NAN);
    assert!(a.changes().is_err());
    for bad in ["{}", "[", r#"{"by":1,"nth":0,"stamp":1,"edit":{"burn":1}}"#] {
        assert!(Change::from_json(bad).is_err());
    }
}

/// Passes on what comes to it, to and from a host, and keeps what went by.
/// With `spoil`, it changes one byte of what the host sends, so far in.
#[cfg(feature = "sealed")]
fn tap(
    host: std::net::SocketAddr,
    spoil: Option<usize>,
) -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
) {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = door.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for guest in door.incoming() {
            let Ok(guest) = guest else { break };
            let Ok(there) = TcpStream::connect(host) else {
                break;
            };
            let pass = |mut from: TcpStream, mut to: TcpStream, spoil: Option<usize>| {
                let kept = kept.clone();
                std::thread::spawn(move || {
                    let mut room = [0u8; 4096];
                    let mut gone = 0;
                    while let Ok(n) = from.read(&mut room) {
                        if n == 0 {
                            break;
                        }
                        if let Some(at) = spoil.filter(|at| (gone..gone + n).contains(at)) {
                            room[at - gone] ^= 1;
                        }
                        gone += n;
                        kept.lock().unwrap().extend_from_slice(&room[..n]);
                        if to.write_all(&room[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = to.shutdown(std::net::Shutdown::Both);
                });
            };
            pass(guest.try_clone().unwrap(), there.try_clone().unwrap(), None);
            pass(there, guest, spoil);
        }
    });
    (at, seen)
}

#[cfg(feature = "sealed")]
#[test]
fn a_sealed_line_hides_what_is_said_and_knows_who_says_it() {
    let (h, p, [_, block, ..]) = plate();
    let (me, ann, ben, eve) = (
        Identity::new().unwrap(),
        Identity::new().unwrap(),
        Identity::new().unwrap(),
        Identity::new().unwrap(),
    );
    assert_ne!(ann.public(), ben.public());
    assert_eq!(Identity::from_secret(ann.secret()).unwrap(), ann);
    assert_eq!(Identity::named(&ann.name()).unwrap(), ann.public());
    assert!(Identity::named("abc").is_err());
    // Printed, it shows the half that others may know, and not the other.
    let hidden: String = ann.secret().iter().map(|b| format!("{b:02x}")).collect();
    let shown = format!("{ann:?}");
    assert!(shown.contains(&ann.name()) && !shown.contains(&hidden));

    let only = [ann.public(), ben.public()];
    let host = Host::open_sealed("127.0.0.1:0", "a long word", &me, Some(&only)).unwrap();
    host.share("plate", &h, &p).unwrap();
    // Somebody listens in on one of them.
    let (tapped, heard) = tap(host.address(), None);
    let join = |at, who: &Identity, word: &str, ask: Option<[u8; 32]>| {
        Meeting::<History>::join_sealed(at, word, "plate", who, ask)
    };
    let why = |m: Result<Meeting<History>, CadError>| m.err().unwrap().0;
    // Not without the word, not as a stranger, not with another host than
    // was asked for, and not on a line that is not sealed.
    assert!(why(join(host.address(), &ann, "another", None)).contains("word"));
    assert!(why(join(host.address(), &eve, "a long word", None)).contains("not let in"));
    let other = why(join(
        host.address(),
        &ann,
        "a long word",
        Some(eve.public()),
    ));
    assert!(other.contains("not the one"), "{other}");
    let plain = Meeting::<History>::join(host.address(), "a long word", "plate");
    assert!(why(plain).contains("sealed"));

    let mut a = join(tapped, &ann, "a long word", Some(me.public())).unwrap();
    let mut b = join(host.address(), &ben, "a long word", None).unwrap();
    assert_eq!((a.host(), b.host()), (Some(me.public()), Some(me.public())));
    assert_eq!(
        host.who("plate"),
        [(a.site(), ann.public()), (b.site(), ben.public())]
    );
    let long = Duration::from_secs(20);
    to(&mut a.shared.design, block, 8.0);
    a.sync().unwrap();
    assert_eq!(b.wait(long).unwrap(), 1);
    // A change that is longer than one sealed piece.
    let name = "n".repeat(150_000);
    b.shared.design.add(&name, square(3.0));
    b.sync().unwrap();
    assert_eq!(a.wait(long).unwrap(), 1);
    assert_eq!(a.shared.design.len(), b.shared.design.len());
    assert!(names(&a.shared.design).contains(&name));
    // Nothing of it went by in the clear: not the names, not the numbers.
    let heard = heard.lock().unwrap().clone();
    assert!(heard.len() > 150_000);
    let has = |what: &[u8]| heard.windows(what.len()).any(|w| w == what);
    assert!(!has(b"plate") && !has(b"changes") && !has(b"nnnnnnnn") && !has(b"a long word"));

    // One loses the line and comes back as who they were; nobody else may.
    let site = b.site();
    b.line_for_tests()
        .shutdown(std::net::Shutdown::Both)
        .unwrap();
    b.shared.design.add("mine", square(5.0));
    while b.sync().is_ok() {
        std::thread::sleep(Duration::from_millis(5));
    }
    b.rejoin().unwrap();
    assert_eq!(b.site(), site);
    for _ in 0..200 {
        if a.shared.design.len() == b.shared.design.len() && a.sync().is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    a.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(a.shared.design.len(), b.shared.design.len());

    // A host that lets in whoever knows the word still knows each by key.
    let open = Host::open_sealed("127.0.0.1:0", "a long word", &me, None).unwrap();
    open.share("plate", &h, &p).unwrap();
    let e = join(open.address(), &eve, "a long word", None).unwrap();
    assert_eq!(open.who("plate"), [(e.site(), eve.public())]);
    // And a host that does not seal says so.
    let bare = Host::open("127.0.0.1:0", "a long word").unwrap();
    bare.share("plate", &h, &p).unwrap();
    assert!(why(join(bare.address(), &ann, "a long word", None)).contains("does not seal"));
    assert!(bare.who("plate").is_empty());
}

#[cfg(feature = "sealed")]
#[test]
fn what_is_changed_on_the_way_is_refused() {
    let (h, p, [_, block, ..]) = plate();
    let (me, ann, ben) = (
        Identity::new().unwrap(),
        Identity::new().unwrap(),
        Identity::new().unwrap(),
    );
    let host = Host::open_sealed("127.0.0.1:0", "a long word", &me, None).unwrap();
    host.share("plate", &h, &p).unwrap();
    // How much the host sends until a guest is in, to spoil what comes after.
    let (counted, heard) = tap(host.address(), None);
    let first = Meeting::<History>::join_sealed(counted, "a long word", "plate", &ann, None);
    drop(first.unwrap());
    std::thread::sleep(Duration::from_millis(100));
    let sent = heard.lock().unwrap().len();
    // The guest's own share of that is small: well past it is the host's.
    let (spoilt, _) = tap(host.address(), Some(sent + 40));
    let mut a =
        Meeting::<History>::join_sealed(spoilt, "a long word", "plate", &ann, None).unwrap();
    let mut b = Meeting::<History>::join_sealed(host.address(), "a long word", "plate", &ben, None)
        .unwrap();
    for k in 0..40 {
        to(&mut b.shared.design, block, 8.0 + f64::from(k));
        b.sync().unwrap();
    }
    let mut why = None;
    for _ in 0..400 {
        match a.wait(Duration::from_millis(50)) {
            Ok(_) => {}
            Err(e) => {
                why = Some(e.0);
                break;
            }
        }
    }
    let why = why.expect("a spoilt line went on");
    assert!(
        why.contains("not what was sent") || why.contains("gone"),
        "{why}"
    );
    // What it had until then is whole, and nothing of the spoilt piece in it.
    assert!(a.shared.design.len() == h.len());
}
