//! The clustered light list on the GPU: its buffer, when a frame fills it,
//! and the settings that size it. The binning itself is
//! [`light_clusters`](crate::renderer::light_clusters), which knows nothing
//! of wgpu.
//!
//! One buffer, made at construction on a device with room for it
//! (`caps::supports_clustered_lights`) and bound read-only to the fragment
//! stage at the frame group's binding 5. It is rewritten wherever the frame
//! uniform is — once per render, before that render's one submit — because
//! the grid in it belongs to one camera: a nested render (a transmission
//! capture, a cube face) and a replayed recording each need their own.
//!
//! A frame that does not cluster leaves a header of zeros there, which the
//! shader reads as "use the frame uniform's arrays". Only
//! [`Renderer::set_light_cluster_config`] ever makes another buffer, and with
//! it the frame bind groups.

use super::*;
use crate::renderer::light_clusters::{
    ClusterFrame, ClusterStats, LightClusterBuilder, LightClusterConfig, LightClusterError,
    LightClustering, LightStats, HEADER_WORDS,
};
use crate::renderer::virtual_shadow::TABLE_BYTES;

/// The light buffer and what fills it.
pub(crate) struct LightClusterGpu {
    pub buffer: wgpu::Buffer,
    pub config: LightClusterConfig,
    builder: LightClusterBuilder,
    /// Whether the header in the buffer says "clustered": a frame that is
    /// not only has to write the zero header after one that was.
    live: bool,
    /// Whether the virtual shadow maps' page table follows the lights
    /// (`vsm.rs`), from `config.buffer_bytes()`.
    shadow_table: bool,
}

impl LightClusterGpu {
    /// The buffer for `config`, zeroed — which reads as unclustered.
    pub(crate) fn new(device: &wgpu::Device, config: LightClusterConfig) -> Self {
        Self {
            buffer: Self::buffer_for(device, &config, false),
            config,
            builder: LightClusterBuilder::new(),
            live: false,
            shadow_table: false,
        }
    }

    fn buffer_for(
        device: &wgpu::Device,
        config: &LightClusterConfig,
        shadow_table: bool,
    ) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("threers light clusters"),
            size: Self::size_for(config, shadow_table),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn size_for(config: &LightClusterConfig, shadow_table: bool) -> u64 {
        let table = if shadow_table { TABLE_BYTES } else { 0 };
        config.buffer_bytes() + table
    }

    /// Where the page table starts: in bytes, and in the cells the shader
    /// counts from the end of the header.
    pub(crate) fn shadow_table_at(&self) -> (u64, u32) {
        let bytes = self.config.buffer_bytes();
        (bytes, ((bytes - HEADER_WORDS as u64 * 4) / 16) as u32)
    }
}

/// `THREERS_LIGHT_CLUSTERING=on|off|auto`: the mode a renderer starts in.
/// `on` sends every frame through the light buffer, eight lights or fewer
/// included, which is how the existing lighting tests are run over that path.
pub(super) fn initial_light_clustering() -> LightClustering {
    match std::env::var("THREERS_LIGHT_CLUSTERING")
        .as_deref()
        .map(str::trim)
    {
        Ok(v) if v.eq_ignore_ascii_case("on") => LightClustering::On,
        Ok(v) if v.eq_ignore_ascii_case("off") => LightClustering::Off,
        _ => LightClustering::Auto,
    }
}

impl Renderer {
    /// Whether this renderer can draw more than eight point lights and eight
    /// spot lights: the device has a storage buffer to spare for the light
    /// list — four a shader stage, a `ShaderMaterial`'s three and this one —
    /// and this is not a browser build.
    ///
    /// Not a browser build yet, WebGPU or WebGL2: the clustered shader has
    /// been compiled by naga only, and a module a browser's compiler rejects
    /// fails as a black canvas, not as an error. There, and on WebGL2 for
    /// good, a frame draws the first eight lights of each kind.
    pub fn supports_light_clustering(&self) -> bool {
        self.light_clusters.is_some()
    }

    /// The settings in force. Where clustering is unsupported, the defaults
    /// with the mode [`LightClustering::Off`].
    pub fn light_cluster_config(&self) -> LightClusterConfig {
        match &self.light_clusters {
            Some(lc) => lc.config,
            None => LightClusterConfig {
                mode: LightClustering::Off,
                ..Default::default()
            },
        }
    }

    /// Change how many lights a frame takes, how the grid is cut, or whether
    /// it is used at all. A change of size makes a new light buffer and new
    /// frame bind groups, and any change drops a recorded frame
    /// ([`set_frozen`](Self::set_frozen)), so set this up front rather than
    /// per frame.
    ///
    /// Directional, hemisphere and rect-area lights are not clustered — they
    /// reach everywhere — and stay at eight of each. Shadow records stay at
    /// sixteen and spot-light cookies at the first eight spot lights
    /// ([`LightStats::unshadowed`], [`LightStats::cookies_dropped`]).
    /// `ShaderMaterial`s, fur, particles and geometry nodes read the frame
    /// uniform and see the first eight lights of each kind, as before.
    pub fn set_light_cluster_config(
        &mut self,
        config: LightClusterConfig,
    ) -> Result<(), LightClusterError> {
        let limits = self.device.limits();
        let Some(lc) = &mut self.light_clusters else {
            return Err(LightClusterError::Unsupported);
        };
        config.validate()?;
        let bytes = config.buffer_bytes();
        let limit = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        if bytes > limit {
            return Err(LightClusterError::TooLarge { bytes, limit });
        }
        // The page table goes if the lights leave it no room; the next frame
        // that wants it asks again.
        lc.shadow_table &= bytes + TABLE_BYTES <= limit;
        let resized = LightClusterGpu::size_for(&config, lc.shadow_table) != lc.buffer.size();
        lc.config = config;
        if resized {
            lc.buffer = LightClusterGpu::buffer_for(&self.device, &config, lc.shadow_table);
            lc.live = false;
            self.rebuild_frame_bind_groups();
        }
        // A recording holds the lights its frame gathered under the old
        // settings (and, after a resize, the old bind group).
        self.replay = None;
        Ok(())
    }

    /// Draw up to `point` point lights and `spot` spot lights a frame, 8 to
    /// 16,384 of each (256 by default). Lights with no `distance` are held to
    /// [`LightClusterConfig::max_unbounded_lights`] besides, since every
    /// fragment pays for each of those.
    pub fn set_max_lights(&mut self, point: u32, spot: u32) -> Result<(), LightClusterError> {
        let config = LightClusterConfig {
            max_point_lights: point,
            max_spot_lights: spot,
            ..self.light_cluster_config()
        };
        if self.light_clusters.is_none() {
            return Err(LightClusterError::Unsupported);
        }
        self.set_light_cluster_config(config)
    }

    /// What the most recent render did with its point and spot lights: how
    /// many it drew and left out, and what the grid cost.
    pub fn light_stats(&self) -> LightStats {
        self.light_stats
    }

    /// How many point lights, spot lights, and lights of either kind with no
    /// range the next frame gathers: the settings' limits where it may
    /// cluster, the frame uniform's eight where it may not.
    pub(super) fn light_caps(&self) -> (usize, usize, usize) {
        match &self.light_clusters {
            Some(lc) if lc.config.mode != LightClustering::Off => (
                lc.config.max_point_lights as usize,
                lc.config.max_spot_lights as usize,
                lc.config.max_unbounded_lights as usize,
            ),
            _ => (
                MAX_POINT_LIGHTS,
                MAX_SPOT_LIGHTS,
                MAX_POINT_LIGHTS.max(MAX_SPOT_LIGHTS),
            ),
        }
    }

    /// Bin `points` and `spots` for the camera `view` and `projection` (before
    /// jitter and reversed depth) describe and upload the result — or, for a
    /// frame that does not cluster, make sure the buffer says so. Call where
    /// the frame uniform is written: before the render's submit, after any
    /// nested render. Updates [`light_stats`](Self::light_stats)' grid half.
    pub(super) fn upload_light_clusters(
        &mut self,
        view: &Matrix4,
        projection: &Matrix4,
        (near, far): (f32, f32),
        points: &[PointLightGpu],
        spots: &[SpotLightGpu],
    ) -> bool {
        let stats = self.build_light_clusters(view, projection, (near, far), points, spots);
        let s = &mut self.light_stats;
        s.clustered = stats.is_some();
        match stats {
            Some(c) => {
                [s.everywhere_point, s.everywhere_spot] = c.everywhere;
                [s.promoted_point, s.promoted_spot] = c.promoted;
                s.cluster_entries = c.entries;
                s.longest_list = c.longest_list;
            }
            // From the frame uniform every fragment evaluates all of them.
            None => {
                let (p, sp) = (
                    points.len().min(MAX_POINT_LIGHTS) as u32,
                    spots.len().min(MAX_SPOT_LIGHTS) as u32,
                );
                [s.everywhere_point, s.everywhere_spot] = [p, sp];
                [s.promoted_point, s.promoted_spot] = [0, 0];
                s.cluster_entries = 0;
                s.longest_list = p + sp;
            }
        }
        s.clustered
    }

    fn build_light_clusters(
        &mut self,
        view: &Matrix4,
        projection: &Matrix4,
        (near, far): (f32, f32),
        points: &[PointLightGpu],
        spots: &[SpotLightGpu],
    ) -> Option<ClusterStats> {
        let lc = self.light_clusters.as_mut()?;
        let clustered = match lc.config.mode {
            LightClustering::Off => false,
            LightClustering::On => true,
            LightClustering::Auto => {
                points.len() > MAX_POINT_LIGHTS || spots.len() > MAX_SPOT_LIGHTS
            }
        };
        if clustered {
            let stats = lc.builder.build(&ClusterFrame {
                view: &view.elements,
                projection: &projection.elements,
                near,
                far,
                grid: lc.config.grid,
                max_entries: lc.config.max_cluster_entries,
                // The frame uniform's own records, bit for bit.
                points: bytemuck::cast_slice(points),
                spots: bytemuck::cast_slice(spots),
            });
            let bytes: &[u8] = bytemuck::cast_slice(lc.builder.words());
            // The gather holds the lights to the settings the buffer was
            // sized for, so this fits; were it ever not to, the frame
            // uniform's eight are a picture and a write past the end is not.
            if bytes.len() as u64 <= lc.config.buffer_bytes() {
                self.queue.write_buffer(&lc.buffer, 0, bytes);
                lc.live = true;
                return Some(stats);
            }
        }
        if lc.live {
            let zero = LightClusterBuilder::uniform_header();
            self.queue
                .write_buffer(&lc.buffer, 0, bytemuck::cast_slice(&zero));
            lc.live = false;
        }
        None
    }

    /// The grid again for a recorded frame drawn from `view` and
    /// `projection`: the lights are the recording's, the camera may not be.
    /// Without it a frozen scene orbited to a new camera would look its
    /// lights up in the froxels of the camera it was recorded from, and lose
    /// the ones behind that camera.
    pub(super) fn replay_light_clusters(
        &mut self,
        view: &Matrix4,
        projection: &Matrix4,
        planes: (f32, f32),
    ) {
        let lights = self.replay.as_mut().and_then(|r| r.lights.take());
        match &lights {
            Some((points, spots)) => {
                self.upload_light_clusters(view, projection, planes, points, spots);
            }
            // Recorded unclustered: whatever drew since may have left a grid.
            None => {
                if let Some(lc) = self.light_clusters.as_mut().filter(|lc| lc.live) {
                    let zero = LightClusterBuilder::uniform_header();
                    self.queue
                        .write_buffer(&lc.buffer, 0, bytemuck::cast_slice(&zero));
                    lc.live = false;
                }
                self.light_stats.clustered = false;
            }
        }
        if let Some(r) = &mut self.replay {
            r.lights = lights;
        }
    }

    /// Room after the lights for the virtual shadow maps' page table: a new
    /// buffer the first time. Its header is zeros until this render's lights
    /// are uploaded, as a new renderer's is.
    pub(super) fn reserve_shadow_table(&mut self) {
        let Some(lc) = self.light_clusters.as_mut().filter(|lc| !lc.shadow_table) else {
            return;
        };
        lc.shadow_table = true;
        lc.live = false;
        lc.buffer = LightClusterGpu::buffer_for(&self.device, &lc.config, true);
        self.rebuild_frame_bind_groups();
    }

    /// Both frame bind groups again, over the light buffer as it is now: the
    /// stand-in one the capture passes use, and the current one — over the
    /// transmission capture if there is one. A recorded frame's bundle holds
    /// the old group, so the recording goes.
    pub(super) fn rebuild_frame_bind_groups(&mut self) {
        let clusters = self.light_clusters.as_ref().map(|lc| &lc.buffer);
        self.frame_bind_group_dummy = frame_bg(
            &self.device,
            &self.frame_bgl,
            &self.frame_buffer_for_bg,
            &self.probe_buffer,
            &self.transmission_dummy_view,
            &self.transmission_sampler,
            clusters,
            "threers frame bg (capture)",
        );
        self.frame_bind_group = match &self.transmission {
            Some(cap) => frame_bg(
                &self.device,
                &self.frame_bgl,
                &self.frame_buffer_for_bg,
                &self.probe_buffer,
                &cap.view,
                &self.transmission_sampler,
                clusters,
                "threers frame bg",
            ),
            None => self.frame_bind_group_dummy.clone(),
        };
        self.replay = None;
    }
}

#[cfg(test)]
mod tests {
    use crate::renderer::light_clusters as lc;
    use crate::renderer::shader;

    /// The header the builder writes is the struct the shader declares:
    /// every field at the byte the shader reads it from, the cells after it
    /// sixteen bytes apiece, and the smallest binding one cell past the
    /// header. Read from the shader itself through naga's own layout, so a
    /// field moved on either side fails here and not as lights in the wrong
    /// place.
    #[test]
    fn the_header_matches_the_shader() {
        let module = naga::front::wgsl::parse_str(shader::clustered_shader_source())
            .expect("the clustered shader parses");
        let mut layouter = naga::proc::Layouter::default();
        layouter
            .update(module.to_ctx())
            .expect("its types have a layout");
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("LightClusters"))
            .expect("the shader declares LightClusters");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("LightClusters is not a struct");
        };
        let want = [
            ("world_to_cluster", lc::W_MATRIX),
            ("origin", lc::W_ORIGIN),
            ("grid", lc::W_GRID),
            ("zparams", lc::W_ZPARAMS),
            ("counts", lc::W_COUNTS),
            ("offsets", lc::W_OFFSETS),
            ("cells", lc::HEADER_WORDS),
        ];
        assert_eq!(members.len(), want.len());
        for (m, (name, word)) in members.iter().zip(want) {
            assert_eq!(m.name.as_deref(), Some(name));
            assert_eq!(m.offset as usize, word * 4, "{name}");
        }
        let cells = &module.types[members[6].ty].inner;
        let naga::TypeInner::Array { stride, size, .. } = cells else {
            panic!("cells is not an array");
        };
        assert_eq!(*stride, 16);
        assert!(matches!(size, naga::ArraySize::Dynamic));
        assert_eq!(*span as u64, lc::MIN_BINDING_BYTES);

        // The records are the frame uniform's light structs, cell for cell.
        for (name, cells) in [
            ("PointLight", lc::POINT_CELLS),
            ("SpotLight", lc::SPOT_CELLS),
        ] {
            let (handle, _) = module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some(name))
                .expect(name);
            assert_eq!(layouter[handle].size, 16 * cells, "{name}");
        }
        assert_eq!(
            std::mem::size_of::<super::PointLightGpu>(),
            16 * lc::POINT_CELLS as usize
        );
        assert_eq!(
            std::mem::size_of::<super::SpotLightGpu>(),
            16 * lc::SPOT_CELLS as usize
        );
    }

    /// Every entry point that reads the light buffer is a colour pass drawn
    /// with the frame group, which is the only group 0 that binds it. A
    /// shadow pass has a group 0 of its own with no binding 5: an entry point
    /// of one that came to read the list (through `apply_medium`, say) would
    /// fail when its pipeline is made, on every device that clusters.
    #[test]
    fn no_shadow_entry_point_reads_the_light_list() {
        let source = shader::clustered_shader_source();
        let module = naga::front::wgsl::parse_str(source).expect("the clustered shader parses");
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("and validates");
        let (list, _) = module
            .global_variables
            .iter()
            .find(|(_, v)| v.name.as_deref() == Some("light_clusters"))
            .expect("the clustered shader declares light_clusters");
        let (shadow_pass, _) = module
            .global_variables
            .iter()
            .find(|(_, v)| v.name.as_deref() == Some("shadow_pass"))
            .expect("the shader declares shadow_pass");
        let mut readers = Vec::new();
        for (i, ep) in module.entry_points.iter().enumerate() {
            let uses = info.get_entry_point(i);
            if !uses[list].is_empty() {
                assert!(
                    uses[shadow_pass].is_empty(),
                    "`{}` reads both the light list and the shadow passes' own group 0",
                    ep.name
                );
                assert_eq!(
                    ep.stage,
                    naga::ShaderStage::Fragment,
                    "`{}`: the list is bound to the fragment stage only",
                    ep.name
                );
                readers.push(ep.name.as_str());
            }
        }
        // `fs_glass_shadow` is a colour pass for all its name: it draws the
        // shadows on glass with the lit layout, and looks up pages for them.
        for name in ["fs_main", "fs_ss_glass", "fs_glass_shadow"] {
            assert!(
                readers.contains(&name),
                "`{name}` no longer reads the light list: {readers:?}"
            );
        }
        for name in ["fs_shadow_cut", "fs_shadow_point"] {
            assert!(!readers.contains(&name), "`{name}` reads the light list");
        }
    }
}
