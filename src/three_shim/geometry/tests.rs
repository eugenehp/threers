//! Against three.js r165, run in node (values printed by `BufferGeometry` /
//! `BufferAttribute` / `DataUtils` themselves).

use super::*;

fn quad() -> (Vec<f32>, Vec<f32>, Vec<u32>) {
    let pos = vec![0.0, 0.0, 0.0, 1.0, 0.1, 0.0, 0.2, 1.0, 0.3, 1.3, 1.1, -0.4];
    let uv = vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    (pos, uv, vec![0, 1, 2, 2, 1, 3])
}

const NORMALS: [f32; 12] = [
    0.02925889566540718,
    -0.2925889492034912,
    0.9557905793190002,
    0.3188334107398987,
    -0.03234541788697243,
    0.947258710861206,
    0.3188334107398987,
    -0.03234541788697243,
    0.947258710861206,
    0.5164136290550232,
    0.17996233701705933,
    0.8372159600257874,
];

#[test]
fn vertex_normals_match_three_indexed() {
    let (pos, _, index) = quad();
    let mut normals = vec![7.0f32; 12];
    compute_vertex_normals(&pos, 3, Some(&index), &mut normals);
    assert_eq!(normals, NORMALS);
}

#[test]
fn vertex_normals_match_three_unindexed_with_a_stray_vertex() {
    let pos = [
        0.0f32, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.5, 5.0, 5.0, 5.0,
    ];
    let mut normals = vec![0.0f32; 12];
    compute_vertex_normals(&pos, 3, None, &mut normals);
    let n = [0.0, -0.16439898312091827, 0.986393928527832];
    assert_eq!(normals[..9], [n, n, n].concat()[..]);
    // three.js reads past the end for the incomplete last triangle: NaN.
    assert!(normals[9..].iter().all(|v| v.is_nan()));
}

#[test]
fn tangents_match_three() {
    let (pos, uv, index) = quad();
    let f = |v: &[f32]| v.iter().map(|&x| f64::from(x)).collect::<Vec<_>>();
    let mut tangents = vec![0.0f32; 16];
    compute_tangents(&f(&pos), &f(&NORMALS), &f(&uv), &index, &[], &mut tangents);
    let three: [f32; 16] = [
        0.9950371980667114,
        0.09950371831655502,
        -2.939368748400284e-10,
        1.0,
        0.9448346495628357,
        0.08998426795005798,
        -0.31494489312171936,
        1.0,
        0.9448346495628357,
        0.08998426795005798,
        -0.31494489312171936,
        1.0,
        0.8411909937858582,
        0.07647193223237991,
        -0.5353034138679504,
        1.0,
    ];
    assert_eq!(tangents, three);
}

#[test]
fn normalized_int16_apply_matrix4_matches_three() {
    // makeRotationAxis((1,2,3).normalize(), 0.7).setPosition(0.1, -0.2, 0.05)
    let axis = vec_normalize([1.0, 2.0, 3.0]);
    let (c, s) = (0.7f64.cos(), 0.7f64.sin());
    let t = 1.0 - c;
    let [x, y, z] = axis;
    let (tx, ty) = (t * x, t * y);
    let m = [
        tx * x + c,
        tx * y + s * z,
        tx * z - s * y,
        0.0,
        tx * y - s * z,
        ty * y + c,
        ty * z + s * x,
        0.0,
        tx * z + s * y,
        ty * z - s * x,
        t * z * z + c,
        0.0,
        0.1,
        -0.2,
        0.05,
        1.0,
    ];
    let mut a: Vec<i16> = vec![1000, -2000, 3000, 32767, 0, -32768];
    let l = Layout::packed(3, 2.0, ArrayKind::I16, true);
    attr_transform(&mut a, &l, Transform::Matrix4, &m).unwrap();
    assert_eq!(a, [6208, -7882, 3547, 15954, 13812, 27527]);
}

#[test]
fn half_floats_match_three() {
    let to: Vec<u16> = [1.0 / 3.0, 65519.0, 1e-6, -2.5, 70000.0, 6e-8]
        .into_iter()
        .map(to_half)
        .collect();
    assert_eq!(to, [13653, 31743, 16, 49408, 31743, 1]);
    let from: Vec<f64> = [0x3555, 0x0001, 0xfbff, 0x7c00]
        .into_iter()
        .map(from_half)
        .collect();
    assert_eq!(
        from,
        [
            0.333251953125,
            5.960464477539063e-8,
            -65504.0,
            f64::INFINITY
        ]
    );
}

#[test]
fn normalisation_and_typed_array_stores_follow_js() {
    assert_eq!(normalize(0.5, ArrayKind::U8), Ok(128.0));
    assert_eq!(denormalize(-128.0, ArrayKind::I8), Ok(-1.0));
    assert_eq!(normalize(0.5, ArrayKind::F64), Err(INVALID_COMPONENT));
    assert_eq!(js_store(ArrayKind::I8, 200.7), -56.0);
    assert_eq!(js_store(ArrayKind::U8Clamped, 2.5), 2.0);
    assert_eq!(js_store(ArrayKind::U8Clamped, 300.0), 255.0);
    assert_eq!(js_store(ArrayKind::U16, -1.0), 65535.0);
    assert_eq!(js_store(ArrayKind::I32, f64::NAN), 0.0);
}

#[test]
fn interleaved_layout_reads_and_writes_its_own_components() {
    // stride 5: xyz at offset 0, uv at 3
    let mut a = vec![1.0f32, 2.0, 3.0, 0.25, 0.5, 4.0, 5.0, 6.0, 0.75, 1.0];
    let uv = Layout {
        item_size: 2,
        stride: 5,
        offset: 3,
        count: 2.0,
        normalized: false,
        kind: ArrayKind::F32,
    };
    assert_eq!(gather(&a, &uv), [0.25, 0.5, 0.75, 1.0]);
    scatter(&mut a, &uv, &[9.0, 8.0, 7.0, 6.0]).unwrap();
    assert_eq!(a, [1.0, 2.0, 3.0, 9.0, 8.0, 4.0, 5.0, 6.0, 7.0, 6.0]);
    let xyz = Layout { item_size: 3, ..uv };
    let xyz = Layout { offset: 0, ..xyz };
    assert_eq!(
        expand(&a, &xyz, &[1, 0, 1]),
        [4.0, 5.0, 6.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    );
}

#[test]
fn geometry_bookkeeping() {
    assert_eq!(item_count(10.0, 3.0, true), 3.0);
    assert_eq!(item_count(10.0, 4.0, false), 2.5);
    assert_eq!(triangle_count(Some(7.0), 0.0, 3.0), 2.0);
    assert_eq!(triangle_count(None, 18.0, 0.0), 2.0);
    assert!(check_polygons(&[2, 1], 3.0).is_ok());
    assert_eq!(
        check_polygons(&[2, 0], 2.0),
        Err("setPolygons: polygon 1 has zero triangles".into())
    );
    assert_eq!(merge_length(9.0, 6.0, 3.0, 2.0), 3.0);
    assert_eq!(segments(0.4), 1.0);
}
