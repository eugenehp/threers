//! Every kernel against three.js r165's own results (`fixtures.rs`, written by
//! web/scripts/gen-math-fixtures.mjs): bit for bit where only arithmetic is
//! involved, to 1e-12 where libm's transcendentals may differ in the last ulp.

use super::fixtures::CASES;
use super::*;

fn a<const N: usize>(s: &[f64], o: usize) -> [f64; N] {
    std::array::from_fn(|i| s[o + i])
}

fn ord(p: f64) -> EulerOrder {
    EulerOrder::from_index(p as u32).unwrap()
}

/// The kernel `name` on scratch inputs `s` and params `p`, flattened.
fn run(name: &str, s: &[f64], p: &[f64]) -> Vec<f64> {
    let v = |x: &[f64]| x.to_vec();
    match name {
        "vec_add" => v(&vec_add::<3>(a(s, 0), a(s, 3))),
        "vec_add_scalar" => v(&vec_add_scalar::<3>(a(s, 0), p[0])),
        "vec_add_scaled" => v(&vec_add_scaled::<3>(a(s, 0), a(s, 3), p[0])),
        "vec_sub" => v(&vec_sub::<3>(a(s, 0), a(s, 3))),
        "vec_sub_scalar" => v(&vec_sub_scalar::<3>(a(s, 0), p[0])),
        "vec_mul" => v(&vec_mul::<3>(a(s, 0), a(s, 3))),
        "vec_mul_scalar" => v(&vec_mul_scalar::<3>(a(s, 0), p[0])),
        "vec_div" => v(&vec_div::<3>(a(s, 0), a(s, 3))),
        "vec_div_scalar" => v(&vec_div_scalar::<3>(a(s, 0), p[0])),
        "vec_min" => v(&vec_min::<3>(a(s, 0), a(s, 3))),
        "vec_max" => v(&vec_max::<3>(a(s, 0), a(s, 3))),
        "vec_clamp" => v(&vec_clamp::<3>(a(s, 0), a(s, 3), a(s, 6))),
        "vec_clamp_scalar" => v(&vec_clamp_scalar::<3>(a(s, 0), p[0], p[1])),
        "vec_clamp_length" => v(&vec_clamp_length::<3>(a(s, 0), p[0], p[1])),
        "vec_floor" => v(&vec_floor::<3>(a(s, 0))),
        "vec_ceil" => v(&vec_ceil::<3>(a(s, 0))),
        "vec_round" => v(&vec_round::<3>(a(s, 0))),
        "vec_round_to_zero" => v(&vec_round_to_zero::<3>(a(s, 0))),
        "vec_negate" => v(&vec_negate::<3>(a(s, 0))),
        "vec_dot" => vec![vec_dot::<3>(a(s, 0), a(s, 3))],
        "vec_length_sq" => vec![vec_length_sq::<3>(a(s, 0))],
        "vec_length" => vec![vec_length::<3>(a(s, 0))],
        "vec_manhattan_length" => vec![vec_manhattan_length::<3>(a(s, 0))],
        "vec_normalize" => v(&vec_normalize::<3>(a(s, 0))),
        "vec_set_length" => v(&vec_set_length::<3>(a(s, 0), p[0])),
        "vec_lerp" => v(&vec_lerp::<3>(a(s, 0), a(s, 3), p[0])),
        "vec_distance_to" => vec![vec_distance_to::<3>(a(s, 0), a(s, 3))],
        "vec_distance_to_squared" => vec![vec_distance_to_squared::<3>(a(s, 0), a(s, 3))],
        "vec_manhattan_distance_to" => vec![vec_manhattan_distance_to::<3>(a(s, 0), a(s, 3))],
        "vec_angle_to" => vec![vec_angle_to::<3>(a(s, 0), a(s, 3))],
        "v2_cross" => vec![v2_cross(a(s, 0), a(s, 2))],
        "v2_angle" => vec![v2_angle(a(s, 0))],
        "v2_apply_m3" => v(&v2_apply_m3(a(s, 0), &a(s, 2))),
        "v2_rotate_around" => v(&v2_rotate_around(a(s, 0), a(s, 2), p[0])),
        "v3_apply_m3" => v(&v3_apply_m3(a(s, 0), &a(s, 3))),
        "v3_apply_normal_matrix" => v(&v3_apply_normal_matrix(a(s, 0), &a(s, 3))),
        "v3_apply_m4" => v(&v3_apply_m4(a(s, 0), &a(s, 3))),
        "v3_transform_direction" => v(&v3_transform_direction(a(s, 0), &a(s, 3))),
        "v3_apply_quat" => v(&v3_apply_quat(a(s, 0), a(s, 3))),
        "v3_apply_euler" => v(&v3_apply_euler(a(s, 0), a(s, 3), ord(p[0]))),
        "v3_apply_axis_angle" => v(&v3_apply_axis_angle(a(s, 0), a(s, 3), p[0])),
        "v3_cross" => v(&v3_cross(a(s, 0), a(s, 3))),
        "v3_project_on_vector" => v(&v3_project_on_vector(a(s, 0), a(s, 3))),
        "v3_project_on_plane" => v(&v3_project_on_plane(a(s, 0), a(s, 3))),
        "v3_reflect" => v(&v3_reflect(a(s, 0), a(s, 3))),
        "v3_from_spherical_coords" => v(&v3_from_spherical_coords(p[0], p[1], p[2])),
        "v3_from_cylindrical_coords" => v(&v3_from_cylindrical_coords(p[0], p[1], p[2])),
        "v3_from_matrix_scale" => v(&v3_from_matrix_scale(&a(s, 0))),
        "v3_random_direction" => v(&v3_random_direction(p[0], p[1])),
        "v4_apply_m4" => v(&v4_apply_m4(a(s, 0), &a(s, 4))),
        "v4_axis_angle_from_quat" => v(&v4_axis_angle_from_quat(a(s, 0))),
        "v4_axis_angle_from_m4" => v(&v4_axis_angle_from_m4(&a(s, 0))),
        "quat_from_euler" => v(&quat_from_euler(a(s, 0), ord(p[0]))),
        "quat_from_axis_angle" => v(&quat_from_axis_angle(a(s, 0), p[0])),
        "quat_from_m4" => v(&quat_from_m4(&a(s, 0))),
        "quat_from_unit_vectors" => v(&quat_from_unit_vectors(a(s, 0), a(s, 3))),
        "quat_angle_to" => vec![quat_angle_to(a(s, 0), a(s, 4))],
        "quat_rotate_towards" => v(&quat_rotate_towards(a(s, 0), a(s, 4), p[0])),
        "quat_conjugate" => v(&quat_conjugate(a(s, 0))),
        "quat_normalize" => v(&quat_normalize(a(s, 0))),
        "quat_multiply" => v(&quat_multiply(a(s, 0), a(s, 4))),
        "quat_slerp" => v(&quat_slerp(a(s, 0), a(s, 4), p[0])),
        "quat_slerp_flat" => v(&quat_slerp_flat(a(s, 0), a(s, 4), p[0])),
        "quat_random" => v(&quat_random(p[0], p[1], p[2])),
        "euler_from_m4" => v(&euler_from_m4(&a(s, 0), ord(p[0]))),
        "euler_from_quat" => v(&euler_from_quat(a(s, 0), ord(p[0]))),
        "euler_reorder" => v(&euler_reorder(a(s, 0), ord(p[0]), ord(p[1]))),
        "m3_multiply" => v(&m3_multiply(&a(s, 0), &a(s, 9))),
        "m3_multiply_scalar" => v(&m3_multiply_scalar(&a(s, 0), p[0])),
        "m3_determinant" => vec![m3_determinant(&a(s, 0))],
        "m3_invert" => v(&m3_invert(&a(s, 0))),
        "m3_transpose" => v(&m3_transpose(&a(s, 0))),
        "m3_scale" => v(&m3_scale(&a(s, 0), p[0], p[1])),
        "m3_rotate" => v(&m3_rotate(&a(s, 0), p[0])),
        "m3_translate" => v(&m3_translate(&a(s, 0), p[0], p[1])),
        "m3_from_m4" => v(&m3_from_m4(&a(s, 0))),
        "m3_normal_matrix" => v(&m3_normal_matrix(&a(s, 0))),
        "m3_uv_transform" => v(&m3_uv_transform(p[0], p[1], p[2], p[3], p[4], p[5], p[6])),
        "m3_make_rotation" => v(&m3_make_rotation(p[0])),
        "m4_multiply" => v(&m4_multiply(&a(s, 0), &a(s, 16))),
        "m4_multiply_scalar" => v(&m4_multiply_scalar(&a(s, 0), p[0])),
        "m4_determinant" => vec![m4_determinant(&a(s, 0))],
        "m4_invert" => v(&m4_invert(&a(s, 0))),
        "m4_extract_rotation" => v(&m4_extract_rotation(&a(s, 0))),
        "m4_scale" => v(&m4_scale(&a(s, 0), a(s, 16))),
        "m4_max_scale_on_axis" => vec![m4_max_scale_on_axis(&a(s, 0))],
        "m4_compose" => v(&m4_compose(a(s, 0), a(s, 3), a(s, 7))),
        "m4_decompose" => {
            let (p, q, sc) = m4_decompose(&a(s, 0));
            [&p[..], &q, &sc].concat()
        }
        "m4_from_quat" => v(&m4_from_quat(a(s, 0))),
        "m4_from_euler" => v(&m4_from_euler(a(s, 0), ord(p[0]))),
        // three.js leaves the receiver's other seven entries; from an identity
        // receiver they are the identity's, as ours.
        "m4_look_at" => v(&m4_look_at(a(s, 0), a(s, 3), a(s, 6))),
        "m4_make_rotation_x" => v(&m4_make_rotation_x(p[0])),
        "m4_make_rotation_y" => v(&m4_make_rotation_y(p[0])),
        "m4_make_rotation_z" => v(&m4_make_rotation_z(p[0])),
        "m4_make_rotation_axis" => v(&m4_make_rotation_axis(a(s, 0), p[0])),
        "m4_make_perspective" => v(&m4_make_perspective(p[0], p[1], p[2], p[3], p[4], p[5])),
        "m4_make_perspective_fov" => v(&m4_make_perspective_fov(p[0], p[1], p[2], p[3])),
        "m4_make_orthographic" => v(&m4_make_orthographic(p[0], p[1], p[2], p[3], p[4], p[5])),
        "mathutils_clamp" => vec![mathutils_clamp(p[0], p[1], p[2])],
        "mathutils_euclidean_modulo" => vec![mathutils_euclidean_modulo(p[0], p[1])],
        "mathutils_map_linear" => vec![mathutils_map_linear(p[0], p[1], p[2], p[3], p[4])],
        "mathutils_inverse_lerp" => vec![mathutils_inverse_lerp(p[0], p[1], p[2])],
        "mathutils_lerp" => vec![mathutils_lerp(p[0], p[1], p[2])],
        "mathutils_damp" => vec![mathutils_damp(p[0], p[1], p[2], p[3])],
        "mathutils_pingpong" => vec![mathutils_pingpong(p[0], p[1])],
        "mathutils_smoothstep" => vec![mathutils_smoothstep(p[0], p[1], p[2])],
        "mathutils_smootherstep" => vec![mathutils_smootherstep(p[0], p[1], p[2])],
        "mathutils_deg_to_rad" => vec![mathutils_deg_to_rad(p[0])],
        "mathutils_rad_to_deg" => vec![mathutils_rad_to_deg(p[0])],
        "mathutils_is_power_of_two" => vec![mathutils_is_power_of_two(p[0]) as u8 as f64],
        "mathutils_ceil_power_of_two" => vec![mathutils_ceil_power_of_two(p[0])],
        "mathutils_floor_power_of_two" => vec![mathutils_floor_power_of_two(p[0])],
        "mathutils_seeded_random" => vec![mathutils_seeded_random(Some(p[0]))],
        "mathutils_normalize" => vec![mathutils_normalize(p[0], p[1] as u32)],
        "mathutils_denormalize" => vec![mathutils_denormalize(p[0], p[1] as u32)],
        "mathutils_rand_int" => vec![mathutils_rand_int(p[0], p[1], p[2])],
        "mathutils_rand_float" => vec![mathutils_rand_float(p[0], p[1], p[2])],
        "mathutils_rand_float_spread" => vec![mathutils_rand_float_spread(p[0], p[1])],
        "mathutils_quat_from_proper_euler" => {
            v(&mathutils_quat_from_proper_euler(p[0], p[1], p[2], p[3] as u32).unwrap())
        }
        _ => panic!("no kernel {name}"),
    }
}

#[test]
fn kernels_match_threejs() {
    let mut bad = Vec::new();
    for (i, (name, s, p, want, exact)) in CASES.iter().enumerate() {
        let got = run(name, s, p);
        let ok = got.len() == want.len()
            && got.iter().zip(want.iter()).all(|(g, w)| {
                if *exact {
                    g.to_bits() == w.to_bits() || (g.is_nan() && w.is_nan())
                } else {
                    (g - w).abs() <= 1e-12 * w.abs().max(1.0) || (g.is_nan() && w.is_nan())
                }
            });
        if !ok {
            bad.push(format!("#{i} {name}: got {got:?}, three.js {want:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} cases differ:\n{}",
        bad.len(),
        CASES.len(),
        bad.join("\n")
    );
}

#[test]
fn euler_order_round_trips() {
    for i in 0..6 {
        let o = EulerOrder::from_index(i).unwrap();
        assert_eq!(EulerOrder::parse(o.as_str()), Some(o));
        assert_eq!(o as u32, i);
    }
    assert_eq!(EulerOrder::from_index(6), None);
    assert_eq!(EulerOrder::parse("xyz"), None);
}

#[test]
fn js_semantics() {
    assert!(js_min(f64::NAN, 1.0).is_nan() && js_max(1.0, f64::NAN).is_nan());
    assert!(js_min(0.0, -0.0).is_sign_negative() && js_max(-0.0, 0.0).is_sign_positive());
    assert_eq!(js_round(2.5), 3.0);
    assert_eq!(js_round(-2.5), -2.0);
    assert!(js_round(-0.4).is_sign_negative());
    assert_eq!(js_round(0.49999999999999994), 0.0);
}

/// The componentwise kernels write lanes 0–3 out by hand and loop over the
/// rest (`lanes!` in ops.rs, for the size-tuned wasm build): every width, the
/// loop tail included, matches a plain loop, and sums keep their left-to-right
/// order to the bit.
#[test]
fn kernels_cover_every_lane() {
    fn check<const N: usize>() {
        let a: [f64; N] = std::array::from_fn(|i| 0.1 + i as f64 * 1.7);
        let b: [f64; N] = std::array::from_fn(|i| 1e16 - i as f64 * 0.3);
        let lo: [f64; N] = std::array::from_fn(|i| i as f64);
        let hi: [f64; N] = std::array::from_fn(|i| i as f64 + 1.0);
        assert_eq!(vec_add(a, b), std::array::from_fn(|i| a[i] + b[i]));
        assert_eq!(vec_mul_scalar(a, 3.0), a.map(|x| x * 3.0));
        assert_eq!(
            vec_clamp(a, lo, hi),
            std::array::from_fn(|i| a[i].clamp(lo[i], hi[i]))
        );
        let (mut dot, mut manhattan) = (a[0] * b[0], a[0].abs());
        for i in 1..N {
            dot += a[i] * b[i];
            manhattan += a[i].abs();
        }
        assert_eq!(vec_dot(a, b).to_bits(), dot.to_bits(), "N = {N}");
        assert_eq!(
            vec_manhattan_length(a).to_bits(),
            manhattan.to_bits(),
            "N = {N}"
        );
    }
    check::<1>();
    check::<2>();
    check::<3>();
    check::<4>();
    check::<5>();
    check::<7>();
}

/// The matrix kernels are written out cell by cell for the size-tuned wasm
/// build (`mat_cell` in ops.rs): each matches the loop it replaced to the bit,
/// on values where a reordered sum or product would show.
#[test]
fn matrix_kernels_match_their_loops() {
    let mut seed = 0x2545f4914f6cdd1d_u64;
    let mut val = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    };
    fn mul<const N: usize, const NN: usize>(a: &[f64; NN], b: &[f64; NN]) -> [f64; NN] {
        std::array::from_fn(|i| {
            let (col, row) = (i / N, i % N);
            let mut s = a[row] * b[col * N];
            for k in 1..N {
                s += a[k * N + row] * b[col * N + k];
            }
            s
        })
    }
    let bits = |m: &[f64]| m.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    for _ in 0..1000 {
        let a: Mat4 = std::array::from_fn(|_| val() * 1e3);
        let b: Mat4 = std::array::from_fn(|_| val());
        let (a3, b3): (Mat3, Mat3) = (std::array::from_fn(|i| a[i]), std::array::from_fn(|i| b[i]));
        let (s, v) = (val(), [val(), val(), val()]);
        assert_eq!(bits(&m4_multiply(&a, &b)), bits(&mul::<4, 16>(&a, &b)));
        assert_eq!(bits(&m3_multiply(&a3, &b3)), bits(&mul::<3, 9>(&a3, &b3)));
        assert_eq!(bits(&m4_multiply_scalar(&a, s)), bits(&a.map(|x| x * s)));
        assert_eq!(bits(&m3_multiply_scalar(&a3, s)), bits(&a3.map(|x| x * s)));
        let mut scaled = a;
        for i in 0..12 {
            scaled[i] *= v[i / 4];
        }
        assert_eq!(bits(&m4_scale(&a, v)), bits(&scaled));
        let l = v3_from_matrix_scale(&a).map(|l| 1.0 / l);
        let mut rot = [0.0; 16];
        for i in 0..3 {
            rot[i] = a[i] * l[0];
            rot[4 + i] = a[4 + i] * l[1];
            rot[8 + i] = a[8 + i] * l[2];
        }
        rot[15] = 1.0;
        assert_eq!(bits(&m4_extract_rotation(&a)), bits(&rot));
        // `m4_rows` transposes `Matrix4.set`'s rows into columns.
        let (c, sn) = (s.cos(), s.sin());
        let x = [
            1.0, 0.0, 0.0, 0.0, 0.0, c, sn, 0.0, 0.0, -sn, c, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        assert_eq!(bits(&m4_make_rotation_x(s)), bits(&x));
    }
}

#[test]
fn seeded_random_keeps_running_seed() {
    // three.js: seededRandom(1) then seededRandom() continue one stream.
    let first = mathutils_seeded_random(Some(1.0));
    let second = mathutils_seeded_random(None);
    assert_ne!(first, second);
    assert_eq!(mathutils_seeded_random(Some(1.0)), first);
}

#[test]
fn uuid_is_version_4() {
    mathutils_seed_uuid(0.25);
    let a = mathutils_generate_uuid();
    let b = mathutils_generate_uuid();
    assert_ne!(a, b);
    assert_eq!(a.len(), 36);
    let c: Vec<char> = a.chars().collect();
    assert_eq!(
        (c[8], c[13], c[14], c[18], c[23]),
        ('-', '-', '4', '-', '-')
    );
    assert!(matches!(c[19], '8' | '9' | 'a' | 'b'));
    assert!(a
        .chars()
        .all(|ch| ch == '-' || ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()));
}
