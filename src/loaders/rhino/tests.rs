use super::*;
use crate::brep::Surface;
use crate::nurbs::v3;
use std::collections::HashMap;
use std::f64::consts::PI;

const V4: &[u8] = include_bytes!("../../../tests/rhino_fixtures/shapes.4.3dm");
const V8: &[u8] = include_bytes!("../../../tests/rhino_fixtures/shapes.8.3dm");

fn both() -> [RhinoFile; 2] {
    [V4, V8].map(|b| RhinoFile::parse(b).unwrap())
}

fn named<'a>(f: &'a RhinoFile, name: &str) -> &'a RhinoObject {
    f.objects.iter().find(|o| o.name == name).unwrap()
}

fn brep<'a>(f: &'a RhinoFile, name: &str) -> &'a RhinoBrep {
    match &named(f, name).geometry {
        RhinoGeometry::Brep(b) => b,
        other => panic!("{name} is {other:?}"),
    }
}

fn curve<'a>(f: &'a RhinoFile, name: &str) -> &'a RhinoCurve {
    match &named(f, name).geometry {
        RhinoGeometry::Curve(c) => c,
        other => panic!("{name} is {other:?}"),
    }
}

/// A mesh's volume, area and how many of its edges have not one triangle
/// each way.
fn measured(g: &BufferGeometry) -> (f64, f64, usize) {
    let p: Vec<V3> = g
        .positions()
        .unwrap()
        .map(|p| [p.x as f64, p.y as f64, p.z as f64])
        .collect();
    let (mut volume, mut area) = (0.0, 0.0);
    let mut edges: HashMap<_, i32> = HashMap::new();
    for t in g.index.as_ref().unwrap().as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| p[i as usize]);
        volume += v3::dot(a, v3::cross(b, c)) / 6.0;
        area += v3::norm(v3::cross(v3::sub(b, a), v3::sub(c, a))) / 2.0;
        for (x, y) in [(a, b), (b, c), (c, a)] {
            let (x, y) = (
                x.map(|v| (v + 0.0).to_bits()),
                y.map(|v| (v + 0.0).to_bits()),
            );
            *edges.entry((x.min(y), x.max(y))).or_default() += if x < y { 1 } else { -1 };
        }
    }
    let open = edges.values().filter(|&&n| n != 0).count();
    (volume, area, open)
}

#[test]
fn a_file_says_what_it_holds() {
    for (f, version) in both().iter().zip([4, 8]) {
        assert_eq!(f.version, version);
        assert_eq!(f.metres_per_unit, Some(0.01));
        assert!(f.skipped.is_empty(), "{:?}", f.skipped);
        assert_eq!(f.layers[0].name, "Walls");
        assert_eq!(f.layers[0].color, [200, 30, 10]);
        assert!(f.layers[0].visible && !f.layers[1].visible);
        assert_eq!(f.materials[0].name, "Paint");
        assert_eq!(f.materials[0].diffuse, [10, 120, 240]);
        assert!((f.materials[0].transparency - 0.25).abs() < 1e-6);
        assert_eq!(named(f, "line").color, Some([1, 2, 3]));
        assert_eq!(named(f, "sphere").material, Some(0));
        assert!((f.look(named(f, "sphere")).1 - 0.75).abs() < 1e-6);
        assert!(!f.shown(named(f, "point")) && f.shown(named(f, "box")));
        assert!(named(f, "part").in_block);
        let RhinoGeometry::Points(p) = &named(f, "point").geometry else {
            panic!()
        };
        assert_eq!(p, &[[1.0, 2.0, 3.0]]);
    }
}

#[test]
fn curves_are_where_they_were() {
    for f in &both() {
        let arc = curve(f, "arc");
        let (a, b) = arc.domain();
        for i in 0..=8 {
            let p = arc.point(a + (b - a) * i as f64 / 8.0);
            let t = 1.5 * i as f64 / 8.0;
            let want = [1.0 + 2.0 * t.cos(), 1.0 + 2.0 * t.sin(), 0.0];
            assert!(v3::dist(p, want) < 1e-12);
        }
        let joined = curve(f, "joined");
        let (a, b) = joined.domain();
        assert!(v3::dist(joined.point(a), [0.0; 3]) < 1e-12);
        assert!(v3::dist(joined.point(b), [3.0, 0.0, 0.0]) < 1e-12);
        let p = joined.points(1e-4);
        assert!(p.iter().any(|&p| v3::dist(p, [1.0, 0.0, 0.0]) < 1e-12));
        let length: f64 = p.windows(2).map(|w| v3::dist(w[0], w[1])).sum();
        assert!((length - 1.0 - PI).abs() < 1e-3, "{length}");
        let spline = curve(f, "spline");
        assert!(v3::dist(spline.point(spline.domain().1), [5.0, 1.0, 0.0]) < 1e-12);
    }
}

#[test]
fn solids_are_closed_and_have_their_volume() {
    let want = [
        ("sphere", 32.0 * PI / 3.0, 16.0 * PI),
        ("cylinder", 3.0 * PI, 8.0 * PI),
        ("box", 6.0, 22.0),
        ("pipe", 2.25 * PI, 9.0 * PI + 1.5 * PI),
    ];
    for f in &both() {
        for (name, volume, area) in want {
            let b = brep(f, name);
            let (v, a, open) = measured(&b.mesh(1e-3).unwrap());
            assert_eq!(open, 0, "{name}");
            assert!((v / volume - 1.0).abs() < 4e-3, "{name} {v} {volume}");
            assert!((a / area - 1.0).abs() < 4e-3, "{name} {a} {area}");
            // And as a solid of the kernel's.
            let g = b.to_body(1e-3).unwrap().tessellate(1e-3).0;
            let (v, _, open) = measured(&g);
            assert_eq!(open, 0, "{name}");
            assert!((v / volume - 1.0).abs() < 4e-3, "{name} {v} {volume}");
        }
    }
}

/// What Rhino keeps as a surface of revolution is a sphere or a cylinder
/// again, so that it can be cut exactly.
#[test]
fn round_surfaces_are_exact() {
    let f = RhinoFile::parse(V8).unwrap();
    let ball = brep(&f, "sphere").to_body(0.01).unwrap();
    let Surface::Sphere { center, radius, .. } = ball.surfaces()[0] else {
        panic!("{:?}", ball.surfaces())
    };
    assert!(v3::dist(center, [0.0, 0.0, 5.0]) < 1e-12 && (radius - 2.0).abs() < 1e-12);
    let round = brep(&f, "cylinder").to_body(0.01).unwrap();
    let walls = round.surfaces().iter();
    let walls = walls
        .filter(|s| matches!(s, Surface::Cylinder { radius, .. } if (radius - 1.0).abs() < 1e-12));
    assert_eq!(walls.count(), 1);
}

#[test]
fn a_scene_has_the_visible_and_the_blocks() {
    let f = RhinoFile::parse(V8).unwrap();
    let mut scene = crate::scene::Scene::new();
    let (_, failed) = f.add_to(&mut scene, 0.01);
    assert!(failed.is_empty(), "{failed:?}");
    let mut names: Vec<String> = Vec::new();
    scene
        .arena
        .traverse_visible(scene.root, &mut |_, o| names.push(o.name.clone()));
    assert!(!names.contains(&"point".into()));
    for n in ["line", "sphere", "pipe", "mesh", "part"] {
        assert_eq!(names.iter().filter(|x| *x == n).count(), 1, "{n}");
    }
    let RhinoGeometry::Block { transform, .. } = &f
        .objects
        .iter()
        .find(|o| matches!(o.geometry, RhinoGeometry::Block { .. }))
        .unwrap()
        .geometry
    else {
        unreachable!()
    };
    assert_eq!(transform.elements[12..15], [5.0, 6.0, 7.0]);
}

/// A file cut short or with bytes changed gives an error or something less,
/// and comes to an end.
#[test]
fn a_damaged_file_is_no_panic() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let try_it = |b: &[u8]| {
        let Ok(f) = RhinoFile::parse(b) else { return };
        for o in &f.objects {
            match &o.geometry {
                RhinoGeometry::Brep(b) => {
                    let _ = b.mesh(0.1);
                    let _ = b.to_body(0.1);
                }
                RhinoGeometry::Curve(c) => {
                    c.points(0.1);
                }
                _ => {}
            }
        }
    };
    for whole in [V4, V8] {
        for _ in 0..60 {
            try_it(&whole[..next(whole.len())]);
        }
        for _ in 0..200 {
            let mut b = whole.to_vec();
            for _ in 0..1 + next(12) {
                let i = 32 + next(b.len() - 32);
                b[i] = next(256) as u8;
            }
            try_it(&b);
        }
    }
    assert!(RhinoFile::parse(b"").is_err());
    assert!(RhinoFile::parse(b"not a file of Rhino's, but long enough to be").is_err());
}

/// Bytes as openNURBS writes them.
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, x: u8) -> &mut Out {
        self.0.push(x);
        self
    }
    fn u16(&mut self, x: u16) -> &mut Out {
        self.0.extend(x.to_le_bytes());
        self
    }
    fn i32(&mut self, x: i32) -> &mut Out {
        self.0.extend(x.to_le_bytes());
        self
    }
    fn f64s(&mut self, x: &[f64]) -> &mut Out {
        x.iter().for_each(|x| self.0.extend(x.to_le_bytes()));
        self
    }
    fn text(&mut self, s: &str) -> &mut Out {
        let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
        self.i32(units.len() as i32);
        for u in units {
            self.u16(u);
        }
        self
    }
    fn plane(&mut self, o: V3, x: V3, y: V3) -> &mut Out {
        self.f64s(&o).f64s(&x).f64s(&y).f64s(&[0.0; 7])
    }
    fn chunk(&mut self, code: u32, body: &Out) -> &mut Out {
        self.i32(code as i32);
        self.0.extend((body.0.len() as i64).to_le_bytes());
        self.0.extend(&body.0);
        self
    }
    /// A chunk with its version in front.
    fn part(&mut self, minor: i32, f: impl Fn(&mut Out)) -> &mut Out {
        let mut body = Out::default();
        body.i32(1).i32(minor);
        f(&mut body);
        // A checksum, which nothing looks at.
        body.i32(0);
        self.chunk(0x4000_8000, &body)
    }
}

/// A cube of 2 as a SubD, one edge creased and one sharp for a while.
fn subd_cube() -> Out {
    let corner = |i: usize| [0, 1, 2].map(|k| if i >> k & 1 == 1 { 1.0 } else { -1.0 });
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let mut edges: Vec<[usize; 2]> = Vec::new();
    for q in quads {
        for k in 0..4 {
            let (a, b) = (q[k], q[(k + 1) % 4]);
            if !edges.contains(&[a, b]) && !edges.contains(&[b, a]) {
                edges.push([a, b]);
            }
        }
    }
    let mut out = Out::default();
    out.u8(1).part(0, |o| {
        o.i32(1).i32(9).i32(13).i32(7).f64s(&[0.0; 6]);
        o.part(0, |o| {
            o.u16(0).u8(0).u8(0).u8(0).f64s(&[0.0; 6]);
            o.i32(1).i32(9).i32(21).i32(27);
            let base = |o: &mut Out, id: usize| {
                o.i32(id as i32).i32(id as i32).u16(0).u8(0).u8(0).u8(255);
            };
            for i in 0..8 {
                base(o, i + 1);
                o.u8(1)
                    .f64s(&corner(i))
                    .u16(0)
                    .u16(0)
                    .u8(0)
                    .u16(0)
                    .u16(0)
                    .u8(255);
            }
            for (i, e) in edges.iter().enumerate() {
                base(o, i + 9);
                o.u8(if i == 0 { 2 } else { 1 }).u16(0).f64s(&[0.0; 2]);
                o.f64s(&[if i == 1 { 1.5 } else { 0.0 }]).u16(2);
                for &v in e {
                    o.i32(v as i32 + 1).u8(0);
                }
                o.u16(0).u8(255);
            }
            for (i, q) in quads.iter().enumerate() {
                base(o, i + 21);
                o.i32(0).i32(0).u16(4).u16(4);
                for k in 0..4 {
                    let (a, b) = (q[k], q[(k + 1) % 4]);
                    let at = edges
                        .iter()
                        .position(|e| *e == [a, b] || *e == [b, a])
                        .unwrap();
                    o.i32(at as i32 + 9).u8((edges[at] == [b, a]) as u8);
                }
                o.u8(255);
            }
        });
    });
    out
}

#[test]
fn a_subd_is_its_cage() {
    let bytes = subd_cube();
    let RhinoGeometry::SubD(s) = read::shape_of("subd", &bytes.0, 7).unwrap() else {
        panic!("not a SubD");
    };
    assert_eq!((s.points.len(), s.faces.len()), (8, 6));
    assert_eq!(s.creases, [[0, 2]]);
    assert_eq!(s.sharp, [([2, 3], [1.5; 2])]);
    let (cage, options) = s.cage();
    let (volume, _, open) = measured(&cage.to_geometry());
    assert!((volume - 8.0).abs() < 1e-6 && open == 0);
    let round = crate::geometries::subdivision::catmull_clark(cage, 3, &options).to_geometry();
    let (volume, _, open) = measured(&round);
    assert!(volume > 2.0 && volume < 6.0 && open == 0, "{volume} {open}");
    // Cut short anywhere, it is refused and nothing worse.
    for n in 0..bytes.0.len() - 8 {
        assert!(read::shape_of("subd", &bytes.0[..n], 7).is_err());
    }
}

#[test]
fn hatches_and_notes_are_in_their_planes() {
    let mut line = Out::default();
    line.u8(0x10)
        .f64s(&[1.0, 2.0, 0.0, 3.0, 2.0, 0.0, 0.0, 1.0])
        .i32(2);
    let mut id = Out::default();
    id.0.extend(read::LINE_ID);
    id.i32(0);
    line.i32(0);
    let mut object = Out::default();
    object.chunk(0x0002_fffb, &id).chunk(0x0002_fffc, &line);
    let mut h = Out::default();
    let up = ([5.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    h.u8(0x11)
        .plane(up.0, up.1, up.2)
        .f64s(&[2.0, 0.5])
        .i32(3)
        .i32(1);
    h.u8(0x10).i32(1).chunk(0x0002_7ffa, &object);
    let RhinoGeometry::Hatch(h) = read::shape_of("hatch", &h.0, 5).unwrap() else {
        panic!("not a hatch");
    };
    assert_eq!((h.pattern, h.scale, h.rotation), (Some(3), 2.0, 0.5));
    assert!(h.loops[0].0);
    assert_eq!(h.outlines(0.1), [[[5.0, 1.0, 2.0], [5.0, 3.0, 2.0]]]);

    let mut d = Out::default();
    d.part(0, |o| {
        o.i32(1)
            .i32(0)
            .plane(up.0, up.1, up.2)
            .i32(2)
            .f64s(&[0.0, 1.0, 4.0, 1.0]);
        o.text("<> mm").i32(0).i32(0).f64s(&[2.5]);
    });
    let RhinoGeometry::Note(n) = read::shape_of("linear", &d.0, 5).unwrap() else {
        panic!("not a note");
    };
    assert_eq!(
        (n.kind, n.text.as_str(), n.height),
        (Written::Linear, "<> mm", Some(2.5))
    );
    assert_eq!(n.points, [[5.0, 0.0, 1.0], [5.0, 4.0, 1.0]]);

    let mut l = Out::default();
    l.part(0, |o| {
        o.part(0, |o| {
            o.part(0, |o| {
                o.text("{\\rtf1\\deff0{\\fonttbl{\\f0 Arial;}}\\f0 Look \\b here\\b0\\par there}");
            });
            o.f64s(&[0.0; 2]).plane(up.0, up.1, up.2);
        });
        o.i32(2).f64s(&[0.0, 0.0, 1.0, 2.0]);
    });
    let RhinoGeometry::Note(n) = read::shape_of("leader", &l.0, 7).unwrap() else {
        panic!("not a note");
    };
    assert_eq!((n.text.as_str(), n.height), ("Look here\nthere", None));
    assert_eq!(n.points, [[5.0, 0.0, 0.0], [5.0, 1.0, 2.0]]);
}

#[test]
fn rich_text_is_read_as_plain() {
    assert_eq!(read::plain("as it is"), "as it is");
    assert_eq!(
        read::plain("{\\rtf1 45\\'b0 \\u8960?5 \\{a\\}}"),
        "45° ⌀5 {a}"
    );
    assert_eq!(
        read::plain("{\\rtf1{\\colortbl;\\red0;}{\\*\\x no}yes}"),
        "yes"
    );
}
