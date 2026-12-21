# threers-rendergraph

A render graph. A frame is written as passes that say what they read and
write. The graph runs the ones something needs, gives transient textures whose
lives do not overlap the same memory, and times each pass on the GPU.

```rust
use threers_rendergraph::{Graph, GraphError, Runner, TextureDesc};
use wgpu::TextureFormat::Rgba16Float;

fn frame(runner: &mut Runner, screen: &wgpu::Texture, glow: &wgpu::RenderPipeline) -> Result<(), GraphError> {
    let mut g = Graph::new();
    let out = g.import_texture("screen", screen);
    let scene = g.texture("scene", TextureDesc::new(1280, 720, Rgba16Float));
    g.pass("scene").color(scene, Some(wgpu::Color::BLACK)).raster(|_, pass| {
        // draw the scene
    });
    g.pass("glow").samples(scene).color(out, Some(wgpu::Color::BLACK)).raster(move |ctx, pass| {
        let view = ctx.view(scene);
        pass.set_pipeline(glow);
        // bind `view`
        pass.draw(0..3, 0..1);
    });
    runner.run(g)
}
```

- **Order is yours.** Passes run in the order declared. The graph leaves some
  out and never moves one.
- **Building it each frame is the interface.** The textures are kept by the
  `Runner`, so a frame with a pass more or less is only a different graph.
- **Mistakes have names.** Sampling a texture no pass wrote, or the one being
  drawn to, is an error with the pass and the resource in it, before anything
  runs.
- **Your own commands fit in.** `external` submits what is recorded and calls
  you, which is how `threers`'s renderer goes in as one pass.
- **Times.** `Runner::set_timing`, then `Runner::times` for each raster and
  compute pass, a few frames behind. Needs `TIMESTAMP_QUERY`.

The `wgpu` feature is on by default. Without it the crate has no dependencies
and is `plan()` alone, which works on plain data.

It does not merge passes, alias textures of different sizes or formats in one
heap, or use several queues: wgpu offers none of the three.

## Example

```text
cargo run --release -p threers-rendergraph --example bloom
```
