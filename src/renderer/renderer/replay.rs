//! Replaying a recorded frame with only the camera jitter changed.
//!
//! An accumulation run draws the same scene from the same pose `n` times,
//! each with the projection nudged by a sub-pixel offset. On a large scene
//! almost all of a frame's cost is per object — walking the scene, building
//! and sorting the draw list, hashing bind-group keys, uploading per-mesh
//! uniforms, and encoding every draw — and none of it depends on the jitter.
//! So the first sample records its main pass into a [`wgpu::RenderBundle`],
//! and each later one rewrites the two jittered matrices in the frame
//! uniform and executes the bundle in a fresh pass.
//!
//! Only frames whose every camera-dependent pass is the main pass are
//! recorded (see `ReplayFrame` eligibility in `render_inner`): no glass,
//! order-independent transparency, encoded-blend transparency, panes, probes,
//! transmission capture, custom shaders or temporal AA. Anything else draws
//! in full every sample, exactly as before. Shadow maps are fitted to the
//! unjittered projection, so the ones the first sample drew stand.

use super::*;

/// The first sample's main pass, ready to be drawn again.
// Only the native headless renderer accumulates; the browser build records nothing.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) struct ReplayFrame {
    pub bundle: wgpu::RenderBundle,
    /// The frame uniform as the recorded sample wrote it.
    pub frame_u: FrameUniforms,
    /// The projection before jitter, after any viewport fix.
    pub base_proj: Matrix4,
    pub view: Matrix4,
    pub reversed: bool,
    /// The viewport the jitter is measured in, in pixels.
    pub viewport: (u32, u32),
    pub color: wgpu::TextureView,
    pub resolve: Option<wgpu::TextureView>,
    pub depth: wgpu::TextureView,
    pub clear: wgpu::Color,
    pub depth_clear: f32,
    /// The view the frame was drawn into, and the MSAA count it was drawn
    /// with: a frame for another target or setting is drawn afresh.
    pub target: wgpu::TextureView,
    pub msaa: u32,
    /// Recorded for [`Renderer::set_frozen`]: every draw, culling off, so
    /// any camera can replay it.
    pub for_camera: bool,
    /// The blended-transparency pass, when the frame had one: drawn after
    /// the main pass into the target's `Unorm` view.
    pub encoded: Option<EncodedReplay>,
    /// The frame's point and spot lights, when it read them from the
    /// clustered light list: a replay bins them again for its own camera
    /// (`replay_light_clusters`). `None` for a frame that read the frame
    /// uniform's arrays.
    pub lights: Option<(Vec<PointLightGpu>, Vec<SpotLightGpu>)>,
    /// The recorded camera's near and far planes.
    pub planes: (f32, f32),
}

/// The encoded-blend pass of a recorded frame (`encoded_pass` in
/// `render_inner`): its draws, and where it drew.
pub(crate) struct EncodedReplay {
    pub bundle: wgpu::RenderBundle,
    pub color: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    /// Under MSAA, the multisampled colour and the target it resolves into
    /// once more after the blend.
    pub resolve: Option<(wgpu::TextureView, Option<wgpu::TextureView>)>,
}

/// Offset `proj` by `(ox, oy)` pixels of a `width × height` viewport.
///
/// Which element carries the offset depends on the projection, and getting
/// it wrong is not subtle. A perspective matrix divides by `-z`, so a shift
/// in the *z* column arrives in NDC as a constant: `x_clip += jx·z` over
/// `w = -z` is `-jx` at every depth. An orthographic matrix does not divide —
/// `w` is 1 — so that same shift lands as `jx·z`, which is a shear that grows
/// with distance from the camera, not a sub-pixel offset. With the camera ten
/// units back it spread a hard edge over nine pixels. Orthographic wants the
/// translation column, where the offset is already in NDC.
///
/// `elements[11]` is `-1` for perspective and `0` for orthographic, which is
/// the projection asked about rather than the camera type guessed at.
pub(super) fn jitter_projection(proj: &mut Matrix4, (ox, oy): (f32, f32), width: u32, height: u32) {
    let jx = ox * 2.0 / width as f32;
    let jy = oy * 2.0 / height as f32;
    if proj.elements[11].abs() > 0.5 {
        proj.elements[8] += jx;
        proj.elements[9] += jy;
    } else {
        // Negated so the jitter means the same direction either way.
        proj.elements[12] -= jx;
        proj.elements[13] -= jy;
    }
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl Renderer {
    /// Promise that the scene will not change — no object added, removed,
    /// moved, re-materialed or re-shaped, no light changed — until this is
    /// set back to `false`. Frames then draw from a recording of the first
    /// one, with only the camera's matrices new: the scene walk, the draw
    /// list, the per-object uploads and the encoding of every draw are
    /// skipped, which on a large static model (a CAD part being orbited) is
    /// nearly the whole frame.
    ///
    /// The recording is made with frustum culling off, so it holds every draw
    /// and any camera can use it. A frame the recording cannot stand for —
    /// glass, blended transparency, transmission, custom shaders, a viewport
    /// or scissor, temporal AA, shadows fitted to the view (cascades or
    /// `fit_view`) — is drawn in full each time, as without this. So is a
    /// frame for another target or MSAA setting than the recording's, which
    /// records again.
    ///
    /// Breaking the promise draws the scene as it was: set `false` (or `true`
    /// again, which re-records) after any change. Level-of-detail choices and
    /// anything else picked per camera stay as the recorded frame chose them.
    pub fn set_frozen(&mut self, on: bool) {
        self.frozen = on;
        self.replay = None;
    }

    /// Whether [`set_frozen`](Self::set_frozen) is on.
    pub fn frozen(&self) -> bool {
        self.frozen
    }

    /// Draw the frozen recording from `camera`, if it was made for `target`
    /// at the current MSAA count. `false`, drawing nothing, otherwise.
    pub(crate) fn replay_camera(
        &mut self,
        camera: &dyn crate::cameras::Camera,
        target: &wgpu::TextureView,
    ) -> bool {
        let Some(r) = &self.replay else {
            return false;
        };
        if !r.for_camera || r.target != *target || r.msaa != self.msaa {
            return false;
        }
        let view = camera.view_matrix();
        let mut proj = camera.projection_matrix();
        let (near, far) = camera.near_far();
        let unreversed = proj;
        // A jitter asked for (`set_jitter_override`: accumulation, the
        // composer's temporal passes) applies as the full path applies it.
        if let Some(j) = self.jitter_override {
            jitter_projection(&mut proj, j, r.viewport.0, r.viewport.1);
        }
        if r.reversed {
            proj = reverse_depth(&proj);
        }
        let mut frame_u = r.frame_u;
        frame_u.view = view.elements;
        frame_u.projection = proj.elements;
        frame_u.view_proj = proj.multiply(&view).elements;
        let p = camera.position();
        frame_u.camera_position = [p.x, p.y, p.z, frame_u.camera_position[3]];
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame_u));
        // The lights' grid is this camera's, not the recorded one's.
        self.replay_light_clusters(&view, &unreversed, (near, far));
        // What the post passes read about the frame's camera.
        self.last_camera_planes = (near, far);
        let (m0, m5) = (unreversed.elements[0], unreversed.elements[5]);
        if m5.abs() > 1e-9 && m0.abs() > 1e-9 {
            self.last_camera_lens = (1.0 / m5, m5 / m0);
        }
        self.encode_replay(None);
        self.frames_replayed += 1;
        true
    }

    /// How many frames [`set_frozen`](Self::set_frozen) has drawn from its
    /// recording rather than in full — for checking it engaged.
    pub fn frames_replayed(&self) -> u64 {
        self.frames_replayed
    }

    /// Record the next frame's main pass for [`replay_jittered`](Self::replay_jittered),
    /// if the frame is one that can be replayed. Drops any earlier recording.
    pub(crate) fn begin_replay_recording(&mut self) {
        self.replay = None;
        self.replay_record = true;
    }

    /// Forget the recording, releasing what it holds.
    pub(crate) fn end_replay(&mut self) {
        self.replay = None;
        self.replay_record = false;
    }

    /// Draw the recorded frame again with the projection jittered by
    /// `jitter` pixels. `false`, drawing nothing, when there is no recording.
    pub(crate) fn replay_jittered(&mut self, jitter: (f32, f32)) -> bool {
        let Some(r) = &self.replay else {
            return false;
        };
        let mut proj = r.base_proj;
        jitter_projection(&mut proj, jitter, r.viewport.0, r.viewport.1);
        if r.reversed {
            proj = reverse_depth(&proj);
        }
        let mut frame_u = r.frame_u;
        frame_u.projection = proj.elements;
        frame_u.view_proj = proj.multiply(&r.view).elements;
        let (view, base_proj, planes) = (r.view, r.base_proj, r.planes);
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame_u));
        // The same camera as the recording, and the grid does not move with
        // the jitter — but another render may have used the buffer since.
        self.replay_light_clusters(&view, &base_proj, planes);
        self.encode_replay(None);
        true
    }

    /// The main pass again from the recording, after the frame uniform has
    /// been written.
    fn encode_replay(&mut self, _label: Option<&str>) {
        let Some(r) = &self.replay else {
            return;
        };
        // The frame drew multisampled exactly when it resolves. Callers read
        // this after the draw — `render_to_multisampled` runs FXAA over a
        // frame it thinks could not multisample, and an unset flag here had
        // it blur every replayed MSAA frame.
        self.last_frame_msaa = r.resolve.is_some();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("threers replay"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("threers main pass (replay)"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &r.color,
                    depth_slice: None,
                    resolve_target: r.resolve.as_ref(),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(r.clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &r.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(r.depth_clear),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_blend_constant(wgpu::Color::WHITE);
            pass.execute_bundles(std::iter::once(&r.bundle));
        }
        if let Some(e) = &r.encoded {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("threers encoded blend pass (replay)"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &e.color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &e.depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.execute_bundles(std::iter::once(&e.bundle));
            }
            // Multisampled: resolve again now the samples hold the blend.
            if let Some((color, resolve)) = &e.resolve {
                let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("threers encoded blend resolve (replay)"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color,
                        depth_slice: None,
                        resolve_target: resolve.as_ref(),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
        }
        self.queue.submit(Some(encoder.finish()));
    }
}
