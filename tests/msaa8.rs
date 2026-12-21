//! 8x MSAA (`HeadlessBuilder::msaa_samples(8)`), where the adapter has it.
//!
//! A tilted box's edge against a 4× supersampled reference: 8 samples come
//! closer than 4. A slanted wide line (`fs_wide_lines_msaa`, which writes its
//! own sample mask over the 8x positions at this count) is drawn smooth and
//! as wide as asked. And it must really be 8: a fallback to 4 says so on
//! stderr and would pass the comparison on nothing.
//!
//! Skipped when no GPU adapter is available, or it has no 8x for these
//! formats.

use threers::prelude::*;

const N: u32 = 128;

fn box_edge() -> (Scene, PerspectiveCamera) {
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.2, 1.2, 1.2),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    cube.rotate_z(0.3);
    scene.add(cube);
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    camera.position = Vector3::new(0.0, 0.0, 3.0);
    camera.look_at(Vector3::ZERO);
    (scene, camera)
}

fn renderer(samples: u32) -> Option<HeadlessRenderer> {
    let mut hr = HeadlessRenderer::builder()
        .size(N, N)
        .msaa_samples(samples)
        .build()
        .ok()?;
    hr.set_msaa(samples);
    Some(hr)
}

fn error(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .step_by(4)
        .map(|(x, y)| x.abs_diff(*y) as f64)
        .sum::<f64>()
        / (a.len() / 4) as f64
}

#[test]
fn eight_samples_beat_four_on_an_edge() {
    let Some(mut eight) = renderer(8) else { return };
    if eight.renderer().msaa() != 8 {
        eprintln!("no 8x MSAA on this adapter; skipped");
        return;
    }
    let mut four = renderer(4).unwrap();
    assert_eq!(four.renderer().msaa(), 4);
    let (mut s, c) = box_edge();
    let truth = {
        let mut hr = HeadlessRenderer::builder()
            .size(N, N)
            .supersample(4)
            .build()
            .unwrap();
        hr.set_msaa(4);
        hr.render_accumulated(&mut s, &c, 16);
        hr.read_rgba_resolved()
    };
    let e8 = error(&eight.render_to_rgba(&mut s, &c), &truth);
    let e4 = error(&four.render_to_rgba(&mut s, &c), &truth);
    assert!(eight.renderer().last_frame_multisampled());
    eprintln!("edge against the reference: 4x {e4:.3}, 8x {e8:.3}");
    assert!(e8 < e4, "8x ({e8:.3}) is closer than 4x ({e4:.3})");
}

#[test]
fn a_wide_line_at_eight_samples() {
    let Some(mut hr) = renderer(8) else { return };
    if hr.renderer().msaa() != 8 {
        return;
    }
    let mut g = BufferGeometry::new();
    g.set_attribute(
        "position",
        BufferAttribute::new(vec![-0.8, -0.5, 0.0, 0.8, 0.4, 0.0], 3),
    );
    let m = LineBasicMaterial {
        color: Color::WHITE,
        line_width: 6.0,
        ..Default::default()
    };
    let mut scene = Scene::new();
    scene.background = Color::BLACK;
    scene.add(Object3D::line_segments(LineSegments::new(
        g,
        Material::Line(m),
    )));
    let mut c = OrthographicCamera::new(-1.0, 1.0, 1.0, -1.0, 0.1, 10.0);
    c.position = Vector3::new(0.0, 0.0, 5.0);
    c.look_at(Vector3::ZERO);
    let px = hr.render_to_rgba(&mut scene, &c);
    let partial = px.chunks(4).filter(|p| p[0] > 12 && p[0] < 243).count();
    let full = px.chunks(4).filter(|p| p[0] >= 243).count();
    eprintln!("wide line at 8x: {full} full pixels, {partial} partial");
    // 6 px wide and ~1.2 frames long: a band hundreds of pixels across, its
    // slanted edges in between values.
    assert!(full > 300, "the line is drawn: {full} full pixels");
    assert!(
        partial > 60,
        "its edges are smoothed: {partial} partial pixels"
    );
}
