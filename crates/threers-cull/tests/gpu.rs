//! The compute shader: that it is valid WGSL, that the bytes this crate
//! packs are laid out as the shader's structs are, and that the CPU
//! reference of it is conservative against per-pixel ground truth.

mod common;

use common::{random_box, random_camera, truly_visible, Volume};
use naga::valid::{Capabilities, ValidationFlags, Validator};
use threers_cull::{
    cull_reference, CullError, CullUniforms, DepthBuffer, DrawIndexedIndirect, HzbPyramid,
    ObjectBounds, CULL_ENTRY_POINT, CULL_SHADER, CULL_WORKGROUP_SIZE, FLAG_FRUSTUM, FLAG_OCCLUSION,
};
use threers_math::{Box3, Frustum, Matrix4, Rng, Sphere, Vector3};

fn parse() -> naga::Module {
    match naga::front::wgsl::parse_str(CULL_SHADER) {
        Ok(module) => module,
        Err(e) => panic!("{}", e.emit_to_string(CULL_SHADER)),
    }
}

/// A struct's size and its members' (name, offset) as naga lays it out.
fn layout(module: &naga::Module, name: &str) -> (u32, Vec<(String, u32)>) {
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, ty)| ty.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the shader has no struct {name}"));
    match &ty.inner {
        naga::TypeInner::Struct { members, span } => (
            *span,
            members
                .iter()
                .map(|m| (m.name.clone().unwrap(), m.offset))
                .collect(),
        ),
        other => panic!("{name} is {other:?}"),
    }
}

#[test]
fn the_shader_is_valid_wgsl_with_the_interface_documented() {
    let module = parse();
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    if let Err(e) = validator.validate(&module) {
        panic!("{}", e.emit_to_string(CULL_SHADER));
    }

    assert_eq!(module.entry_points.len(), 1);
    let entry = &module.entry_points[0];
    assert_eq!(entry.name, CULL_ENTRY_POINT);
    assert_eq!(entry.stage, naga::ShaderStage::Compute);
    assert_eq!(entry.workgroup_size, [CULL_WORKGROUP_SIZE, 1, 1]);

    // Bind group 0, bindings 0 to 5, with the access each needs.
    let mut bindings: Vec<(u32, u32, String, naga::AddressSpace)> = module
        .global_variables
        .iter()
        .filter_map(|(_, g)| {
            let b = g.binding.as_ref()?;
            Some((b.group, b.binding, g.name.clone().unwrap(), g.space))
        })
        .collect();
    bindings.sort_by_key(|b| (b.0, b.1));
    let names: Vec<(u32, u32, &str)> = bindings.iter().map(|b| (b.0, b.1, b.2.as_str())).collect();
    assert_eq!(
        names,
        [
            (0, 0, "cull"),
            (0, 1, "objects"),
            (0, 2, "templates"),
            (0, 3, "draws"),
            (0, 4, "hzb"),
            (0, 5, "visible_count"),
        ]
    );
    use naga::{AddressSpace, StorageAccess};
    assert_eq!(bindings[0].3, AddressSpace::Uniform);
    assert_eq!(
        bindings[1].3,
        AddressSpace::Storage {
            access: StorageAccess::LOAD
        }
    );
    assert_eq!(
        bindings[2].3,
        AddressSpace::Storage {
            access: StorageAccess::LOAD
        }
    );
    for written in [3, 5] {
        match bindings[written].3 {
            AddressSpace::Storage { access } => {
                assert!(access.contains(StorageAccess::LOAD | StorageAccess::STORE))
            }
            other => panic!("binding {written} is {other:?}"),
        }
    }
    assert_eq!(bindings[4].3, AddressSpace::Handle);
}

fn f32_at(bytes: &[u8], offset: u32) -> f32 {
    f32::from_le_bytes(
        bytes[offset as usize..offset as usize + 4]
            .try_into()
            .unwrap(),
    )
}

fn u32_at(bytes: &[u8], offset: u32) -> u32 {
    u32::from_le_bytes(
        bytes[offset as usize..offset as usize + 4]
            .try_into()
            .unwrap(),
    )
}

#[test]
fn packed_bytes_sit_where_the_shader_reads_them() {
    let module = parse();
    let offset = |members: &[(String, u32)], name: &str| {
        members
            .iter()
            .find(|m| m.0 == name)
            .unwrap_or_else(|| panic!("no member {name}"))
            .1
    };

    // The uniform block.
    let (size, members) = layout(&module, "CullUniforms");
    assert_eq!(size as usize, CullUniforms::SIZE);
    let mut depth = DepthBuffer::new(100, 60).unwrap();
    depth.rasterize_box(
        &Matrix4::identity(),
        &Box3::new(Vector3::ZERO, Vector3::ONE),
    );
    let pyramid = HzbPyramid::build(&depth, 2);
    let view_proj = Matrix4::perspective(1.1, 1.6, 0.3, 70.0).multiply(&Matrix4::look_at(
        Vector3::new(1.0, 2.0, 3.0),
        Vector3::ZERO,
        Vector3::UP,
    ));
    let mut uniforms = CullUniforms::new(&view_proj, &pyramid, 1234);
    uniforms.flags = FLAG_OCCLUSION;
    let bytes = uniforms.to_bytes();
    let at = offset(&members, "view_proj");
    for (i, v) in view_proj.elements.iter().enumerate() {
        assert_eq!(f32_at(&bytes, at + 4 * i as u32), *v);
    }
    // An array of six vec4s: (normal, constant) each.
    let at = offset(&members, "frustum");
    let frustum = Frustum::from_projection_matrix(&view_proj);
    for (i, plane) in frustum.planes.iter().enumerate() {
        let at = at + 16 * i as u32;
        assert_eq!(
            [
                f32_at(&bytes, at),
                f32_at(&bytes, at + 4),
                f32_at(&bytes, at + 8),
                f32_at(&bytes, at + 12)
            ],
            [
                plane.normal.x,
                plane.normal.y,
                plane.normal.z,
                plane.constant
            ]
        );
    }
    let at = offset(&members, "screen_size");
    assert_eq!([f32_at(&bytes, at), f32_at(&bytes, at + 4)], [100.0, 60.0]);
    assert_eq!(u32_at(&bytes, offset(&members, "hzb_base_level")), 2);
    assert_eq!(
        u32_at(&bytes, offset(&members, "hzb_level_count")),
        pyramid.level_count()
    );
    assert_eq!(pyramid.level_count(), 6, "25x15, 13x8, 7x4, 4x2, 2x1, 1x1");
    assert_eq!(u32_at(&bytes, offset(&members, "object_count")), 1234);
    assert_eq!(u32_at(&bytes, offset(&members, "flags")), FLAG_OCCLUSION);

    // An element of the bounds buffer.
    let (size, members) = layout(&module, "ObjectBounds");
    assert_eq!(size as usize, ObjectBounds::SIZE);
    let (a, shape, b) = (
        offset(&members, "a"),
        offset(&members, "shape"),
        offset(&members, "b"),
    );
    let boxed = ObjectBounds::Box(Box3::new(
        Vector3::new(1.0, 2.0, 3.0),
        Vector3::new(4.0, 5.0, 6.0),
    ));
    let bytes = boxed.to_bytes();
    assert_eq!(
        [
            f32_at(&bytes, a),
            f32_at(&bytes, a + 4),
            f32_at(&bytes, a + 8)
        ],
        [1.0, 2.0, 3.0]
    );
    assert_eq!(
        [
            f32_at(&bytes, b),
            f32_at(&bytes, b + 4),
            f32_at(&bytes, b + 8)
        ],
        [4.0, 5.0, 6.0]
    );
    assert_eq!(u32_at(&bytes, shape), 0);
    let ball = ObjectBounds::Sphere(Sphere::new(Vector3::new(7.0, 8.0, 9.0), 10.0));
    let bytes = ball.to_bytes();
    assert_eq!(
        [
            f32_at(&bytes, a),
            f32_at(&bytes, a + 4),
            f32_at(&bytes, a + 8)
        ],
        [7.0, 8.0, 9.0]
    );
    assert_eq!(f32_at(&bytes, b), 10.0);
    assert_eq!(u32_at(&bytes, shape), 1);
    let packed = ObjectBounds::pack(&[boxed, ball]);
    assert_eq!(packed.len(), 2 * ObjectBounds::SIZE);
    assert_eq!(&packed[ObjectBounds::SIZE..], &bytes[..]);

    // Indirect draw arguments: also the layout WebGPU fixes for
    // drawIndexedIndirect, five 32-bit words in this order.
    let (size, members) = layout(&module, "DrawIndexedIndirect");
    assert_eq!(size as usize, DrawIndexedIndirect::SIZE);
    let draw = DrawIndexedIndirect {
        index_count: 11,
        instance_count: 22,
        first_index: 33,
        base_vertex: -44,
        first_instance: 55,
    };
    let bytes = draw.to_bytes();
    let names = [
        "index_count",
        "instance_count",
        "first_index",
        "base_vertex",
        "first_instance",
    ];
    let words: Vec<u32> = names
        .iter()
        .map(|n| u32_at(&bytes, offset(&members, n)))
        .collect();
    assert_eq!(words, [11, 22, 33, -44i32 as u32, 55]);
    assert_eq!(names.map(|n| offset(&members, n)), [0, 4, 8, 12, 16]);
    assert_eq!(DrawIndexedIndirect::pack(&[draw, draw]).len(), 40);
}

#[test]
fn the_reference_never_zeroes_a_draw_that_has_a_visible_pixel() {
    let mut rng = Rng::new(61);
    let (w, h) = (80u32, 50u32);
    let (mut total, mut hidden_in_truth, mut culled) = (0, 0, 0);
    for scene in 0..40 {
        let reach = 10.0;
        let (_, view_proj) = random_camera(&mut rng, reach, w as f32 / h as f32);
        let mut depth = DepthBuffer::new(w, h).unwrap();
        for _ in 0..3 {
            let mut slab = random_box(&mut rng, reach, reach);
            slab.max.y = slab.min.y + 0.3;
            depth.rasterize_box(&view_proj, &slab);
        }
        let pyramid = HzbPyramid::build(&depth, (scene % 3) as u32);

        let volumes: Vec<Volume> = (0..40)
            .map(|i| {
                let b = random_box(&mut rng, reach, 1.5);
                if i % 2 == 0 {
                    Volume::Box(b)
                } else {
                    Volume::Sphere(Sphere::new(b.min, rng.range(0.0, 1.0)))
                }
            })
            .collect();
        let objects: Vec<ObjectBounds> = volumes
            .iter()
            .map(|v| match v {
                Volume::Box(b) => ObjectBounds::Box(*b),
                Volume::Sphere(s) => ObjectBounds::Sphere(*s),
            })
            .collect();
        let templates: Vec<DrawIndexedIndirect> = (0..objects.len() as u32)
            .map(|i| DrawIndexedIndirect {
                index_count: 3 * (i + 1),
                instance_count: 1 + i % 3,
                first_index: 100 * i,
                base_vertex: i as i32 - 20,
                first_instance: i,
            })
            .collect();
        let uniforms = CullUniforms::new(&view_proj, &pyramid, objects.len() as u32);
        assert_eq!(uniforms.flags, FLAG_FRUSTUM | FLAG_OCCLUSION);
        let draws = cull_reference(&uniforms, &objects, &templates, &pyramid).unwrap();
        assert_eq!(draws.len(), templates.len());

        for ((draw, template), volume) in draws.iter().zip(&templates).zip(&volumes) {
            // Only the instance count is ever touched, and only to zero.
            assert_eq!(
                DrawIndexedIndirect {
                    instance_count: template.instance_count,
                    ..*draw
                },
                *template
            );
            assert!(draw.instance_count == template.instance_count || draw.instance_count == 0);
            let truth = truly_visible(&depth, &view_proj, volume);
            total += 1;
            hidden_in_truth += usize::from(!truth);
            culled += usize::from(draw.instance_count == 0);
            assert!(
                !truth || draw.instance_count != 0,
                "scene {scene}: {volume:?} is visible and was culled"
            );
        }

        // With both tests off, the templates come back untouched; with
        // either alone, nothing is culled that both together keep.
        let mut off = uniforms;
        off.flags = 0;
        assert_eq!(
            cull_reference(&off, &objects, &templates, &pyramid).unwrap(),
            templates
        );
        for flag in [FLAG_FRUSTUM, FLAG_OCCLUSION] {
            let mut one = uniforms;
            one.flags = flag;
            let partial = cull_reference(&one, &objects, &templates, &pyramid).unwrap();
            for (p, d) in partial.iter().zip(&draws) {
                assert!(p.instance_count >= d.instance_count);
            }
        }
    }
    assert!(
        hidden_in_truth > total / 4,
        "{hidden_in_truth} of {total} hidden"
    );
    assert!(
        culled * 10 > hidden_in_truth * 8,
        "culled {culled} of {hidden_in_truth} hidden"
    );
}

#[test]
fn mismatched_input_is_refused() {
    let depth = DepthBuffer::new(32, 32).unwrap();
    let pyramid = HzbPyramid::build(&depth, 0);
    let view_proj = Matrix4::perspective(1.0, 1.0, 0.1, 10.0);
    let objects = [ObjectBounds::Box(Box3::new(Vector3::ZERO, Vector3::ONE)); 2];
    let templates = [DrawIndexedIndirect::default(); 2];

    let uniforms = CullUniforms::new(&view_proj, &pyramid, 2);
    assert!(cull_reference(&uniforms, &objects, &templates, &pyramid).is_ok());
    assert_eq!(
        cull_reference(&uniforms, &objects, &templates[..1], &pyramid),
        Err(CullError::CountMismatch {
            objects: 2,
            templates: 1,
            object_count: 2
        })
    );
    let three = CullUniforms::new(&view_proj, &pyramid, 3);
    assert_eq!(
        cull_reference(&three, &objects, &templates, &pyramid),
        Err(CullError::CountMismatch {
            objects: 2,
            templates: 2,
            object_count: 3
        })
    );
    let other = HzbPyramid::build(&depth, 1);
    assert_eq!(
        cull_reference(&uniforms, &objects, &templates, &other),
        Err(CullError::PyramidMismatch)
    );
    let smaller = HzbPyramid::build(&DepthBuffer::new(16, 32).unwrap(), 0);
    assert_eq!(
        cull_reference(&uniforms, &objects, &templates, &smaller),
        Err(CullError::PyramidMismatch)
    );
}
