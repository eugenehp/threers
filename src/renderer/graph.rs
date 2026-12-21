//! The renderer as one pass of a [render graph](threers_rendergraph).
//!
//! `threers-rendergraph` declares a frame as passes and runs the ones that
//! are needed; this puts a whole scene render in as one of them, so effects of
//! your own can read what the renderer drew. The target is yours, so the render
//! always runs: the graph cannot know who reads it after the frame.
//!
//! ```no_run
//! use threers::prelude::*;
//! use threers::renderer::graph::{Graph, Runner};
//!
//! # fn frame(renderer: &mut threers::Renderer, scene: &mut Scene, camera: &PerspectiveCamera,
//! #          target: &threers::RenderTarget, runner: &mut Runner) {
//! let mut g = Graph::new();
//! let (color, _depth) = renderer.graph_pass(&mut g, "scene", scene, camera, target);
//! g.pass("my effect").samples(color).keep().raster(|ctx, pass| {
//!     // sample ctx.view(color) and draw
//! });
//! runner.run(g).expect("a sound graph");
//! # }
//! ```
//!
//! The renderer's own passes inside `render_to` (shadows, the main pass,
//! glass, temporal resolve) are not graph passes: to the graph they are one.

pub use threers_rendergraph::*;

use super::{RenderTarget, Renderer};
use crate::cameras::Camera;
use crate::scene::Scene;

/// Adds the passes `runner` timed to the [profiler](crate::profiler)'s frame
/// under way.
pub fn record_times(runner: &Runner) {
    for time in runner.times() {
        crate::profiler::gpu(time.name, f64::from(time.ms));
    }
}

impl Renderer {
    /// Adds `scene` drawn from `camera` into `target` to `graph` as one pass,
    /// as [`render_to`](Self::render_to) would draw it, and returns the
    /// target's colour and depth for later passes to read.
    pub fn graph_pass<'a>(
        &'a mut self,
        graph: &mut Graph<'a>,
        name: &str,
        scene: &'a mut Scene,
        camera: &'a dyn Camera,
        target: &'a RenderTarget,
    ) -> (ResourceId, ResourceId) {
        let color = graph.import_texture("render target colour", &target.color_texture);
        let depth = graph.import_texture("render target depth", &target.depth_texture);
        graph
            .pass(name)
            .touches(color, Access::Replace)
            .touches(depth, Access::Replace)
            .external(move |_| self.render_to(scene, camera, target));
        (color, depth)
    }
}
