//! A grazing highlight at a silhouette fades over the edge's last pixel
//! (#12): where n · v runs through zero inside the pixel, GGX's visibility term
//! peaks, and a highlight far thinner than the pixel used to land on a few of
//! them as white specks along the edge.
//!
//! A glossy sphere under an orthographic camera has its silhouette at a known
//! radius; a light behind it and to the side grazes the edge. The outermost
//! ring of pixels must be no brighter than the rings just inside it.
//!
//! Skipped without a GPU adapter.

use threers::cameras::OrthographicCamera;
use threers::lights::{DirectionalLight, Light, PointLight};
use threers::prelude::*;

const N: u32 = 256;
/// The view spans [-HALF, HALF] on both axes.
const HALF: f32 = 1.5;
/// A point light close behind the sphere, to one side.
const POINT: f32 = 2.0;
const POINT_AT: Vector3 = Vector3::new(1.3, 0.2, -1.6);

fn scene(light: Light, at: Vector3, clearcoat: bool) -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x000000);
    let mut l = Object3D::light(light);
    l.position = at;
    s.add(l);
    let m: Material = if clearcoat {
        let mut m = PhysicalMaterial::new(Color::from_hex(0x000000));
        m.roughness = 1.0;
        m.clearcoat = 1.0;
        m.clearcoat_roughness = 0.0;
        m.into()
    } else {
        let mut m = StandardMaterial::new(Color::from_hex(0xffffff));
        m.metalness = 1.0;
        m.roughness = 0.0;
        m.into()
    };
    s.add(Object3D::mesh(Mesh::new(
        SphereGeometry::new(1.0, 128, 64),
        m,
    )));
    s
}

/// The brightest channel of the brightest pixel at each whole-pixel distance
/// from the centre, in pixels, out to the silhouette.
fn rings(rgba: &[u8]) -> Vec<u8> {
    let px = N as f32 / (2.0 * HALF);
    let mut best = vec![0u8; (px.ceil() as usize) + 2];
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = (
                x as f32 + 0.5 - N as f32 / 2.0,
                y as f32 + 0.5 - N as f32 / 2.0,
            );
            let r = (dx * dx + dy * dy).sqrt() as usize;
            if r < best.len() {
                let i = ((y * N + x) * 4) as usize;
                best[r] = best[r].max(rgba[i].max(rgba[i + 1]).max(rgba[i + 2]));
            }
        }
    }
    best
}

/// The silhouette ring's peak, and the peak of the four rings inside it, for
/// each light and material, with the fade on or off.
fn measure(r: &mut threers::HeadlessRenderer, fade: bool) -> Vec<(String, u32, u32)> {
    let mut cam = OrthographicCamera::new(-HALF, HALF, HALF, -HALF, 0.1, 20.0);
    cam.position = Vector3::new(0.0, 0.0, 5.0);
    cam.look_at(Vector3::ZERO);
    let edge = (N as f32 / (2.0 * HALF)) as usize; // the silhouette's ring
    r.renderer().set_silhouette_specular_fade(fade);
    let lights = [
        (
            "point",
            Light::Point(PointLight::new(Color::WHITE, POINT)),
            POINT_AT,
        ),
        (
            "directional",
            {
                let mut d = DirectionalLight::new(Color::WHITE, 3.0);
                d.direction = Vector3::new(-1.0, -0.1, 0.35).normalize();
                Light::Directional(d)
            },
            Vector3::new(3.0, 0.3, -1.0),
        ),
    ];
    let mut out = Vec::new();
    for (name, light, at) in lights {
        for clearcoat in [false, true] {
            let b = rings(&r.render_to_rgba(&mut scene(light.clone(), at, clearcoat), &cam));
            let inside = b[edge - 5..edge - 1].iter().copied().max().unwrap() as u32;
            let rim = b[edge - 1..].iter().copied().max().unwrap() as u32;
            out.push((format!("{name} light, clearcoat {clearcoat}"), rim, inside));
        }
    }
    out
}

/// Brighter than the rings inside it by more than shading's own gradient.
fn speckled(rim: u32, inside: u32) -> bool {
    rim > (inside + 16).max(inside * 3 / 2)
}

#[test]
fn a_grazing_highlight_leaves_no_specks_on_the_silhouette() {
    let mut failures = Vec::new();
    for msaa in [1, 4] {
        let Ok(mut r) = threers::HeadlessRenderer::builder().size(N, N).build() else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        r.set_msaa(msaa);
        assert!(
            r.renderer().silhouette_specular_fade(),
            "the fade is on by default"
        );
        let off = measure(&mut r, false);
        let on = measure(&mut r, true);
        for ((case, rim_off, inside_off), (_, rim, inside)) in off.into_iter().zip(on) {
            // Each scene shows the specks without the fade, or it tests nothing.
            if !speckled(rim_off, inside_off) {
                failures.push(format!(
                    "msaa {msaa}, {case}: no specks to fade (fade off: ring {rim_off}, \
                     inside {inside_off})"
                ));
            }
            if speckled(rim, inside) {
                failures.push(format!(
                    "msaa {msaa}, {case}: the silhouette ring peaks at {rim}, the rings \
                     inside it at {inside}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
