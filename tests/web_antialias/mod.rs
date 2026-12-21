//! `setAntialias` on the canvas, in a real browser — shared by the WebGL2
//! (`tests/webgl.rs`) and WebGPU (`tests/webgpu.rs`) suites.
//!
//! The canvas is where antialiasing has to show: render targets stay
//! single-sampled by design, so a test that reads a target back would pass
//! with MSAA doing nothing. A white triangle with slanted edges on black,
//! drawn at each level, copied off the canvas the moment it is drawn.

use threers::wasm::{
    WebBufferAttribute, WebBufferGeometry, WebCamera, WebColor, WebGeometry, WebMaterial, WebMesh,
    WebRenderer, WebScene,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::wasm_bindgen_test;

fn read_canvas(canvas: &web_sys::HtmlCanvasElement) -> Vec<u8> {
    let document = web_sys::window().unwrap().document().unwrap();
    let copy = document
        .create_element("canvas")
        .unwrap()
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .unwrap();
    let (w, h) = (canvas.width(), canvas.height());
    copy.set_width(w);
    copy.set_height(h);
    let ctx: JsValue = copy.get_context("2d").unwrap().unwrap().into();
    let call = |name: &str, args: &[JsValue]| -> JsValue {
        let f: js_sys::Function = js_sys::Reflect::get(&ctx, &name.into())
            .unwrap()
            .dyn_into()
            .unwrap();
        let arr = js_sys::Array::new();
        for a in args {
            arr.push(a);
        }
        f.apply(&ctx, &arr).expect(name)
    };
    call("drawImage", &[canvas.into(), 0.into(), 0.into()]);
    let image = call(
        "getImageData",
        &[0.into(), 0.into(), (w as f64).into(), (h as f64).into()],
    );
    let data = js_sys::Reflect::get(&image, &"data".into()).unwrap();
    js_sys::Uint8ClampedArray::new(&data).to_vec()
}

fn slanted_triangle() -> (WebScene, WebCamera) {
    let mut g = WebBufferGeometry::new();
    g.set_attribute(
        "position",
        WebBufferAttribute::new(vec![-0.8, -0.7, 0.0, 0.9, -0.4, 0.0, -0.2, 0.85, 0.0], 3),
    );
    g.set_attribute(
        "normal",
        WebBufferAttribute::new([0.0, 0.0, 1.0].repeat(3), 3),
    );
    let mut scene = WebScene::new();
    scene.set_background(&WebColor::new(0.0, 0.0, 0.0));
    scene.add(&WebMesh::new(
        &WebGeometry::from_buffer_geometry(g),
        &WebMaterial::basic(&WebColor::new(1.0, 1.0, 1.0)),
    ));
    let mut camera = WebCamera::orthographic(-1.0, 1.0, 1.0, -1.0, 0.1, 10.0);
    camera.set_position(0.0, 0.0, 5.0);
    (scene, camera)
}

/// Pixels strictly between the black background and the white box.
fn partial(px: &[u8]) -> usize {
    px.chunks(4).filter(|p| p[0] > 12 && p[0] < 243).count()
}

#[wasm_bindgen_test]
async fn set_antialias_smooths_the_canvas() {
    let (shared, canvas) = super::views_renderer().await;
    let mut guard = shared.borrow_mut();
    let renderer: &mut WebRenderer = &mut guard;
    renderer.set_render_target(0);
    renderer.reset_viewport();
    renderer.set_scissor_test(false);
    renderer.set_pixel_ratio(1.0);
    let (mut scene, camera) = slanted_triangle();

    let mut counts = Vec::new();
    for level in ["off", "fast", "high"] {
        assert!(renderer.set_antialias(level), "'{level}' is a level");
        // A few frames: `high` settles over them.
        for _ in 0..4 {
            renderer.render(&mut scene, &camera);
        }
        counts.push((level, partial(&read_canvas(&canvas))));
    }
    assert!(
        !renderer.set_antialias("ultra"),
        "an unknown level is refused"
    );
    renderer.set_antialias("off");

    let (off, fast, high) = (counts[0].1, counts[1].1, counts[2].1);
    web_sys::console::log_1(&format!("partial-coverage pixels: {counts:?}").into());
    assert!(off < 10, "no antialiasing asked for: {off} partial pixels");
    assert!(
        fast > off + 30,
        "MSAA smooths the edge: {fast} against {off}"
    );
    assert!(
        high > off + 30,
        "MSAA and temporal AA smooth it too: {high} against {off}"
    );
}
