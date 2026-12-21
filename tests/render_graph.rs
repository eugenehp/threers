//! The renderer as a pass of a render graph: what it draws there is what
//! `render_to` draws, and later passes read it.

#![cfg(feature = "graph")]

use threers::prelude::*;
use threers::renderer::graph::{Graph, Runner};
use threers::RenderTarget;

const N: u32 = 64;
/// Rows padded to wgpu's 256-byte copy alignment: 64 pixels of 4 bytes is
/// already 256.
const ROW: u32 = N * 4;

fn scene() -> Scene {
    let mut s = Scene::new();
    s.add_light(AmbientLight::new(Color::WHITE, 0.3));
    s.add_light(DirectionalLight::new(Color::WHITE, 2.0));
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(1.0, 1.0, 1.0),
        Material::Standard(StandardMaterial::new(Color::from_hex(0xcc6633))),
    ));
    cube.rotate_y(0.6);
    cube.rotate_x(0.4);
    s.add(cube);
    s
}

fn buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(ROW * N),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    })
}

fn copy(encoder: &mut wgpu::CommandEncoder, from: &wgpu::Texture, to: &wgpu::Buffer) {
    encoder.copy_texture_to_buffer(
        from.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: to,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ROW),
                rows_per_image: None,
            },
        },
        from.size(),
    );
}

fn read(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Vec<u8> {
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("mapped"));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the queue drains");
    let bytes = buffer
        .slice(..)
        .get_mapped_range()
        .expect("mapped")
        .to_vec();
    buffer.unmap();
    bytes
}

#[test]
fn the_scene_in_a_graph_is_the_scene_rendered() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut camera = PerspectiveCamera::new(50.0, 1.0, 0.1, 50.0);
    camera.position = Vector3::new(0.0, 0.5, 3.0);
    camera.look_at(Vector3::ZERO);
    let renderer = hr.renderer();
    let (device, queue) = (renderer.device_arc(), renderer.queue_arc());
    let format = renderer.color_format();

    // Plainly.
    let direct = RenderTarget::new(&device, N, N, format);
    renderer.render_to(&mut scene(), &camera, &direct);
    let out = buffer(&device);
    let mut encoder = device.create_command_encoder(&Default::default());
    copy(&mut encoder, &direct.color_texture, &out);
    queue.submit([encoder.finish()]);
    let want = read(&device, &out);
    assert!(
        want.chunks(4).any(|p| p[0] > 100) && want.chunks(4).any(|p| p[0] < 50),
        "the cube and the background are both in the picture"
    );

    // In a graph, read back by a pass after it.
    let mut runner = Runner::new(&device, &queue);
    let target = RenderTarget::new(&device, N, N, format);
    let mut s = scene();
    let got = buffer(&device);
    let mut g = Graph::new();
    let (color, _) = renderer.graph_pass(&mut g, "scene", &mut s, &camera, &target);
    let into = g.import_buffer("read back", &got);
    g.pass("copy")
        .copies_from(color)
        .copies_to(into)
        .encode(move |ctx, encoder| copy(encoder, ctx.texture(color), ctx.buffer(into)));
    runner.run(g).expect("a sound graph");
    assert_eq!(runner.report().ran, ["scene", "copy"]);
    assert!(
        read(&device, &got) == want,
        "the graph's render differs from render_to's"
    );

    // The target is the caller's, read after the frame for all the graph
    // knows, so a render into it runs with no pass reading it.
    let mut empty = Scene::new();
    let mut g = Graph::new();
    renderer.graph_pass(&mut g, "scene", &mut empty, &camera, &target);
    runner.run(g).expect("a sound graph");
    assert_eq!(runner.report().ran, ["scene"]);
}
