use super::*;
use std::collections::HashMap;

/// What the same drawing says as DXF, by handle: its kind, its layer, and its
/// codes.
fn truth(text: &str) -> HashMap<u64, (String, String, Vec<(i32, String)>)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = HashMap::new();
    let mut now: (String, Vec<(i32, String)>) = Default::default();
    let mut section = String::new();
    let mut done = |now: &mut (String, Vec<(i32, String)>), section: &str| {
        let (kind, codes) = std::mem::take(now);
        let get = |c: i32| codes.iter().find(|p| p.0 == c).map(|p| p.1.clone());
        if matches!(section, "ENTITIES" | "BLOCKS")
            && let Some(h) = get(5).and_then(|h| u64::from_str_radix(&h, 16).ok())
        {
            out.insert(h, (kind, get(8).unwrap_or_default(), codes));
        }
    };
    for w in lines.chunks_exact(2) {
        let code: i32 = w[0].parse().unwrap();
        if code == 0 {
            done(&mut now, &section);
            now.0 = w[1].into();
        } else {
            if now.0 == "SECTION" && code == 2 {
                section = w[1].into();
            }
            now.1.push((code, w[1].into()));
        }
    }
    done(&mut now, &section);
    out
}

#[test]
fn drawings_say_what_their_twins_do() {
    let Ok(dir) = std::env::var("THREERS_DWG") else {
        eprintln!("skipped: THREERS_DWG names no directory");
        return;
    };
    let mut bad = 0;
    for f in std::fs::read_dir(dir).unwrap() {
        let f = f.unwrap().path();
        if f.extension().is_none_or(|e| e != "dwg") {
            continue;
        }
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let d = match Drawing::parse(&std::fs::read(&f).unwrap()) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{name}: {e}");
                bad += 1;
                continue;
            }
        };
        let blocks: usize = d.blocks.iter().map(|b| b.entities.len()).sum();
        eprintln!(
            "{name}: {} layers, {} entities, {} on paper, {blocks} in blocks, {} strokes, {:?}",
            d.layers.len(),
            d.entities.len(),
            d.paper.len(),
            d.strokes(0.01).len(),
            d.skipped
        );
        let Ok(text) = std::fs::read(f.with_extension("dxf")) else {
            continue;
        };
        let truth = truth(&String::from_utf8_lossy(&text));
        let all = d
            .entities
            .iter()
            .chain(&d.paper)
            .chain(d.blocks.iter().flat_map(|b| &b.entities));
        let (mut seen, mut off) = (0, 0);
        for e in all {
            let Some((kind, layer, codes)) = truth.get(&e.handle) else {
                continue;
            };
            seen += 1;
            let at = |c: i32| -> [f64; 3] {
                [0, 10, 20].map(|k| {
                    let p = codes.iter().find(|p| p.0 == c + k);
                    p.map_or(0.0, |p| p.1.parse().unwrap())
                })
            };
            let num = |c: i32| {
                codes
                    .iter()
                    .find(|p| p.0 == c)
                    .map_or(0.0, |p| p.1.parse::<f64>().unwrap())
            };
            let near = |a: [f64; 3], b: [f64; 3]| {
                (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6 * (1.0 + b[k].abs()))
            };
            let up = codes.iter().any(|p| p.0 == 210);
            let fine = match &e.shape {
                Shape::Line(a, b) => kind == "LINE" && near(*a, at(10)) && near(*b, at(11)),
                Shape::Point(p) => kind == "POINT" && near(*p, at(10)),
                Shape::Ray { from, way, .. } => near(*from, at(10)) && near(*way, at(11)),
                Shape::Ellipse {
                    center,
                    major,
                    start,
                    end,
                    ..
                } => {
                    let r = major.iter().map(|x| x * x).sum::<f64>().sqrt();
                    match kind.as_str() {
                        "CIRCLE" => up || near(*center, at(10)) && (r - num(40)).abs() < 1e-9,
                        "ARC" => {
                            let a = [(num(50), *start), (num(51), *end)];
                            up || near(*center, at(10))
                                && a.iter()
                                    .all(|(a, b)| ((a.to_radians() - b).sin()).abs() < 1e-9)
                        }
                        "ELLIPSE" => near(*center, at(10)) && near(*major, at(11)),
                        _ => false,
                    }
                }
                Shape::Polyline { points, closed, .. } => match kind.as_str() {
                    "LWPOLYLINE" => {
                        let n = num(90) as usize;
                        let p = at(10);
                        points.len() == n
                            && *closed == (num(70) as i32 & 1 == 1)
                            && (up || near([p[0], p[1], num(38)], points[0]))
                    }
                    "POLYLINE" | "LEADER" => !points.is_empty(),
                    _ => false,
                },
                Shape::Spline { .. } => {
                    // By where it goes: one through points has other knots.
                    let all = |c: i32| {
                        codes
                            .iter()
                            .filter(move |p| p.0 == c)
                            .map(|p| p.1.parse::<f64>().unwrap())
                    };
                    let other = Shape::Spline {
                        degree: num(71) as usize,
                        knots: all(40).collect(),
                        control: all(10)
                            .zip(all(20))
                            .zip(all(30))
                            .map(|((x, y), z)| [x, y, z])
                            .collect(),
                        weights: all(41).collect(),
                    };
                    let (a, b) = (e.shape.points(1e-3), other.points(1e-3));
                    let gap = |p: &[f64; 3]| {
                        let to = |w: &[[f64; 3]]| {
                            let d = [0, 1, 2].map(|k| w[1][k] - w[0][k]);
                            let c = [0, 1, 2].map(|k| p[k] - w[0][k]);
                            let l = d.iter().map(|x| x * x).sum::<f64>().max(1e-300);
                            let t = ((0..3).map(|k| c[k] * d[k]).sum::<f64>() / l).clamp(0.0, 1.0);
                            (0..3)
                                .map(|k| (c[k] - d[k] * t).powi(2))
                                .sum::<f64>()
                                .sqrt()
                        };
                        b.windows(2).map(to).fold(f64::MAX, f64::min)
                    };
                    let far = a.iter().map(gap).fold(0.0, f64::max);
                    kind == "SPLINE" && a.len() > 2 && far < 1e-2 + num(44)
                }
                Shape::Face(p) => near(p[0], at(10)),
                Shape::Mesh { points, .. } => !points.is_empty(),
                Shape::Hatch {
                    outlines, pattern, ..
                } => {
                    kind == "HATCH"
                        && outlines.len() == num(91) as usize
                        && codes.iter().any(|c| c.0 == 2 && c.1 == *pattern)
                }
                Shape::Text {
                    at: p,
                    height,
                    text,
                    ..
                } => {
                    let same = codes
                        .iter()
                        .any(|c| c.0 == 1 && (c.1 == *text || kind == "MTEXT"));
                    same && (*height - num(40)).abs() < 1e-9
                        && (up || near(*p, at(10)) || near(*p, at(11)))
                }
                Shape::Insert { at: p, block, .. } => {
                    let same = codes
                        .iter()
                        .any(|c| c.0 == 2 && c.1 == d.blocks[*block].name);
                    same && (up || near(*p, at(10)))
                }
                Shape::Dimension { block, size, .. } => {
                    let same = block.is_some_and(|b| {
                        codes.iter().any(|c| {
                            c.0 == 2
                                && c.1.trim_end_matches(|c: char| c.is_ascii_digit())
                                    == d.blocks[b].name
                        })
                    });
                    same && (size - num(42)).abs() < 1e-9
                }
                Shape::Acis(a) => {
                    matches!(kind.as_str(), "3DSOLID" | "REGION" | "BODY") && !a.is_empty()
                }
            };
            if !fine || d.layers[e.layer].name != *layer {
                off += 1;
                let shape: String = format!("{:?}", e.shape).chars().take(150).collect();
                eprintln!(
                    "  {:x} {kind} on {layer}: {shape} on {}",
                    e.handle, d.layers[e.layer].name
                );
            }
        }
        eprintln!("  {seen} of {} seen, {off} off", truth.len());
        bad += off;
    }
    assert_eq!(bad, 0);
}

/// Files bent in one place are refused, or read in part, and that is all.
#[test]
fn bent_files_do_not_panic() {
    let mut files = vec![small()];
    if let Ok(dir) = std::env::var("THREERS_DWG") {
        for f in [
            "sample_2000.dwg",
            "sample_2018.dwg",
            "example_2013.dwg",
            "example_2007.dwg",
        ] {
            files.extend(std::fs::read(format!("{dir}/{f}")));
        }
    }
    let mut seed = 7u64;
    for data in files {
        for _ in 0..400 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let mut bent = data.clone();
            let at = (seed >> 20) as usize % bent.len();
            bent[at] ^= (seed >> 50) as u8 | 1;
            if let Ok(d) = Drawing::parse(&bent) {
                let _ = d.strokes(0.1);
            }
            let _ = Drawing::parse(&data[..at]);
        }
    }
}

/// Writes what [`bits::Bits`] reads.
#[derive(Default)]
struct Pen(Vec<bool>);

impl Pen {
    fn raw(&mut self, x: u64, n: usize) -> &mut Self {
        (0..n).rev().for_each(|i| self.0.push(x >> i & 1 == 1));
        self
    }

    fn bytes(&mut self, b: &[u8]) -> &mut Self {
        b.iter().for_each(|b| {
            self.raw(u64::from(*b), 8);
        });
        self
    }

    fn rd(&mut self, x: f64) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }

    fn bd(&mut self, x: f64) -> &mut Self {
        if x == 0.0 {
            self.raw(2, 2)
        } else {
            self.raw(0, 2).rd(x)
        }
    }

    fn bs(&mut self, x: u16) -> &mut Self {
        self.raw(0, 2).bytes(&x.to_le_bytes())
    }

    fn text(&mut self, s: &str) -> &mut Self {
        self.bs(s.len() as u16).bytes(s.as_bytes())
    }

    fn handle(&mut self, code: u8, x: u8) -> &mut Self {
        self.bytes(&[code << 4 | 1, x])
    }

    fn done(&self) -> Vec<u8> {
        let bit = |b: &bool, i: usize| u8::from(*b) << (7 - i);
        let byte = |c: &[bool]| c.iter().enumerate().map(|(i, b)| bit(b, i)).sum();
        self.0.chunks(8).map(byte).collect()
    }
}

/// An object of the 2000 format.
fn packed_object(kind: u16, handle: u8, what: &Pen, links: &Pen) -> Vec<u8> {
    let mut head = Pen::default();
    head.bs(kind);
    let mut rest = Pen::default();
    rest.handle(0, handle).bs(0);
    rest.0.extend(&what.0);
    let bits = head.0.len() + 32 + rest.0.len();
    head.bytes(&(bits as u32).to_le_bytes());
    head.0.extend(&rest.0);
    head.0.extend(&links.0);
    let body = head.done();
    let mut out = (body.len() as u16).to_le_bytes().to_vec();
    out.extend(body);
    out.extend([0, 0]);
    out
}

/// What each entity starts with: where it is, and its colour.
fn common(mode: u64, color: u16) -> Pen {
    let mut p = Pen::default();
    p.raw(0, 1).raw(mode, 2).raw(2, 2).raw(1, 1).bs(color);
    p.raw(1, 2).raw(0, 4).raw(2, 2).bytes(&[0]);
    p
}

/// A drawing of the 2000 format: a layer, a block with a line in it, the block
/// put in the model twice as big and turned, and an outline with a round side.
fn small() -> Vec<u8> {
    let mut objects: Vec<(u8, Vec<u8>)> = Vec::new();
    let links = |layer: u8, owner: Option<u8>, more: Option<u8>| {
        let mut p = Pen::default();
        if let Some(o) = owner {
            p.handle(4, o);
        }
        p.handle(3, 0).handle(5, layer);
        if let Some(m) = more {
            p.handle(5, m);
        }
        p
    };
    let mut p = Pen::default();
    p.raw(2, 2)
        .text("Walls \\U+00C4")
        .raw(0, 1)
        .bs(0)
        .raw(0, 1)
        .bs(0)
        .bs(1);
    objects.push((0x10, packed_object(51, 0x10, &p, &Pen::default())));
    let mut p = Pen::default();
    p.raw(2, 2).text("Door").raw(0, 1).bs(0).raw(0, 1).raw(0, 5);
    p.bd(1.0).bd(0.0).bd(0.0);
    objects.push((0x11, packed_object(49, 0x11, &p, &Pen::default())));
    // From (1, 0) to (3, 0), on the block's base.
    let mut p = common(0, 0);
    p.raw(1, 1)
        .rd(1.0)
        .raw(3, 2)
        .rd(3.0)
        .rd(0.0)
        .raw(0, 2)
        .raw(1, 1)
        .raw(1, 1);
    objects.push((
        0x12,
        packed_object(19, 0x12, &p, &links(0x10, Some(0x11), None)),
    ));
    let mut p = common(2, 5);
    p.bd(10.0).bd(20.0).bd(0.0).raw(2, 2).rd(2.0);
    p.bd(std::f64::consts::FRAC_PI_2)
        .bd(0.0)
        .bd(0.0)
        .raw(1, 2)
        .raw(0, 1);
    objects.push((
        0x13,
        packed_object(7, 0x13, &p, &links(0x10, None, Some(0x11))),
    ));
    // A half circle and its chord.
    let mut p = common(2, 256);
    p.bs(512 | 16).raw(1, 2).bytes(&[2]).raw(1, 2).bytes(&[2]);
    p.rd(0.0)
        .rd(0.0)
        .raw(3, 2)
        .rd(4.0)
        .raw(0, 2)
        .bd(1.0)
        .bd(0.0);
    objects.push((0x14, packed_object(77, 0x14, &p, &links(0x10, None, None))));
    let mut out = b"AC1015".to_vec();
    out.resize(0x15, 0);
    out.extend(3u32.to_le_bytes());
    let table = out.len();
    out.resize(table + 27 + 32, 0);
    let mut map = Vec::new();
    let (mut last, mut place) = (0u8, 0i64);
    for (h, o) in &objects {
        let at = out.len() as i64;
        map.push(h - last);
        let by = at - place;
        map.extend([(by & 0x7f) as u8 | 0x80, (by >> 7) as u8 & 0x3f]);
        (last, place) = (*h, at);
        out.extend(o);
    }
    let from = out.len();
    out.extend((map.len() as u16 + 2).to_be_bytes());
    out.extend(map);
    out.extend([0, 0, 0, 2, 0, 0]);
    for (i, (k, at, size)) in [(0, 0, 0), (1, table + 27, 20), (2, from, out.len() - from)]
        .into_iter()
        .enumerate()
    {
        out[table + 9 * i] = k;
        out[table + 9 * i + 1..][..4].copy_from_slice(&(at as u32).to_le_bytes());
        out[table + 9 * i + 5..][..4].copy_from_slice(&(size as u32).to_le_bytes());
    }
    out
}

#[test]
fn a_block_is_drawn_where_it_is_put() {
    let d = Drawing::parse(&small()).unwrap();
    assert!(d.skipped.is_empty(), "{:?}", d.skipped);
    assert_eq!(d.layers[0].name, "Walls Ä");
    assert_eq!(d.layers[0].color, [255, 0, 0]);
    assert_eq!(
        (d.blocks[0].name.as_str(), d.blocks[0].entities.len()),
        ("Door", 1)
    );
    let s = d.strokes(1e-3);
    assert_eq!(s.len(), 2);
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-9);
    // Its base at the insert, twice as long, a quarter round; its colour the
    // insert's, as the line is by block.
    assert!(near(s[0].points[0], [10.0, 20.0, 0.0]), "{:?}", s[0].points);
    assert!(near(s[0].points[1], [10.0, 24.0, 0.0]));
    assert_eq!(s[0].color, [0, 0, 255]);
    // A bulge of one is half a circle, to the right of its way.
    let low = s[1].points.iter().map(|p| p[1]).fold(0.0, f64::min);
    assert!((low + 2.0).abs() < 2e-3, "{low}");
    assert!(s[1]
        .points
        .iter()
        .all(|p| ((p[0] - 2.0).hypot(p[1]) - 2.0).abs() < 1e-9 || p[1] == 0.0));
    assert!(near(s[1].points[0], s[1].points[s[1].points.len() - 1]));
}

#[test]
fn other_files_are_refused_by_name() {
    let why = |d: &[u8]| Drawing::parse(d).unwrap_err().0;
    assert!(Drawing::parse(b"AC1021").is_err());
    assert!(why(b"AC1014").contains("before 2000"));
    assert!(why(b"%PDF-1").contains("no DWG"));
    assert!(Drawing::parse(b"AC1032").is_err());
}

#[test]
fn colours_by_number_are_the_usual_ones() {
    assert_eq!(indexed(10), [255, 0, 0]);
    assert_eq!(indexed(11), [255, 127, 127]);
    assert_eq!(indexed(90), [0, 255, 0]);
    assert_eq!(indexed(174), [0, 0, 127]);
    assert_eq!(indexed(255), [255, 255, 255]);
}

/// The same solid is in each of the formats, as text and as bytes.
#[cfg(feature = "sat")]
#[test]
fn solids_in_drawings_are_solids() {
    let Ok(dir) = std::env::var("THREERS_DWG") else {
        eprintln!("skipped: THREERS_DWG names no directory");
        return;
    };
    for year in [2000, 2004, 2007, 2010, 2013, 2018] {
        let data = std::fs::read(format!("{dir}/example_{year}.dwg")).unwrap();
        let d = Drawing::parse(&data).unwrap();
        let all: Vec<_> = (d.entities.iter())
            .filter_map(|e| match &e.shape {
                Shape::Acis(a) => Some(crate::sat::read(a, 0.1).unwrap()),
                _ => None,
            })
            .collect();
        assert_eq!(all.len(), 3);
        assert!(all
            .iter()
            .all(|m| m.skipped.is_empty() && m.bodies.len() == 1));
        let solid = all.iter().find(|m| m.bodies[0].solid).unwrap();
        let volume = crate::cad::mass(&solid.bodies[0].body, 0.1).unwrap().volume;
        assert!((volume - 4242.465648).abs() < 1e-3, "{year}: {volume}");
    }
}

/// One of each thing drawn, and the same through a file.
#[test]
fn what_is_written_is_read_again() {
    let layer = |name: &str, color, visible| Layer {
        name: name.into(),
        color,
        visible,
    };
    let e = |layer: usize, color, shape| Entity {
        handle: 0,
        layer,
        color,
        visible: true,
        shape,
    };
    let slope = {
        let s = 0.5f64.sqrt();
        [0.0, -s, s]
    };
    let text = |text: &str, align| Shape::Text {
        text: text.into(),
        at: [5.0, 6.0, 0.0],
        height: 2.5,
        along: [0.6, 0.8, 0.0],
        up: [0.0, 0.0, 1.0],
        align,
    };
    let line = |bulges: Vec<f64>, closed, points: Vec<[f64; 3]>| Shape::Polyline {
        points,
        bulges,
        up: [0.0, 0.0, 1.0],
        closed,
    };
    let square = vec![
        [0.0, 0.0, 3.0],
        [10.0, 0.0, 3.0],
        [10.0, 10.0, 3.0],
        [0.0, 10.0, 3.0],
    ];
    let round = |major, minor, start, end| Shape::Ellipse {
        center: [1.0, 2.0, 3.0],
        major,
        minor,
        start,
        end,
    };
    let spline = |weights: Vec<f64>| Shape::Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        control: vec![[0.0; 3], [1.0, 2.0, 0.0], [3.0, 2.0, 1.0], [4.0, 0.0, 0.0]],
        weights,
    };
    let fill = |solid, lines: Vec<HatchLine>, outlines| Shape::Hatch {
        pattern: if solid { "SOLID" } else { "ANSI31" }.into(),
        solid,
        outlines,
        lines,
    };
    let strip = HatchLine {
        angle: std::f64::consts::FRAC_PI_4,
        at: [1.0, 0.0],
        step: [-2.245, 2.245],
        dashes: vec![1.5, -0.5],
    };
    let full = std::f64::consts::TAU;
    let high = [
        [2.0 * slope[0], 2.0 * slope[1], 2.0 * slope[2]],
        [0.0, 1.0, 0.0],
    ];
    let own = vec![
        e(
            1,
            Color::ByBlock,
            Shape::Line([1.0, 0.0, 0.0], [3.0, 0.0, 0.0]),
        ),
        e(
            0,
            Color::ByLayer,
            Shape::Face(vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 1.0]]),
        ),
    ];
    let all = vec![
        Shape::Point([1.0, 2.0, 3.0]),
        Shape::Line([0.0; 3], [1.5, 2.5, 3.5]),
        Shape::Ray {
            from: [1.0, 1.0, 0.0],
            way: [0.6, 0.8, 0.0],
            both: false,
        },
        Shape::Ray {
            from: [1.0, 1.0, 0.0],
            way: [0.0, 1.0, 0.0],
            both: true,
        },
        round([2.0, 0.0, 0.0], [0.0, 2.0, 0.0], 0.0, full),
        round([1.2, 1.6, 0.0], [-1.6, 1.2, 0.0], 0.5, 2.0),
        round(high[0], [2.0, 0.0, 0.0], 0.25, 1.5),
        round([4.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0, 5.0),
        // The shorter half first, and then two that are not square.
        round([1.0, 0.0, 0.0], [0.0, 4.0, 0.0], 1.0, 5.0),
        round([2.0, 0.0, 0.0], [1.0, 1.0, 0.0], 0.0, 2.0),
        line(vec![], false, square.clone()),
        line(vec![0.0, 0.5, -1.0, 0.0], true, square.clone()),
        line(
            vec![],
            true,
            vec![[0.0; 3], [1.0, 0.0, 2.0], [0.0, 1.0, 5.0], [7.0; 3]],
        ),
        spline(vec![]),
        spline(vec![1.0, 0.5, 2.0, 1.0]),
        Shape::Face(square.clone()),
        Shape::Mesh {
            points: square.clone(),
            faces: vec![vec![0, 1, 2], vec![0, 2, 3]],
        },
        fill(
            true,
            vec![],
            vec![vec![line(vec![0.5, 0.0, 0.0, 0.0], true, square.clone())]],
        ),
        fill(
            false,
            vec![strip],
            vec![vec![
                round([3.0, 0.0, 0.0], [0.0, 3.0, 0.0], 0.0, std::f64::consts::PI),
                Shape::Line([-2.0, 2.0, 3.0], [4.0, 2.0, 3.0]),
            ]],
        ),
        text("Größe 12 \u{2300}", (0, 0)),
        text("middle", (1, 2)),
        text("two\nlines {\\}", (2, 3)),
        Shape::Insert {
            block: 0,
            axes: [[0.0, 2.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 3.0]],
            at: [10.0, 20.0, 1.0],
            grid: (1, 1, [0.0; 2]),
        },
        // Mirrored, and four of them.
        Shape::Insert {
            block: 0,
            axes: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            at: [0.0; 3],
            grid: (2, 2, [5.0, 6.0]),
        },
    ];
    let mut d = Drawing {
        version: 2000,
        layers: vec![
            layer("0", [255; 3], true),
            layer("Wände", [255, 0, 0], true),
            layer("off", [0, 255, 255], false),
        ],
        blocks: vec![Block {
            name: "Tür".into(),
            base: [1.0, 0.0, 0.0],
            entities: own,
        }],
        entities: all
            .iter()
            .map(|s| e(1, Color::ByLayer, s.clone()))
            .collect(),
        ..Default::default()
    };
    d.entities[0].color = Color::Rgb([0, 0, 254]);
    d.entities[1].visible = false;
    d.paper = vec![e(2, Color::ByLayer, Shape::Point([7.0, 0.0, 0.0]))];
    let file = d.write().unwrap();
    // For other programs to try: set `THREERS_WRITTEN` to a folder.
    if let Ok(dir) = std::env::var("THREERS_WRITTEN") {
        std::fs::write(format!("{dir}/made.dwg"), &file.data).unwrap();
    }
    assert!(file.left.is_empty(), "{:?}", file.left);
    let now = Drawing::parse(&file.data).unwrap();
    assert!(now.skipped.is_empty(), "{:?}", now.skipped);
    assert_eq!(now.layers, d.layers);
    assert_eq!(now.paper.len(), 1);
    assert_eq!(now.entities.len(), d.entities.len());
    assert_eq!(now.entities[0].color, Color::Rgb([0, 0, 255]));
    assert!(!now.entities[1].visible);
    let (was, is) = (d.strokes(1e-3), now.strokes(1e-3));
    assert_eq!(was.len(), is.len());
    for (a, b) in was.iter().zip(&is) {
        assert_eq!((a.layer, a.color), (b.layer, b.color));
        // An ellipse may begin at the same place with other halves.
        for i in [0, a.points.len() - 1] {
            let j = if i == 0 { 0 } else { b.points.len() - 1 };
            let off = (0..3).map(|k| (a.points[i][k] - b.points[j][k]).abs());
            let off = off.fold(0.0, f64::max);
            assert!(off < 1e-9, "{:?} {:?}", a.points[i], b.points[j]);
        }
    }
    for (a, b) in d.entities.iter().zip(&now.entities) {
        match (&a.shape, &b.shape) {
            (Shape::Ellipse { .. }, Shape::Ellipse { .. }) => {}
            (Shape::Text { text, at, .. }, Shape::Text { text: t, at: p, .. }) => {
                assert_eq!(text, t);
                assert!((0..3).all(|k| (at[k] - p[k]).abs() < 1e-12));
            }
            (Shape::Hatch { lines, .. }, Shape::Hatch { lines: l, .. }) => assert_eq!(lines, l),
            (Shape::Insert { grid, .. }, Shape::Insert { grid: g, .. }) => assert_eq!(grid, g),
            (a, b) => assert_eq!(a, b),
        }
    }
    // Once more, and it is the same.
    assert_eq!(now.write().unwrap().data.len(), file.data.len());
}

#[test]
fn files_that_would_not_do_are_not_written() {
    let why = |d: &Drawing| d.write().unwrap_err().0;
    let mut d = Drawing::parse(&small()).unwrap();
    assert!(d.write().unwrap().left.is_empty());
    d.entities[0].shape = Shape::Point([f64::NAN, 0.0, 0.0]);
    assert_eq!(d.write().unwrap().left["a number of it is none"], 1);
    d.entities[0].shape = Shape::Acis(b"21200 0 0 0".to_vec());
    assert_eq!(d.write().unwrap().left.len(), 1);
    d.blocks[0].entities[0].shape = Shape::Dimension {
        block: Some(0),
        text: String::new(),
        size: 1.0,
    };
    assert!(why(&d).contains("holds itself"));
    d.blocks.clear();
    d.layers.push(d.layers[0].clone());
    assert!(why(&d).contains("two of the name"));
}

/// Real drawings of each year, written and read again, look the same.
#[test]
fn real_drawings_are_written_again() {
    let Ok(dir) = std::env::var("THREERS_DWG") else {
        eprintln!("skipped: THREERS_DWG names no directory");
        return;
    };
    for year in [2000, 2004, 2007, 2010, 2013, 2018] {
        let data = std::fs::read(format!("{dir}/example_{year}.dwg")).unwrap();
        let d = Drawing::parse(&data).unwrap();
        let file = d.write().unwrap();
        if let Ok(out) = std::env::var("THREERS_WRITTEN") {
            std::fs::write(format!("{out}/again_{year}.dwg"), &file.data).unwrap();
        }
        let now = Drawing::parse(&file.data).unwrap();
        let left: usize = file.left.values().sum();
        let count = |d: &Drawing| {
            d.entities.len()
                + d.paper.len()
                + d.blocks.iter().map(|b| b.entities.len()).sum::<usize>()
        };
        assert!(now.skipped.is_empty(), "{year}: {:?}", now.skipped);
        assert_eq!(count(&now) + left, count(&d), "{year}");
        let long = |d: &Drawing| -> f64 {
            let all = d.strokes(1e-2);
            let each = all.iter().flat_map(|s| s.points.windows(2));
            each.map(|w| {
                (0..3)
                    .map(|k| (w[0][k] - w[1][k]).powi(2))
                    .sum::<f64>()
                    .sqrt()
            })
            .sum()
        };
        let (a, b) = (long(&d), long(&now));
        assert!((a - b).abs() < 1e-3 * a, "{year}: {a} {b}");
    }
}
