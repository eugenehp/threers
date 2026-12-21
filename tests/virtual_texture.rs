//! A virtual texture on the GPU: drawn to fill the view one texel a pixel, it
//! streams in the pages the view needs and then shows the texture's own
//! texels; a view of part of it loads only that part.

#![cfg(feature = "virtual_texture")]

use threers::prelude::*;
use threers::virtual_texture::{ImageSource, Layout, PageId, VirtualTexture};

const N: u32 = 256;

/// A picture with something at every scale: a smooth ramp and a hash.
fn image() -> Vec<u8> {
    let mut out = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let h = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 64;
            out.extend_from_slice(&[x as u8, y as u8, (h * 4) as u8, 255]);
        }
    }
    out
}

fn camera(left: f32, right: f32, bottom: f32, top: f32) -> OrthographicCamera {
    let mut c = OrthographicCamera::new(left, right, top, bottom, 0.1, 10.0);
    c.position = Vector3::new(0.0, 0.0, 5.0);
    c.look_at(Vector3::ZERO);
    c
}

fn setup() -> Option<(HeadlessRenderer, Scene, VirtualTexture, Layout)> {
    // Single-sampled: under MSAA each sample reads the texture at its own
    // place, and the resolve blends neighbouring texels.
    let Ok(mut hr) = HeadlessRenderer::builder()
        .size(N, N)
        .msaa_samples(1)
        .build()
    else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    let layout = Layout::new(N, 32, 2).unwrap();
    // 64 + 16 + 4 + 1 pages, in an atlas of 90.
    let vt = VirtualTexture::new(
        hr.renderer(),
        layout,
        (10, 9),
        ImageSource::new(&layout, image()),
    );
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::from_arc(
        std::sync::Arc::new(PlaneGeometry::new(2.0, 2.0)),
        vt.material(),
    )));
    Some((hr, scene, vt, layout))
}

/// Streams until a frame loads nothing more.
fn stream(
    hr: &mut HeadlessRenderer,
    scene: &mut Scene,
    vt: &mut VirtualTexture,
    camera: &dyn Camera,
) -> usize {
    let device = hr.renderer().device_arc();
    let mut frames = 0;
    let mut quiet = 0;
    while quiet < 3 {
        let loaded = vt.update(hr.renderer(), scene, camera);
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the queue drains");
        quiet = if loaded == 0 { quiet + 1 } else { 0 };
        frames += 1;
        assert!(frames < 50, "still loading after 50 frames");
    }
    frames
}

fn worst(got: &[u8], want: &[u8]) -> (u8, usize) {
    let mut worst = (0, 0);
    for (i, (a, b)) in got.chunks(4).zip(want.chunks(4)).enumerate() {
        for c in 0..3 {
            let d = a[c].abs_diff(b[c]);
            if d > worst.0 {
                worst = (d, i);
            }
        }
    }
    worst
}

#[test]
fn the_view_streams_in_and_shows_the_texture() {
    let Some((mut hr, mut scene, mut vt, layout)) = setup() else {
        return;
    };
    let cam = camera(-1.0, 1.0, -1.0, 1.0);
    // The image as the screen shows it: row 0 of the texture (uv.y = 0) is
    // the bottom of a plane, and the bottom row of the frame.
    let img = image();
    let mut want = vec![0u8; img.len()];
    for y in 0..N {
        let from = ((N - 1 - y) * N * 4) as usize;
        let to = (y * N * 4) as usize;
        want[to..to + (N * 4) as usize].copy_from_slice(&img[from..from + (N * 4) as usize]);
    }

    // Before streaming, only the coarsest page is there: a blur.
    hr.render(&mut scene, &cam);
    let first = hr.read_rgba();
    assert!(
        worst(&first, &want).0 > 60,
        "the coarse page alone looks like the texture"
    );

    let frames = stream(&mut hr, &mut scene, &mut vt, &cam);
    // Every finest page is wanted, and is there.
    for y in 0..layout.pages(0) {
        for x in 0..layout.pages(0) {
            assert!(
                vt.cache().slot(PageId::new(0, x, y)).is_some(),
                "page ({x}, {y}) not loaded"
            );
        }
    }
    hr.render(&mut scene, &cam);
    let got = hr.read_rgba();
    let (d, at) = worst(&got, &want);
    eprintln!(
        "streamed in {frames} frames; worst difference {d} at {:?}",
        (at as u32 % N, at as u32 / N)
    );
    assert!(
        d <= 3,
        "pixel {:?} is {:?}, the texture's {:?}",
        (at as u32 % N, at as u32 / N),
        &got[at * 4..at * 4 + 4],
        &want[at * 4..at * 4 + 4]
    );
}

#[test]
fn a_part_of_the_view_loads_only_its_part() {
    let Some((mut hr, mut scene, mut vt, layout)) = setup() else {
        return;
    };
    // The left quarter of the plane, magnified: mip 0 of page columns 0 and 1.
    let cam = camera(-1.0, -0.5, -1.0, 1.0);
    stream(&mut hr, &mut scene, &mut vt, &cam);
    let finest: Vec<PageId> = (0..layout.pages(0))
        .flat_map(|y| (0..layout.pages(0)).map(move |x| PageId::new(0, x, y)))
        .filter(|&p| vt.cache().slot(p).is_some())
        .collect();
    assert_eq!(finest.len(), 16, "{finest:?}");
    assert!(finest.iter().all(|p| p.x < 2), "{finest:?}");
    // Something else in front of the texture hides the pages behind it.
    let mut hr2 = setup().expect("a GPU, as above");
    let mut cover = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(2.0, 1.0),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    cover.position = Vector3::new(0.0, 0.5, 1.0);
    hr2.1.add(cover);
    let full = camera(-1.0, 1.0, -1.0, 1.0);
    stream(&mut hr2.0, &mut hr2.1, &mut hr2.2, &full);
    let rows: Vec<u16> = (0..layout.pages(0))
        .flat_map(|y| (0..layout.pages(0)).map(move |x| PageId::new(0, x, y)))
        .filter(|&p| hr2.2.cache().slot(p).is_some())
        .map(|p| p.y)
        .collect();
    // Only the bottom half shows: texture rows 0 to 3.
    assert_eq!(rows.len(), 32, "{rows:?}");
    assert!(rows.iter().all(|&y| y < 4), "{rows:?}");
}
