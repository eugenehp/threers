//! The culling test as a compute shader, and its CPU reference.
//!
//! [`CULL_SHADER`] is WGSL for a compute pass that reads one
//! [`ObjectBounds`] per object from a storage buffer, tests it against the
//! frustum and the hierarchical-Z pyramid, and writes one
//! [`DrawIndexedIndirect`] per object: the object's template when it can be
//! seen, the template with an instance count of zero when it cannot. The
//! output buffer is what a multi-draw-indirect call consumes, so the CPU
//! never learns or needs to learn what was visible.
//!
//! [`cull_reference`] computes the same buffer on the CPU by the same steps,
//! for testing a GPU implementation against and for running without one.
//! The types here pack themselves into the bytes the shader's structs are
//! laid out as; the layouts are checked against the shader in this crate's
//! tests. The pyramid goes up as one r32float texture of
//! [`HzbPyramid::texture_size`] texels whose mip k is
//! [`HzbPyramid::texture_level`]`(k)`.
//!
//! The shader is parsed and validated in the tests, and its steps were
//! written beside the CPU's. It has not been run on a GPU there: a device
//! may contract a multiply and an add into one operation or sum a dot
//! product in another order, so its answer for an object within rounding of
//! a threshold may differ from the reference's. Both carry the same
//! allowance for that rounding, so both stay conservative.

use crate::hzb::HzbPyramid;
use crate::project::{project_box, project_sphere};
use std::fmt;
use threers_math::{Box3, Frustum, Matrix4, Sphere, Vector3};

/// The compute shader. Its entry point is [`CULL_ENTRY_POINT`]; the header
/// comment in the source lists the bind group it expects.
pub const CULL_SHADER: &str = include_str!("cull.wgsl");

/// The name of the shader's compute entry point.
pub const CULL_ENTRY_POINT: &str = "cull_main";

/// Objects per workgroup: dispatch `object_count.div_ceil(64)` groups.
pub const CULL_WORKGROUP_SIZE: u32 = 64;

/// [`CullUniforms::flags`]: test objects against the frustum.
pub const FLAG_FRUSTUM: u32 = 1;
/// [`CullUniforms::flags`]: test objects against the pyramid.
pub const FLAG_OCCLUSION: u32 = 2;

/// The shader's uniform block.
#[derive(Debug, Clone, Copy)]
pub struct CullUniforms {
    /// Projection times view.
    pub view_proj: Matrix4,
    /// The planes of `view_proj`'s frustum.
    pub frustum: Frustum,
    /// The size in pixels of the depth buffer the pyramid was built from.
    pub screen_size: [f32; 2],
    /// [`HzbPyramid::base_level`].
    pub hzb_base_level: u32,
    /// [`HzbPyramid::level_count`].
    pub hzb_level_count: u32,
    /// How many objects the buffers hold.
    pub object_count: u32,
    /// [`FLAG_FRUSTUM`] and [`FLAG_OCCLUSION`].
    pub flags: u32,
}

impl CullUniforms {
    /// The block's size in bytes: 184 of fields, rounded up to the 16 its
    /// matrix aligns it to.
    pub const SIZE: usize = 192;

    /// Uniforms for culling `object_count` objects seen through `view_proj`
    /// against `pyramid`, with both tests on.
    pub fn new(view_proj: &Matrix4, pyramid: &HzbPyramid, object_count: u32) -> Self {
        let (width, height) = pyramid.screen_size();
        Self {
            view_proj: *view_proj,
            frustum: Frustum::from_projection_matrix(view_proj),
            screen_size: [width as f32, height as f32],
            hzb_base_level: pyramid.base_level(),
            hzb_level_count: pyramid.level_count(),
            object_count,
            flags: FLAG_FRUSTUM | FLAG_OCCLUSION,
        }
    }

    /// The block as the shader reads it, little-endian.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        let mut at = 0;
        let mut put = |bytes: [u8; 4]| {
            out[at..at + 4].copy_from_slice(&bytes);
            at += 4;
        };
        for v in self.view_proj.elements {
            put(v.to_le_bytes());
        }
        for plane in &self.frustum.planes {
            for v in [
                plane.normal.x,
                plane.normal.y,
                plane.normal.z,
                plane.constant,
            ] {
                put(v.to_le_bytes());
            }
        }
        put(self.screen_size[0].to_le_bytes());
        put(self.screen_size[1].to_le_bytes());
        put(self.hzb_base_level.to_le_bytes());
        put(self.hzb_level_count.to_le_bytes());
        put(self.object_count.to_le_bytes());
        put(self.flags.to_le_bytes());
        out
    }
}

/// An object's bounds as the shader's storage buffer holds them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ObjectBounds {
    Box(Box3),
    Sphere(Sphere),
}

impl ObjectBounds {
    /// The size of one element of the storage buffer, in bytes.
    pub const SIZE: usize = 32;

    /// The element as the shader reads it, little-endian: a vector, the
    /// shape (0 a box, 1 a sphere), a second vector and four spare bytes.
    /// A box is its min and max corners; a sphere is its centre and, in the
    /// second vector's x, its radius.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let (a, shape, b) = match self {
            Self::Box(b) => (b.min, 0u32, b.max),
            Self::Sphere(s) => (s.center, 1u32, Vector3::new(s.radius, 0.0, 0.0)),
        };
        let mut out = [0u8; Self::SIZE];
        for (k, v) in [a.x, a.y, a.z].into_iter().enumerate() {
            out[k * 4..k * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        out[12..16].copy_from_slice(&shape.to_le_bytes());
        for (k, v) in [b.x, b.y, b.z].into_iter().enumerate() {
            out[16 + k * 4..20 + k * 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Many elements end to end: the storage buffer's contents.
    pub fn pack(objects: &[Self]) -> Vec<u8> {
        objects.iter().flat_map(|o| o.to_bytes()).collect()
    }
}

/// The arguments of one indexed indirect draw, in the layout WebGPU reads
/// them from a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrawIndexedIndirect {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

impl DrawIndexedIndirect {
    /// The size of one set of arguments, in bytes.
    pub const SIZE: usize = 20;

    /// The arguments as a GPU reads them, little-endian.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        out[0..4].copy_from_slice(&self.index_count.to_le_bytes());
        out[4..8].copy_from_slice(&self.instance_count.to_le_bytes());
        out[8..12].copy_from_slice(&self.first_index.to_le_bytes());
        out[12..16].copy_from_slice(&self.base_vertex.to_le_bytes());
        out[16..20].copy_from_slice(&self.first_instance.to_le_bytes());
        out
    }

    /// Many sets end to end: an indirect buffer's contents.
    pub fn pack(draws: &[Self]) -> Vec<u8> {
        draws.iter().flat_map(|d| d.to_bytes()).collect()
    }
}

/// Why [`cull_reference`] refused its input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CullError {
    /// The objects, the templates and the uniforms' object count are not
    /// all the same number.
    CountMismatch {
        objects: usize,
        templates: usize,
        object_count: u32,
    },
    /// The uniforms describe a pyramid of another size or depth than the
    /// one given.
    PyramidMismatch,
}

impl fmt::Display for CullError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CountMismatch {
                objects,
                templates,
                object_count,
            } => write!(
                f,
                "{objects} objects, {templates} draw templates and an object count of {object_count} do not agree"
            ),
            Self::PyramidMismatch => {
                write!(f, "the uniforms were not made for this pyramid")
            }
        }
    }
}

impl std::error::Error for CullError {}

/// What the shader writes, computed here: for each object its template, with
/// the instance count zeroed if the object is culled. The shader's visible
/// count is the number of results whose template survived.
pub fn cull_reference(
    uniforms: &CullUniforms,
    objects: &[ObjectBounds],
    templates: &[DrawIndexedIndirect],
    pyramid: &HzbPyramid,
) -> Result<Vec<DrawIndexedIndirect>, CullError> {
    if objects.len() != templates.len() || objects.len() != uniforms.object_count as usize {
        return Err(CullError::CountMismatch {
            objects: objects.len(),
            templates: templates.len(),
            object_count: uniforms.object_count,
        });
    }
    let (width, height) = pyramid.screen_size();
    if uniforms.screen_size != [width as f32, height as f32]
        || uniforms.hzb_base_level != pyramid.base_level()
        || uniforms.hzb_level_count != pyramid.level_count()
    {
        return Err(CullError::PyramidMismatch);
    }
    let screen = (uniforms.screen_size[0], uniforms.screen_size[1]);
    let draws = objects
        .iter()
        .zip(templates)
        .map(|(object, template)| {
            let mut visible = true;
            if uniforms.flags & FLAG_FRUSTUM != 0 {
                visible = match object {
                    ObjectBounds::Box(b) => uniforms.frustum.intersects_box(b),
                    ObjectBounds::Sphere(s) => uniforms.frustum.intersects_sphere(s),
                };
            }
            if visible && uniforms.flags & FLAG_OCCLUSION != 0 {
                let projection = match object {
                    ObjectBounds::Box(b) => project_box(&uniforms.view_proj, b, screen),
                    ObjectBounds::Sphere(s) => project_sphere(&uniforms.view_proj, s, screen),
                };
                visible = pyramid.projection_visible(&projection);
            }
            DrawIndexedIndirect {
                instance_count: if visible { template.instance_count } else { 0 },
                ..*template
            }
        })
        .collect();
    Ok(draws)
}
