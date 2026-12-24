//! Gaussian splats (`threers::splats`) in a real browser, shared by the WebGL2
//! suite (`tests/webgl.rs`) and the WebGPU one (`tests/webgpu.rs`), through
//! the JavaScript API a page uses: `WebScene::addSplats` on a file's bytes,
//! and a `render` that sorts them.
//!
//! On WebGL2 the splat data comes from textures, not storage buffers, and the
//! shader goes through naga's GLSL and ANGLE; on WebGPU through Tint. A shader
//! either rejects draws nothing, without an error — so every check is on
//! read-back pixels.
//!
//! Each including file supplies `super::views_renderer()`.

use threers::math::Vector3;
use threers::splats::GaussianSplats;
use wasm_bindgen_test::wasm_bindgen_test;

const N: u32 = 64;

fn reset(renderer: &mut threers::wasm::WebRenderer) {
    renderer.set_render_target(0);
    renderer.reset_viewport();
    renderer.set_scissor_test(false);
    renderer.set_auto_clear(true);
    renderer.set_pixel_ratio(1.0);
}

async fn read_target(renderer: &threers::wasm::WebRenderer, target_id: u32) -> Vec<u8> {
    let promise = renderer.read_render_target_pixels(target_id, 0, 0, N, N);
    let value = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .expect("read-back rejected");
    js_sys::Uint8Array::new(&value).to_vec()
}

/// `bytes` (a file's) drawn over black from `eye`, looking at the origin.
/// On WebGPU they are projected and sorted on the GPU, on WebGL2 per vertex
/// and on the CPU: every test drawn through here checks whichever path its
/// backend takes.
async fn draw(bytes: &[u8], eye: [f32; 3]) -> Vec<u8> {
    let webgpu = super::views_renderer().await.0.borrow().backend() == "webgpu";
    draw_with(eye, |scene| {
        let h = scene
            .add_splats(bytes, None, None)
            .expect("the splats load");
        assert_eq!(
            scene.splats_sorted_on_gpu(&h),
            webgpu,
            "the GPU path on WebGPU only"
        );
    })
    .await
}

/// The scene `setup` makes, over black, from `eye` looking at the origin.
async fn draw_with(eye: [f32; 3], setup: impl FnOnce(&mut threers::wasm::WebScene)) -> Vec<u8> {
    let (shared, _canvas) = super::views_renderer().await;
    let mut renderer = shared.borrow_mut();
    reset(&mut renderer);
    let target = threers::wasm::WebRenderTarget::new(&renderer, N, N);
    let mut scene = threers::wasm::WebScene::new();
    scene.set_background(&threers::wasm::WebColor::new(0.0, 0.0, 0.0));
    setup(&mut scene);
    let mut camera = threers::wasm::WebCamera::perspective(50.0, 1.0, 0.1, 100.0);
    camera.set_position(eye[0], eye[1], eye[2]);
    camera.look_at(0.0, 0.0, 0.0);
    renderer.set_render_target(target.id);
    renderer.render(&mut scene, &camera);
    renderer.render(&mut scene, &camera);
    let px = read_target(&renderer, target.id).await;
    assert_eq!(px.len(), (N * N * 4) as usize, "short read-back");
    px
}

fn at(px: &[u8], x: u32, y: u32) -> [u8; 4] {
    px[((y * N + x) * 4) as usize..][..4].try_into().unwrap()
}

/// One splat, from a `.splat` file: its colour at the centre, falling off as
/// a Gaussian — bright at the centre, dimmer one standard deviation out,
/// nothing at four.
#[wasm_bindgen_test]
async fn a_splat_file_draws_its_gaussian() {
    let mut s = GaussianSplats::default();
    s.push(
        Vector3::ZERO,
        [0.3; 3],
        [0.0, 0.0, 0.0, 1.0],
        1.0,
        [1.0, 0.6, 0.2],
    );
    let px = draw(&s.to_splat().unwrap(), [0.0, 0.0, 5.0]).await;
    // One standard deviation in pixels at 5 units: 0.3 · (N/2) / (5 tan 25°).
    let sigma = 0.3 * (N as f32 / 2.0) / (5.0 * 25f32.to_radians().tan());
    let c = N / 2;
    let centre = at(&px, c, c);
    let one = at(&px, c + sigma.round() as u32, c);
    let four = at(&px, c + (4.0 * sigma) as u32, c);
    // 255 · 0.99 · (1, 0.6, 0.2), within a few levels of the blend.
    let want = [252.0, 151.0, 50.0];
    for ch in 0..3 {
        assert!(
            (centre[ch] as f32 - want[ch]).abs() < 8.0,
            "centre {centre:?}, expected about {want:?}"
        );
    }
    assert!(
        one[0] > 100 && one[0] < 230 && one[0] < centre[0],
        "one sigma out {one:?} against centre {centre:?}"
    );
    assert!(four[0] < 12, "four sigma out {four:?}");
}

/// Two nearly opaque splats, one behind the other: the nearer covers the
/// farther from either side — so the render sorted them for its camera.
#[wasm_bindgen_test]
async fn the_render_sorts_the_splats_for_its_camera() {
    let mut s = GaussianSplats::default();
    s.push(
        Vector3::new(0.0, 0.0, 0.5),
        [0.5, 0.5, 0.02],
        [0.0, 0.0, 0.0, 1.0],
        1.0,
        [1.0, 0.0, 0.0],
    );
    s.push(
        Vector3::new(0.0, 0.0, -0.5),
        [0.5, 0.5, 0.02],
        [0.0, 0.0, 0.0, 1.0],
        1.0,
        [0.0, 0.0, 1.0],
    );
    let bytes = s.to_ply().unwrap();
    let c = N / 2;
    let p = at(&draw(&bytes, [0.0, 0.0, 5.0]).await, c, c);
    assert!(p[0] > 200 && p[2] < 40, "from +z red is nearer: {p:?}");
    let p = at(&draw(&bytes, [0.0, 0.0, -5.0]).await, c, c);
    assert!(p[2] > 200 && p[0] < 40, "from -z blue is nearer: {p:?}");
}

/// Degree-3 view-dependent colour from a PLY, seen from three sides,
/// against `color_towards` on the CPU: the packed bands are read back right
/// from storage (WebGPU) or a texture (WebGL2).
#[wasm_bindgen_test]
async fn view_dependent_colour_matches_the_cpu() {
    let mut s = GaussianSplats {
        sh_degree: 3,
        ..Default::default()
    };
    s.push(
        Vector3::ZERO,
        [0.4; 3],
        [0.0, 0.0, 0.0, 1.0],
        1.0,
        [0.5, 0.45, 0.55],
    );
    let n = s.sh.len();
    s.sh = (0..n).map(|k| ((k as f32) * 1.3).sin() * 0.12).collect();
    let bytes = s.to_ply().unwrap();
    let c = N / 2;
    for eye in [[0.0, 0.0, 5.0], [5.0, 0.0, 0.0], [-3.0, 3.0, 2.0]] {
        let p = at(&draw(&bytes, eye).await, c, c);
        let want = s.color_towards(0, -Vector3::new(eye[0], eye[1], eye[2]));
        for ch in 0..3 {
            let got = p[ch] as f32 / 255.0 / 0.99;
            let w = want[ch].clamp(0.0, 1.0);
            assert!(
                (got - w).abs() < 0.04,
                "eye {eye:?} channel {ch}: {got} against {w} ({p:?})"
            );
        }
    }
}

/// `.spz` in wasm: version 3 through the crate's inflate, version 4 through
/// zstd, each decoding to what splat-transform's fixtures hold (see
/// `tests/splats.rs`), and drawn: from `-z` the splat at the origin is in
/// front, colour `(2/3, 2/3, 1/2)` at opacity 0.9, over one coloured
/// `(2/3, 1/3, 1/2)` — green near red says the front one is on top.
#[wasm_bindgen_test]
async fn spz_files_load_and_draw() {
    for bytes in [
        &include_bytes!("../splat_fixtures/minimal-v3.spz")[..],
        &include_bytes!("../splat_fixtures/minimal-v4.spz")[..],
    ] {
        let s = GaussianSplats::from_bytes(bytes).expect("the .spz decodes");
        assert_eq!(s.len(), 4);
        assert!(
            s.positions[3].iter().all(|v| v.abs() < 1e-3),
            "{:?}",
            s.positions
        );
        assert!((s.opacities[3] - 0.9).abs() < 0.003);
        let px = draw(bytes, [0.0, 0.0, -5.0]).await;
        let c = at(&px, N / 2, N / 2);
        assert!(
            c[0] > 120 && c[1] as f32 > 0.8 * c[0] as f32 && c[2] < c[1],
            "centre {c:?}: expected mostly the origin splat's (2/3, 2/3, 1/2)"
        );
    }
}

fn flat(z: f32, x: f32, color: [f32; 3], opacity: f32) -> GaussianSplats {
    let mut s = GaussianSplats::default();
    s.push(
        Vector3::new(x, 0.0, z),
        [0.5, 0.5, 0.02],
        [0.0, 0.0, 0.0, 1.0],
        opacity,
        color,
    );
    s
}

/// Brighter than white at half opacity puts down more than white: the
/// premultiplied blend, through ANGLE's GLSL and through Tint.
#[wasm_bindgen_test]
async fn colour_past_white_adds() {
    let c = N / 2;
    let white = at(
        &draw(
            &flat(0.0, 0.0, [1.0, 0.2, 0.2], 0.5).to_ply().unwrap(),
            [0.0, 0.0, 5.0],
        )
        .await,
        c,
        c,
    );
    let past = at(
        &draw(
            &flat(0.0, 0.0, [1.3, 0.2, 0.2], 0.5).to_ply().unwrap(),
            [0.0, 0.0, 5.0],
        )
        .await,
        c,
        c,
    );
    assert!(
        past[0] as i32 > white[0] as i32 + 20,
        "1.3 {past:?}, 1.0 {white:?}"
    );
    assert!(
        (past[1] as i32 - white[1] as i32).abs() <= 2,
        "green alike: {past:?} {white:?}"
    );
}

/// `addSplatGroup` sorts two files' splats together: red near, green
/// between from the other file, blue far — red over green over blue. A part
/// matrix sends green behind blue.
#[wasm_bindgen_test]
async fn a_group_interleaves_its_files() {
    let mut a = flat(1.0, 0.0, [1.0, 0.0, 0.0], 0.6);
    let far = flat(-1.0, 0.0, [0.0, 0.0, 1.0], 0.6);
    a.positions.extend(far.positions);
    a.scales.extend(far.scales);
    a.rotations.extend(far.rotations);
    a.opacities.extend(far.opacities);
    a.colors.extend(far.colors);
    let b = flat(0.0, 0.0, [0.0, 1.0, 0.0], 0.6);
    let files = || {
        vec![
            js_sys::Uint8Array::from(&a.to_ply().unwrap()[..]),
            js_sys::Uint8Array::from(&b.to_ply().unwrap()[..]),
        ]
    };
    let c = N / 2;
    let p = at(
        &draw_with([0.0, 0.0, 5.0], |scene| {
            scene
                .add_splat_group(files(), None, None)
                .expect("the group loads");
        })
        .await,
        c,
        c,
    );
    assert!(
        p[0] > p[1] && p[1] > p[2] + 20,
        "red over green over blue: {p:?}"
    );
    let p = at(
        &draw_with([0.0, 0.0, 5.0], |scene| {
            let h = scene
                .add_splat_group(files(), None, None)
                .expect("the group loads");
            let mut m = [0.0f32; 16];
            m[0] = 1.0;
            m[5] = 1.0;
            m[10] = 1.0;
            m[15] = 1.0;
            m[14] = -2.0;
            scene.set_splat_part_matrix(&h, 1, &m).expect("part 1");
        })
        .await,
        c,
        c,
    );
    assert!(
        p[0] > p[2] && p[2] > p[1] + 20,
        "red over blue over green: {p:?}"
    );
}

/// An edit hides the splat it covers, and picking passes over it.
#[wasm_bindgen_test]
async fn edits_hide_and_picking_skips_them() {
    let mut s = flat(0.0, -1.0, [1.0, 0.0, 0.0], 0.95);
    let right = flat(0.0, 1.0, [0.0, 1.0, 0.0], 0.95);
    s.positions.extend(right.positions);
    s.scales.extend(right.scales);
    s.rotations.extend(right.rotations);
    s.opacities.extend(right.opacities);
    s.colors.extend(right.colors);
    let bytes = s.to_ply().unwrap();
    let f = (N as f32 / 2.0) / (25f32.to_radians().tan() * 5.0);
    let (l, r) = ((N as f32 / 2.0 - f) as u32, (N as f32 / 2.0 + f) as u32);
    let mut picks = (Vec::new(), Vec::new());
    let px = draw_with([0.0, 0.0, 5.0], |scene| {
        let h = scene
            .add_splats(&bytes, None, None)
            .expect("the splats load");
        // a sphere round the left one, hidden
        let edit = [
            1.0, 0.0, -1.0, 0.0, 0.0, 0.4, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0,
        ];
        scene.set_splat_edits(&h, &edit).expect("one edit");
        picks.0 = scene.pick_splat(&h, -1.0, 0.0, 5.0, 0.0, 0.0, -1.0, None);
        picks.1 = scene.pick_splat(&h, 1.0, 0.0, 5.0, 0.0, 0.0, -1.0, None);
    })
    .await;
    let (lp, rp) = (at(&px, l, N / 2), at(&px, r, N / 2));
    assert!(
        lp[0] < 10 && rp[1] > 200,
        "left hidden, right drawn: {lp:?} {rp:?}"
    );
    assert!(
        picks.0.is_empty(),
        "the hidden one is not picked: {:?}",
        picks.0
    );
    assert_eq!(
        picks.1.first(),
        Some(&1.0),
        "the right one is: {:?}",
        picks.1
    );
}

#[path = "../splat_sog/mod.rs"]
mod splat_sog;

/// A streamed SOG through the page's API: `addSplatStream` on its
/// `lod-meta.json`, the files `splatStreamWanted` asks for handed over with
/// `splatStreamProvide`, and drawn — the coarse level from far, the fine one
/// once close and provided.
#[wasm_bindgen_test]
async fn a_streamed_sog_loads_as_asked_and_draws() {
    let grid = |side: usize| {
        let mut s = GaussianSplats::default();
        let step = 1.2 / side as f32;
        for j in 0..side {
            for i in 0..side {
                let p = Vector3::new(
                    -0.6 + step * (i as f32 + 0.5),
                    -0.6 + step * (j as f32 + 0.5),
                    0.0,
                );
                s.push(
                    p,
                    [step * 0.5, step * 0.5, 0.01],
                    [0.0, 0.0, 0.0, 1.0],
                    0.9,
                    [1.0, 0.5, 0.1],
                );
            }
        }
        s
    };
    let (fine, coarse) = (grid(8), grid(2));
    let meta = serde_json::json!({
        "version": 1, "lodLevels": 2,
        "filenames": ["0_0/meta.json", "1_0/meta.json"],
        "tree": {
            "bound": {"min": [-0.7, -0.7, -0.05], "max": [0.7, 0.7, 0.05]},
            "lods": {"0": {"file": 0, "offset": 0, "count": 64}, "1": {"file": 1, "offset": 0, "count": 4}},
        }
    });
    let meta = serde_json::to_vec(&meta).unwrap();
    let provide =
        |scene: &mut threers::wasm::WebScene, h: &threers::wasm::WebObjectHandle, f: u32| {
            assert_eq!(
                scene.splat_stream_path(h, f),
                ["0_0/meta.json", "1_0/meta.json"][f as usize]
            );
            let members = splat_sog::sog_members(if f == 0 { &fine } else { &coarse }, 2, 0);
            let names = members.iter().map(|(n, _)| n.clone()).collect();
            let bytes = members
                .iter()
                .map(|(_, b)| js_sys::Uint8Array::from(&b[..]))
                .collect();
            scene
                .splat_stream_provide(h, f, names, bytes)
                .expect("the file decodes");
        };
    let (shared, _canvas) = super::views_renderer().await;
    let mut renderer = shared.borrow_mut();
    reset(&mut renderer);
    let target = threers::wasm::WebRenderTarget::new(&renderer, N, N);
    renderer.set_render_target(target.id);
    let mut scene = threers::wasm::WebScene::new();
    scene.set_background(&threers::wasm::WebColor::new(0.0, 0.0, 0.0));
    let h = scene
        .add_splat_stream(&meta, Some(1000), Some(8.0), None)
        .expect("the stream opens");
    let mut camera = threers::wasm::WebCamera::perspective(50.0, 1.0, 0.1, 100.0);
    camera.set_position(0.0, 0.0, 30.0);
    camera.look_at(0.0, 0.0, 0.0);
    renderer.render(&mut scene, &camera);
    assert_eq!(scene.splat_stream_wanted(&h), [1], "the coarse file first");
    provide(&mut scene, &h, 1);
    renderer.render(&mut scene, &camera);
    let state = scene.splat_stream_state(&h);
    assert_eq!(
        (state[0], state[8], state[9]),
        (4.0, 0.0, 1.0),
        "four coarse splats: {state:?}"
    );
    // Close: the fine file is wanted, and drawn once provided.
    camera.set_position(0.0, 0.0, 1.5);
    renderer.render(&mut scene, &camera);
    assert_eq!(scene.splat_stream_wanted(&h), [0]);
    provide(&mut scene, &h, 0);
    renderer.render(&mut scene, &camera);
    renderer.render(&mut scene, &camera);
    assert_eq!(scene.splat_stream_state(&h)[0], 64.0);
    let px = read_target(&renderer, target.id).await;
    let lit = px.as_chunks::<4>().0.iter().filter(|p| p[0] > 150).count();
    assert!(
        lit > (N * N / 3) as usize,
        "the fine grid fills the view: {lit}"
    );
}
