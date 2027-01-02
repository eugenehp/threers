use super::*;

/// How much is in it.
fn volume(b: &SatBody) -> f64 {
    crate::cad::mass(&b.body, 1e-3).map_or(f64::NAN, |m| m.volume)
}

#[test]
fn files_of_other_programs() {
    let Ok(dir) = std::env::var("THREERS_SAT") else {
        eprintln!("skipped: THREERS_SAT names no directory");
        return;
    };
    for f in std::fs::read_dir(dir).unwrap() {
        let f = f.unwrap().path();
        if !f.extension().is_some_and(|e| e == "sat" || e == "sab") {
            continue;
        }
        let m = read(&std::fs::read(&f).unwrap(), 1e-2);
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        match m {
            Ok(m) if m.skipped.is_empty() && m.bodies.iter().all(|b| b.solid) => {}
            Ok(m) => {
                let b = m
                    .bodies
                    .iter()
                    .map(|b| (b.solid, b.body.faces().len(), volume(b), b.color));
                eprintln!(
                    "{name} v{} {:?} {:?}",
                    m.version,
                    b.collect::<Vec<_>>(),
                    m.skipped
                );
            }
            Err(e) => eprintln!("ZZ {name}: {e}"),
        }
    }
}

const HEAD: &str = "400 0 1 0\n4 test 3 1.0 24 Mon Jan 01 00:00:00 2024\n1 1e-6 1e-10\n";

/// A body of a pipe's wall and its two ends, from 0 to 5 up z and 2 wide, with
/// no seam in its wall: a ring at each end and that is all.
fn can(wall: &str, turned: &str) -> String {
    let place = if turned.is_empty() { "$-1" } else { "$22" };
    let mut out = format!(
        "{HEAD}body $-1 $1 $-1 {place} #
lump $-1 $-1 $2 $0 #
shell $-1 $-1 $-1 $3 $-1 $1 #
face $-1 $4 $6 $2 $-1 $8 forward single #
face $-1 $5 $9 $2 $-1 $10 forward single #
face $-1 $-1 $11 $2 $-1 $12 reversed single #
loop $-1 $7 $13 $3 #
loop $-1 $-1 $14 $3 #
{wall}
loop $-1 $-1 $15 $4 #
plane-surface $-1 0 0 5 0 0 1 1 0 0 forward_v I I I I #
loop $-1 $-1 $16 $5 #
plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #
coedge $-1 $13 $13 $16 $17 forward $6 $-1 #
coedge $-1 $14 $14 $15 $18 reversed $7 $-1 #
coedge $-1 $15 $15 $14 $18 forward $9 $-1 #
coedge $-1 $16 $16 $13 $17 reversed $11 $-1 #
edge $-1 $19 $19 $13 $20 forward #
edge $-1 $23 $23 $14 $21 forward #
vertex $-1 $17 $24 #
ellipse-curve $-1 0 0 0 0 0 1 2 0 0 1 I I #
ellipse-curve $-1 0 0 5 0 0 1 0 2 0 1 I I #
transform $-1 {} #
vertex $-1 $18 $25 #
point $-1 2 0 0 #
point $-1 0 2 5 #
",
        if turned.is_empty() { "1" } else { turned }
    );
    out.push_str("End-of-ACIS-data\n");
    out
}

const ROUND: &str = "cone-surface $-1 0 0 0 0 0 1 2 0 0 1 I I 0 1 forward I I I I #";

#[test]
fn a_pipe_without_a_seam_is_a_solid() {
    let m = read(can(ROUND, "").as_bytes(), 1e-3).unwrap();
    assert!(m.skipped.is_empty(), "{:?}", m.skipped);
    let b = &m.bodies[0];
    assert!(b.solid);
    assert!((volume(b) - 62.8319).abs() < 0.05, "{}", volume(b));
}

#[test]
fn a_body_goes_where_it_is_put_even_into_a_mirror() {
    // y and z swapped, twice as big and shifted.
    let to = "1 0 0 0 0 1 0 1 0 10 20 30 2 rotate reflect no_shear";
    let m = read(can(ROUND, to).as_bytes(), 1e-3).unwrap();
    assert!(m.skipped.is_empty(), "{:?}", m.skipped);
    let b = &m.bodies[0];
    // Inside out it would be less than nothing.
    assert!((volume(b) - 8.0 * 62.8319).abs() < 0.2, "{}", volume(b));
    let high = b
        .body
        .vertices()
        .iter()
        .map(|p| p[1])
        .fold(f64::MIN, f64::max);
    assert!((high - 30.0).abs() < 1e-9);
}

/// The same wall as a spline that closes on itself, its seam a quarter round
/// from where one of its rings starts.
#[test]
fn a_spline_wall_is_cut_where_it_closes() {
    let mut s = "spline-surface $-1 forward { exactsur nurbs 2 1 both closed open none none 5 2 \
                 0 2 1 2 2 2 3 2 4 2 0 1 5 1 "
        .to_string();
    let r = 0.5f64.sqrt();
    for z in [0, 5] {
        for (x, y, w) in [
            (2, 0, 1.0),
            (2, 2, r),
            (0, 2, 1.0),
            (-2, 2, r),
            (-2, 0, 1.0),
            (-2, -2, r),
            (0, -2, 1.0),
            (2, -2, r),
            (2, 0, 1.0),
        ] {
            s.push_str(&format!("{x} {y} {z} {w} "));
        }
    }
    s.push_str("0 } I I I I #");
    let m = read(can(&s, "").as_bytes(), 1e-3).unwrap();
    assert!(m.skipped.is_empty(), "{:?}", m.skipped);
    assert!(m.bodies[0].solid);
    assert!((volume(&m.bodies[0]) - 62.8319).abs() < 0.05);
}

#[test]
fn a_face_without_an_outline_is_all_of_its_surface() {
    for (surface, want) in [
        (
            "sphere-surface $-1 1 2 3 2 1 0 0 0 0 1 forward_v I I I I #",
            33.5103,
        ),
        (
            "torus-surface $-1 1 2 3 0 0 1 4 1 1 0 0 forward_v I I I I #",
            78.9568,
        ),
    ] {
        let text = format!(
            "{HEAD}body $-1 $1 $-1 $-1 #
lump $-1 $-1 $2 $0 #
shell $-1 $-1 $-1 $3 $-1 $1 #
face $-1 $-1 $-1 $2 $-1 $4 forward single #
{surface}
"
        );
        let m = read(text.as_bytes(), 1e-3).unwrap();
        assert!(m.bodies[0].solid, "{:?}", m.skipped);
        assert!((volume(&m.bodies[0]) - want).abs() < 2e-3 * want);
    }
}

/// The same records by their tags.
fn packed(text: &str) -> Vec<u8> {
    let r = records::parse(text.as_bytes()).unwrap();
    let mut out = b"ACIS BinaryFile".to_vec();
    for n in [400i32, 0, 1, 0] {
        out.extend(n.to_le_bytes());
    }
    let say = |out: &mut Vec<u8>, tag: u8, s: &str| {
        out.extend([tag, s.len() as u8]);
        out.extend(s.as_bytes());
    };
    let real = |out: &mut Vec<u8>, x: f64| {
        out.push(6);
        out.extend(x.to_le_bytes());
    };
    ["test", "1.0", "now"]
        .iter()
        .for_each(|s| say(&mut out, 7, s));
    [1.0, 1e-6, 1e-10].iter().for_each(|x| real(&mut out, *x));
    for r in &r.all {
        let parts: Vec<&str> = r.name.split('-').collect();
        let (end, first) = parts.split_last().unwrap();
        first.iter().for_each(|p| say(&mut out, 14, p));
        say(&mut out, 13, end);
        for t in &r.tokens {
            match t {
                records::Token::Num(x) => real(&mut out, *x),
                records::Token::Ref(i) => {
                    out.push(12);
                    out.extend(i.map_or(-1, |i| i as i32).to_le_bytes());
                }
                records::Token::Word(w) if w == "reversed" => out.push(10),
                records::Token::Word(w) if w == "nurbs" || w == "exactsur" => say(&mut out, 13, w),
                // Ranges without an end among them.
                records::Token::Word(_) => out.push(11),
                records::Token::Text(s) => say(&mut out, 7, s),
                records::Token::Open => out.push(15),
                records::Token::Close => out.push(16),
            }
        }
        out.push(17);
    }
    say(&mut out, 14, "End");
    say(&mut out, 14, "of");
    say(&mut out, 14, "ACIS");
    say(&mut out, 13, "data");
    out
}

#[test]
fn the_binary_form_says_the_same() {
    let m = read(&packed(&can(ROUND, "")), 1e-3).unwrap();
    assert!(m.bodies[0].solid, "{:?}", m.skipped);
    assert!((volume(&m.bodies[0]) - 62.8319).abs() < 0.05);
    assert_eq!((m.version, m.unit_mm), (400, Some(1.0)));
}

#[test]
fn nonsense_is_refused_without_a_panic() {
    assert!(read(b"solid", 1e-3).is_err());
    assert!(read(b"", 1e-3).is_err());
    assert!(read(can(ROUND, "").as_bytes(), 0.0).is_err());
    let whole = [can(ROUND, "").into_bytes(), packed(&can(ROUND, ""))];
    for data in &whole {
        for n in (0..data.len()).step_by(7) {
            let _ = read(&data[..n], 1e-2);
            let mut bent = data.clone();
            bent[n] = bent[n].wrapping_mul(31).wrapping_add(7);
            let _ = read(&bent, 1e-2);
        }
    }
}

#[test]
fn what_is_written_is_read_again() {
    use crate::brep::BooleanOp::{Difference, Union};
    const Z: [f64; 3] = [0.0, 0.0, 1.0];
    let block = Body::cuboid([20.0, 20.0, 10.0]);
    let bore = |x: f64| Body::cylinder([x, 0.0, -9.0], Z, 3.0, 18.0);
    let side = Body::cylinder([-20.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2.0, 40.0);
    let bored = block.boolean(&bore(0.0), Difference, 1e-3).unwrap();
    // Two bores that meet: their edge is no circle.
    let crossed = bored.boolean(&side, Difference, 1e-3).unwrap();
    let ball = Body::sphere([0.0; 3], 6.0);
    let dome = block.boolean(&Body::sphere([0.0, 0.0, 3.0], 6.0), Union, 1e-3);
    let hollow = block
        .boolean(&Body::sphere([1.0, 0.0, 0.0], 3.0), Difference, 1e-3)
        .unwrap();
    let apart = Body::cuboid([2.0; 3]).translated([30.0, 0.0, 0.0]).unwrap();
    let two = hollow.boolean(&apart, Union, 1e-3).unwrap();
    // A bent plate, its sides splines too.
    let high = |i: usize, j: usize| if (i, j) == (1, 1) { 9.0 } else { 0.0 };
    let all: Vec<[f64; 3]> = (0..9)
        .map(|k| {
            [
                5.0 * (k / 3) as f64,
                5.0 * (k % 3) as f64,
                high(k / 3, k % 3),
            ]
        })
        .collect();
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let top = crate::nurbs::NurbsSurface::new(2, 2, knots.clone(), knots, 3, 3, &all, None);
    let sheet = Body::sheet(&top.unwrap(), 1e-3);
    let bent = crate::cad::thicken(&sheet, 1.0, 0.0, 1e-3).unwrap();
    for (name, body) in [
        ("hollow", hollow),
        ("two", two),
        ("block", block),
        ("bored", bored),
        ("crossed", crossed),
        ("ball", ball),
        ("dome", dome.unwrap()),
        ("can", bore(1.0)),
        ("cup", Body::frustum([1.0, 2.0, 3.0], Z, 5.0, 3.0, 6.0)),
        ("tip", Body::frustum([0.0; 3], Z, 5.0, 0.0, 6.0)),
        (
            "ring",
            Body::torus([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 6.0, 2.0),
        ),
        ("bent", bent),
    ] {
        let was = crate::cad::mass(&body, 1e-3)
            .unwrap_or_else(|| panic!("{name} has no volume"))
            .volume;
        let faces = body.faces().len();
        let b = SatBody {
            body,
            color: Some([0.25, 0.5, 1.0]),
            solid: true,
        };
        let text = write(&[b.clone(), b], 1e-3).unwrap_or_else(|e| panic!("{name}: {e}"));
        if name == "can" {
            // The radius after the cosine, as files since ACIS 4.0 have it.
            assert!(text.contains(" 1 I I 0 1 3 forward "), "{text}");
        }
        // For other programs to try: set `THREERS_WRITTEN` to a folder.
        if let Ok(dir) = std::env::var("THREERS_WRITTEN") {
            std::fs::write(format!("{dir}/{name}.sat"), &text).unwrap();
        }
        let m = read(text.as_bytes(), 1e-3).unwrap();
        assert!(m.skipped.is_empty(), "{name}: {:?}", m.skipped);
        assert_eq!(m.bodies.len(), 2);
        let b = &m.bodies[1];
        assert!(b.solid, "{name}");
        assert_eq!(b.color, Some([0.25, 0.5, 1.0]));
        assert!(b.body.faces().len() <= faces + 1, "{name}");
        let now = volume(b);
        assert!((now / was - 1.0).abs() < 1e-3, "{name}: {now} {was}");
    }
}
