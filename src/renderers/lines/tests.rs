use super::*;
use crate::cameras::{OrthographicCamera, PerspectiveCamera};
use crate::core::{Mesh, Object3D};
use crate::geometries::{BoxGeometry, PlaneGeometry, SphereGeometry};
use crate::materials::BasicMaterial;

fn white() -> crate::materials::Material {
    BasicMaterial::new(Color::new(1.0, 1.0, 1.0)).into()
}

/// A camera without perspective, looking down −z at a 4 × 4 window: 100
/// pixels to the unit on a 400 × 400 picture.
fn front() -> OrthographicCamera {
    let mut c = OrthographicCamera::new(-2.0, 2.0, 2.0, -2.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 0.0, 10.0);
    c.look_at(Vector3::ZERO);
    c
}

fn options(f: impl Fn(&mut LineOptions)) -> LineRenderer {
    let mut o = LineOptions::default();
    f(&mut o);
    LineRenderer::new(400, 400).with_options(o)
}

#[test]
fn a_cube_from_the_front_is_a_square() {
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        BoxGeometry::new(2.0, 2.0, 2.0),
        white(),
    )));
    let art = LineRenderer::new(400, 400).render(&mut scene, &front());
    // The outline: four edges of 200 pixels, joined into one closed stroke.
    assert!((art.length(LineKind::Silhouette) - 800.0).abs() < 1.0);
    let outline: Vec<&Stroke> = art
        .strokes
        .iter()
        .filter(|s| s.kind == LineKind::Silhouette)
        .collect();
    assert_eq!(outline.len(), 1);
    assert!(outline[0].closed());
    // No diagonals of the triangles, and nothing of the back.
    assert_eq!(art.length(LineKind::Crease), 0.0);
    assert_eq!(art.length(LineKind::Border), 0.0);
    for s in &art.strokes {
        for p in &s.points {
            let on = |v: f32| (v - 100.0).abs() < 0.5 || (v - 300.0).abs() < 0.5;
            assert!(on(p.x) || on(p.y), "{p:?}");
        }
    }
}

#[test]
fn a_cube_from_a_corner_shows_nine_edges() {
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        white(),
    )));
    let mut camera = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    camera.position = Vector3::new(3.0, 2.5, 4.0);
    camera.look_at(Vector3::ZERO);
    let seen = LineRenderer::new(400, 400).render(&mut scene, &camera);
    assert!(seen.length(LineKind::Silhouette) > 0.0);
    assert!(seen.length(LineKind::Crease) > 0.0);
    assert_eq!(seen.hidden_length(), 0.0);
    // Six edges round the outline in one stroke; three creases to the near
    // corner, which meet there and so stay three.
    let count = |k| seen.strokes.iter().filter(|s| s.kind == k).count();
    assert_eq!(count(LineKind::Silhouette), 1);
    assert_eq!(count(LineKind::Crease), 3);
    // With hidden lines: the three edges to the far corner as well.
    let all = options(|o| o.hidden = true).render(&mut scene, &camera);
    let hidden: Vec<&Stroke> = all.strokes.iter().filter(|s| s.hidden).collect();
    assert_eq!(hidden.len(), 3);
    assert!(hidden.iter().all(|s| s.kind == LineKind::Crease));
    assert!((all.length(LineKind::Crease) - seen.length(LineKind::Crease)).abs() < 1.0);
}

#[test]
fn a_sphere_has_a_round_outline_and_no_creases() {
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        SphereGeometry::new(1.0, 48, 24),
        white(),
    )));
    let art = LineRenderer::new(400, 400).render(&mut scene, &front());
    assert_eq!(art.length(LineKind::Crease), 0.0);
    let round = std::f32::consts::TAU * 100.0;
    let got = art.length(LineKind::Silhouette);
    assert!((got - round).abs() < round * 0.03, "{got} for {round}");
    for s in art
        .strokes
        .iter()
        .filter(|s| s.kind == LineKind::Silhouette)
    {
        for p in &s.points {
            let r = (p.x - 200.0).hypot(p.y - 200.0);
            assert!((r - 100.0).abs() < 2.0, "{r}");
        }
    }
}

#[test]
fn what_is_in_front_hides_what_is_behind() {
    let mut scene = Scene::new();
    // A sheet, and behind it a wider one: the near sheet covers the middle
    // of the far one's top and bottom rims.
    let mut near = Object3D::mesh(Mesh::new(PlaneGeometry::new(1.0, 3.0), white()));
    near.position = Vector3::new(0.0, 0.0, 1.0);
    scene.add(near);
    scene.add(Object3D::mesh(Mesh::new(
        PlaneGeometry::new(3.0, 1.0),
        white(),
    )));
    let art = LineRenderer::new(400, 400).render(&mut scene, &front());
    // Near: 2 × (100 + 300). Far: 2 × (300 + 100), less the 100 hidden of
    // each long rim.
    let got = art.length(LineKind::Border);
    assert!((got - (800.0 + 800.0 - 200.0)).abs() < 2.0, "{got}");
    let both = options(|o| o.hidden = true).render(&mut scene, &front());
    assert!(
        (both.hidden_length() - 200.0).abs() < 2.0,
        "{}",
        both.hidden_length()
    );
    assert!((both.length(LineKind::Border) - got).abs() < 1e-3);
    // Without borders there is nothing to draw of two sheets seen flat on.
    let none = options(|o| o.borders = false).render(&mut scene, &front());
    assert!(none.strokes.is_empty());
}

#[test]
fn objects_that_pass_through_each_other_get_a_line() {
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        PlaneGeometry::new(2.0, 2.0),
        white(),
    )));
    // A second sheet on edge through the first, turned to be seen.
    let mut through = Object3D::mesh(Mesh::new(PlaneGeometry::new(1.0, 1.0), white()));
    through.set_rotation_from_axis_angle(Vector3::UP, std::f32::consts::FRAC_PI_2);
    scene.add(through);
    let mut camera = front();
    camera.position = Vector3::new(6.0, 0.0, 8.0);
    camera.look_at(Vector3::ZERO);
    let plain = LineRenderer::new(400, 400).render(&mut scene, &camera);
    assert_eq!(plain.length(LineKind::Intersection), 0.0);
    let art = options(|o| o.intersections = true).render(&mut scene, &camera);
    // They meet along x = z = 0 for y from −½ to ½: upright, 100 pixels.
    let lines: Vec<&Stroke> = art
        .strokes
        .iter()
        .filter(|s| s.kind == LineKind::Intersection)
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!((lines[0].length() - 100.0).abs() < 1.0);
    for p in &lines[0].points {
        assert!((p.x - 200.0).abs() < 0.5);
    }
}

#[test]
fn triangles_cross_along_a_line() {
    let v = Vector3::new;
    let flat = [v(-1.0, 0.0, -1.0), v(1.0, 0.0, -1.0), v(0.0, 0.0, 1.0)];
    let up = [v(0.0, -1.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 1.0, 0.5)];
    let (p, q) = triangle_crossing(&flat, &up).unwrap();
    let (lo, hi) = if p.z < q.z { (p, q) } else { (q, p) };
    assert!(lo.distance_to(v(0.0, 0.0, 0.0)) < 1e-5, "{lo:?}");
    assert!(hi.distance_to(v(0.0, 0.0, 0.25)) < 1e-5, "{hi:?}");
    // Apart, and in one plane.
    let off = up.map(|p| p + v(5.0, 0.0, 0.0));
    assert!(triangle_crossing(&flat, &off).is_none());
    assert!(triangle_crossing(&flat, &flat.map(|p| p + v(0.1, 0.0, 0.0))).is_none());
}

#[test]
fn strokes_are_written_as_svg() {
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        white(),
    )));
    let mut camera = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
    camera.position = Vector3::new(3.0, 2.5, 4.0);
    camera.look_at(Vector3::ZERO);
    let art = options(|o| o.hidden = true).render(&mut scene, &camera);
    let mut styles = LineStyles {
        crease: LineStyle::new(Color::new(1.0, 0.0, 0.0), 0.5),
        ..LineStyles::default()
    };
    let svg = art.to_svg(&styles);
    assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
    assert!(svg.contains("viewBox=\"0 0 400 400\""));
    assert!(svg.contains("fill=\"#ffffff\""));
    // A group a kind: hidden first and dashed, creases red, outline last.
    let at = |s: &str| svg.find(s).unwrap_or_else(|| panic!("no {s}"));
    assert!(at("stroke-dasharray=\"4 3\"") < at("stroke=\"#ff0000\""));
    assert!(at("stroke=\"#ff0000\"") < at("stroke=\"#000000\" stroke-width=\"2\""));
    assert_eq!(svg.matches("<g ").count(), 3);
    assert_eq!(svg.matches("<path").count(), art.strokes.len());
    // The closed outline closes its path.
    assert_eq!(svg.matches("Z\"").count(), 1);
    // No paper, as a group to lay over other fills.
    styles.background = None;
    assert!(!art.to_svg(&styles).contains("<rect"));
    assert!(art.to_group(&styles).starts_with("<g "));
}
