//! Virtual shadow maps on the GPU: the pool, where the page table goes, and
//! what the frame tells the planner
//! ([`virtual_shadow`](crate::renderer::virtual_shadow)).
//!
//! The pool is layer 0 of the directional shadow maps, so it needs no texture
//! or sampler of its own; the page table is the end of the clustered light
//! list's buffer, so it needs no binding either: there is none to spare where
//! a `ShaderMaterial` binds three storage buffers of its own. A light can
//! have a virtual shadow exactly where a frame can have clustered lights.
//!
//! The buffer grows to hold the table when the first such light is drawn, so
//! a scene without one pays nothing.

use super::*;
use crate::lights::shadow::Caster;
use crate::renderer::virtual_shadow::{
    Light, PageCache, VirtualShadowStats, MAX_LIGHTS, PAGE_TEXELS, TABLE_BYTES,
};

/// What virtual shadow maps keep between frames.
#[derive(Default)]
pub(crate) struct VirtualShadows {
    pub cache: PageCache,
    pub stats: VirtualShadowStats,
    /// The texture the pages are in; another means they are gone.
    pool: Option<wgpu::Texture>,
    clear: Option<wgpu::RenderPipeline>,
    warned: bool,
}

impl VirtualShadows {
    /// The pages are no longer what the cache says.
    pub(crate) fn forget(&mut self) {
        self.pool = None;
    }

    /// Slots a row for a pool in `texture`, forgetting the pages if it is not
    /// the texture they were drawn into.
    pub(crate) fn pool(&mut self, texture: &wgpu::Texture) -> u32 {
        let row = texture.width() / PAGE_TEXELS;
        if self.pool.as_ref() != Some(texture) {
            self.cache.reset(row * row);
            self.pool = Some(texture.clone());
        }
        row
    }

    /// Writes the far depth over the viewport: a page is cleared by itself,
    /// where a pass's clear is of the whole pool.
    pub(crate) fn clear_pipeline(&mut self, device: &wgpu::Device) -> wgpu::RenderPipeline {
        self.clear
            .get_or_insert_with(|| {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("threers shadow page clear"),
                    source: wgpu::ShaderSource::Wgsl(
                        "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                            let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                            return vec4<f32>(p * 2.0 - 1.0, 1.0, 1.0);
                        }"
                        .into(),
                    ),
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("threers shadow page clear layout"),
                    bind_group_layouts: &[],
                    immediate_size: 0,
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("threers shadow page clear pipeline"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs"),
                        buffers: &[],
                        compilation_options: Default::default(),
                    },
                    fragment: None,
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Always),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .clone()
    }
}

/// The most instances of one draw whose pages are worked out one by one.
pub(crate) const MAX_BINNED_INSTANCES: usize = 4096;

/// The pool rectangle of a slot: x, y.
pub(crate) fn slot_origin(slot: u32, row: u32) -> [u32; 2] {
    [slot % row * PAGE_TEXELS, slot / row * PAGE_TEXELS]
}

/// `caster` as the planner takes it, if it asks for a virtual shadow map.
/// `shadow_type` is the renderer's filter.
pub(crate) fn virtual_light(
    caster: &Caster,
    shadow_type: crate::lights::ShadowType,
) -> Option<Light> {
    let Caster::Dir { dir, settings: s } = caster else {
        return None;
    };
    let settings = s.virtual_map?;
    let radius = s.radius.max(0.0);
    // The discs of `vsm_shadow`, and the texel a bilinear compare adds.
    let margin = match s.filter.unwrap_or(shadow_type) {
        crate::lights::ShadowType::Basic => 0.0,
        crate::lights::ShadowType::Pcf => radius * 1.5,
        crate::lights::ShadowType::PcfSoft => (radius * 2.0).max(2.0) * 1.5,
        crate::lights::ShadowType::Pcss => 64.0 * 1.5,
    };
    let normal_bias = s.normal_bias.max(0.0);
    Some(Light {
        dir: *dir,
        settings,
        // And a multisampled pixel on a surface's edge is shaded at its
        // middle, which may be a pixel or so off the surface.
        margin_texels: margin + 4.0,
        margin_world: normal_bias,
        camera_far: s.camera_far,
        params: [
            // The same distance the bias is over the light's ordinary map.
            s.bias.max(0.0) * (s.camera_far - s.camera_near).max(0.0),
            normal_bias,
            radius,
            if s.light_size > 0.0 {
                s.light_size
            } else {
                0.02
            },
        ],
    })
}

/// The box round the spheres, as a sphere; `None` for none of them.
pub(crate) fn around(
    spheres: impl Iterator<Item = crate::math::Sphere>,
) -> Option<crate::math::Sphere> {
    let mut b = crate::math::Box3::empty();
    for s in spheres {
        let r = Vector3::new(s.radius, s.radius, s.radius);
        b.expand_by_point(s.center - r);
        b.expand_by_point(s.center + r);
    }
    (!b.is_empty()).then(|| crate::math::Sphere::from_box3(&b))
}

/// Where a posed skin can be: a vertex is a weighted mean of where each bone
/// puts it, so it is inside the hull of the bind pose's sphere moved by each.
/// `origin` is where a vertex with no weight goes.
pub(crate) fn skinned_bounds(
    bind: &crate::math::Sphere,
    bones: &[Matrix4],
    origin: Vector3,
) -> Option<crate::math::Sphere> {
    around(
        bones
            .iter()
            .map(|m| bind.apply_matrix4(m))
            .chain(std::iter::once(crate::math::Sphere {
                center: origin,
                radius: 0.0,
            })),
    )
}

/// `b` with its surface moved out by up to `by`.
pub(crate) fn displaced(b: crate::math::Box3, by: f32) -> crate::math::Box3 {
    let by = Vector3::new(by, by, by);
    crate::math::Box3::new(b.min - by, b.max + by)
}

/// The corners of a mesh's box where `m` puts it. A flat one is given some
/// thickness: the planner cuts it as a solid.
pub(crate) fn corners(
    b: &crate::math::Box3,
    m: &Matrix4,
) -> crate::renderer::virtual_shadow::Receiver {
    let size = b.max - b.min;
    let thin = size.x.max(size.y).max(size.z) * 1e-5 + 1e-6;
    let b = displaced(*b, thin);
    [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
        let pick = |bit: usize, lo, hi| if i >> bit & 1 == 1 { hi } else { lo };
        Vector3::new(
            pick(0, b.min.x, b.max.x),
            pick(1, b.min.y, b.max.y),
            pick(2, b.min.z, b.max.z),
        )
        .apply_matrix4(m)
    })
}

impl Renderer {
    /// Whether [`ShadowSettings::virtual_map`](crate::lights::ShadowSettings::virtual_map)
    /// does anything here: it needs a storage buffer in the fragment stage,
    /// as [clustered lights](Self::supports_light_clustering) do, so not in a
    /// browser. Elsewhere such a light draws its ordinary shadow.
    pub fn supports_virtual_shadows(&self) -> bool {
        self.light_clusters.as_ref().is_some_and(|lc| {
            let limits = self.device.limits();
            lc.config.buffer_bytes() + TABLE_BYTES
                <= limits
                    .max_storage_buffer_binding_size
                    .min(limits.max_buffer_size)
        })
    }

    /// What the last render's virtual shadow maps needed and drew. All zero
    /// when no light had one.
    pub fn virtual_shadow_stats(&self) -> VirtualShadowStats {
        self.vsm.stats
    }

    /// The casters that get a virtual shadow, as a bit each, and the lights
    /// for the planner in the same order. Makes room for the table.
    pub(super) fn virtual_lights(&mut self, casters: &[Caster]) -> (u32, Vec<Light>) {
        let mut mask = 0;
        let mut lights = Vec::new();
        for (r, c) in casters.iter().enumerate() {
            if let Some(l) = virtual_light(c, self.shadow_type)
                && lights.len() < MAX_LIGHTS
            {
                mask |= 1 << r;
                lights.push(l);
            }
        }
        self.vsm.stats = Default::default();
        if lights.is_empty() {
            return (0, lights);
        }
        if !self.supports_virtual_shadows() {
            if !std::mem::replace(&mut self.vsm.warned, true) {
                log::warn!("virtual shadow maps are not supported here; drawing ordinary ones");
            }
            return (0, Vec::new());
        }
        self.reserve_shadow_table();
        (mask, lights)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::shader;
    use crate::renderer::virtual_shadow as vs;

    /// The numbers the shader's half is written with.
    #[test]
    fn the_shader_reads_the_table_the_planner_writes() {
        let source = shader::clustered_shader_source();
        let has = |s: String| assert!(source.contains(&s), "no `{s}`");
        has(format!("VSM_LIGHT_CELLS : u32 = {}u", vs::LIGHT_CELLS));
        has(format!("vec2<f32>({:.1})", vs::GRID as f32));
        has(format!("slot * {:.1}", vs::PAGE_TEXELS as f32));
        has(format!("* {:.1}) * pool.z", vs::PAGE_INNER as f32));
        has(format!(
            "base + {}u + k * {}u",
            7 + vs::MAX_LEVELS,
            vs::GRID * vs::GRID / 4
        ));
        // The other text has no table to read, and says so.
        assert!(!shader::legacy_shader_source().contains("VSM_LIGHT_CELLS"));
        assert!(shader::legacy_shader_source().contains("fn vsm_has"));
    }

    #[test]
    fn the_default_light_list_leaves_room_for_the_table() {
        let lights = crate::renderer::LightClusterConfig::default().buffer_bytes();
        assert!(lights + TABLE_BYTES <= 1 << 20);
    }

    /// Every vertex of a bent arm is inside the bounds its bones give.
    #[test]
    fn a_posed_skin_is_inside_its_bounds() {
        let bind = crate::math::Sphere {
            center: Vector3::new(0.0, 1.0, 0.0),
            radius: 1.0,
        };
        let turn = |a: f32| {
            let mut m = Matrix4::identity();
            let (s, c) = a.sin_cos();
            m.elements[0] = c;
            m.elements[1] = s;
            m.elements[4] = -s;
            m.elements[5] = c;
            m.elements[12] = 5.0;
            m
        };
        let bones = [turn(0.0), turn(2.0)];
        let b = skinned_bounds(&bind, &bones, Vector3::new(5.0, 0.0, 0.0)).unwrap();
        for i in 0..=10 {
            let p = Vector3::new(0.0, i as f32 * 0.2, 0.0);
            for w in [0.0, 0.3, 0.7, 1.0] {
                let q = p.apply_matrix4(&bones[0]) * w + p.apply_matrix4(&bones[1]) * (1.0 - w);
                assert!(
                    (q - b.center).length() <= b.radius + 1e-4,
                    "{q:?} outside {b:?}"
                );
            }
        }
    }
}
