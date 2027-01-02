use super::expr::{quaternion_from_euler, Expr};
use super::*;
use crate::animation::{KeyframeTrack, TrackTarget};
use crate::core::{Mesh, Object3D, ObjectId, ObjectKind};
use crate::easing::Easing;
use crate::geometries::BoxGeometry;
use crate::lights::{PointLight, SpotLight};
use crate::materials::{
    Material, PhysicalMaterial, ShaderMaterial, StandardMaterial, UniformKind, UniformLayout,
};
use crate::math::{Color, Euler, Quaternion, Vector3};
use crate::scene::Scene;
use crate::PerspectiveCamera;
use std::sync::Arc;

fn value(src: &str) -> ParamValue {
    at(src, 0.0)
}
fn at(src: &str, time: f64) -> ParamValue {
    let mut p = Params::new();
    p.set("v", [1.0, 2.0, 3.0]).unwrap();
    p.set("tint", Color::new(0.25, 0.5, 1.0)).unwrap();
    p.set("part.width", 40.0).unwrap();
    p.set_expr("out", src).unwrap();
    p.update(time).unwrap_or_else(|e| panic!("{src}: {e}"));
    p.get("out").unwrap()
}
fn fails(src: &str) -> String {
    let mut p = Params::new();
    p.set("v", [1.0, 2.0, 3.0]).unwrap();
    match p.set_expr("out", src) {
        Err(e) => e.message,
        Ok(()) => p.update(0.0).expect_err(src).message,
    }
}
fn close(a: ParamValue, b: f64) {
    let a = a.as_number().unwrap();
    assert!((a - b).abs() < 1e-9, "{a} is not {b}");
}
fn mesh(name: &str, material: Material) -> Object3D {
    let mut o = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), material));
    o.name = name.into();
    o
}
fn standard() -> Material {
    Material::Standard(StandardMaterial::new(Color::WHITE))
}
fn quaternion(s: &Scene, id: ObjectId) -> Quaternion {
    s.arena.get(id).unwrap().quaternion
}
/// Whether two quaternions are one rotation.
fn same(a: Quaternion, b: Quaternion) -> bool {
    (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w).abs() > 0.99999
}

#[test]
fn operators_bind_as_they_do_in_a_formula() {
    for (src, want) in [
        ("1 + 2 * 3", 7.0),
        ("10 - 4 - 3", 3.0),
        ("-2 ^ 2", -4.0),
        ("2 ^ 3 ^ 2", 512.0),
        ("2 ^ -1", 0.5),
        ("-7 % 3", 2.0),
        ("5 % 0", 0.0),
        ("1.5e2 + .5", 150.5),
        ("1 < 2 ? 10 : 20", 10.0),
        ("0 ? 1 : 0 ? 2 : 3", 3.0),
        ("(1 < 2) + (2 < 1)", 1.0),
        ("part.width / 2", 20.0),
        ("v.y + tint.b", 3.0),
        ("cross(v, vec(0, 0, 1)).x", 2.0),
        ("length(vec(3, 4, 0))", 5.0),
        ("clamp(12, 0, 10) + smoothstep(0, 2, 1)", 10.5),
        ("degrees(pi)", 180.0),
        ("mod(5, 3) + sign(-4) + sign(0)", 1.0),
    ] {
        close(value(src), want);
    }
    assert_eq!(value("true && !false || 1 / 0 > 0"), true.into());
    assert_eq!(value("v * 2 + 1"), [3.0, 5.0, 7.0].into());
    assert_eq!(value("tint * 2"), ParamValue::Color([0.5, 1.0, 2.0]));
    assert_eq!(value("v == vec(1, 2, 3)"), true.into());
    close(at("time * 2", 1.25), 2.5);
}

/// The formula fields and these share a grammar: the same source gives the
/// same number.
#[cfg(not(threers_lean))]
#[test]
fn agrees_with_the_geometry_nodes_formulas() {
    use crate::geometry_nodes::{nodes, Domain, Field};
    let one = nodes::mesh_line(1, Vector3::ZERO, Vector3::ZERO);
    for src in [
        "1 + 2 * 3 - 4 / 8",
        "-3 ^ 2 + 2 ^ -1",
        "-7.5 % 2",
        "mod(-1, 4)",
        "smoothstep(0, 4, 1)",
        "step(2, 2) + step(2, 1)",
        "min(3, 2) * max(4, 5)",
        "mix(2, 6, 0.25)",
        "atan2(1, 2) + fract(-1.25) + round(2.6)",
        "1 > 2 ? 3 : 4 > 3 ? 5 : 6",
        "dot(normalize(vec(1, 2, 2)), vec(3, 3, 3))",
    ] {
        let g = nodes::store_named_attribute(
            &one,
            Domain::Point,
            "out",
            &Field::vector(0.0, 0.0, 0.0).add(Field::formula(src).unwrap()),
        );
        let b = nodes::set_position(
            &g,
            &true.into(),
            Some(&Field::attribute("out")),
            &Field::vector(0.0, 0.0, 0.0),
        );
        let x = b.mesh.as_ref().unwrap().positions[0].x as f64;
        let ours = value(src).as_number().unwrap();
        assert!((ours - x).abs() < 1e-5, "{src}: {ours}, formula {x}");
    }
}

#[test]
fn mistakes_are_named_and_placed() {
    for (src, says) in [
        ("", "ends early"),
        ("1 +", "ends early"),
        ("1 2", "unexpected 2 at 2"),
        ("(1", "expected \")\" at 2"),
        ("sin(1, 2)", "takes 1 argument, not 2 at 0"),
        ("nope(1)", "unknown function"),
        ("1 $ 2", "unexpected '$' at 2"),
        ("é", "unexpected 'é' at 0"),
        ("1.2.3", "bad number"),
        ("missing + 1", "no parameter \"missing\""),
        ("missing.x", "no parameter \"missing.x\""),
        ("v.q", "no parameter \"v.q\""),
        ("v.w", "without that component"),
        ("v < 2", "takes a number, not a vector"),
        ("v ? 1 : 2", "condition"),
        ("1 / 0", "finite"),
        ("sqrt(-1)", "finite"),
        ("value_at(3, 1)", "parameter's name"),
        ("euler(0, 0, 0) + 1", "does not take a rotation"),
    ] {
        let m = fails(src);
        assert!(m.contains(says), "{src:?} says {m:?}");
    }
}

#[test]
fn deep_and_endless_expressions_are_refused_rather_than_overflowing() {
    let deep = |n: usize| format!("{}1{}", "(".repeat(n), ")".repeat(n));
    assert!(Expr::parse(&deep(20)).is_ok());
    assert!(fails(&deep(100_000)).contains("deeply"));
    assert!(fails(&"-".repeat(100_000)).contains("deeply"));
    assert!(fails(&vec!["1"; 100_000].join("+")).contains("operators"));

    // Any length of plain chain, but only so much of value_at's.
    let mut p = Params::new();
    p.set("p0", 1.0).unwrap();
    for i in (1..5000).rev() {
        p.set_expr(&format!("p{i}"), &format!("p{} + 1", i - 1))
            .unwrap();
    }
    p.update(0.0).unwrap();
    assert_eq!(p.number("p4999"), Some(5000.0));
    for (n, ok) in [(100, true), (5000, false)] {
        let mut p = Params::new();
        p.set_expr("p0", "time").unwrap();
        for i in 1..n {
            p.set_expr(&format!("p{i}"), &format!("value_at(p{}, time - 1)", i - 1))
                .unwrap();
        }
        assert_eq!(p.update(0.0).is_ok(), ok, "{n}");
        if ok {
            assert_eq!(p.number("p99"), Some(-99.0));
        }
    }
    // Each asks the last for two times of its own: 2^40 of them.
    let mut p = Params::new();
    p.set_expr("p0", "time").unwrap();
    for i in 1..40 {
        let (l, s) = (i - 1, 1.0 / (i as f64 + 0.123));
        p.set_expr(
            &format!("p{i}"),
            &format!("value_at(p{l}, time * {s}) + value_at(p{l}, time - {s})"),
        )
        .unwrap();
    }
    assert!(p.update(1.0).is_err());
}

#[test]
fn values_flow_through_in_any_order_of_definition() {
    let mut p = Params::new();
    p.set_expr("area", "width * height").unwrap();
    p.set_expr("height", "width / 2").unwrap();
    assert!(p.update(0.0).is_err(), "width is not there yet");
    assert_eq!(p.errors().len(), 2);
    p.set("width", 10.0).unwrap();
    p.update(0.0).unwrap();
    assert_eq!(p.number("area"), Some(50.0));
    let r = p.revision();
    p.update(1.0).unwrap();
    assert_eq!(p.revision(), r, "nothing moved");
    assert!(!p.changed("area"));
    p.set("width", 20.0).unwrap();
    p.update(1.0).unwrap();
    assert!(p.changed("area") && p.changed("width"));
    assert_eq!(p.revision(), r + 1);
    assert_eq!(p.number("area"), Some(200.0));
    assert_eq!(p.names().collect::<Vec<_>>(), ["area", "height", "width"]);
}

#[test]
fn a_ring_is_an_error_that_shows_the_ring_and_spares_the_rest() {
    let mut p = Params::new();
    p.set("a", 1.0).unwrap();
    p.set_expr("b", "a + 1").unwrap();
    p.set_expr("c", "b").unwrap();
    p.set_expr("free", "time").unwrap();
    p.set_expr("after", "c * 2").unwrap();
    p.update(0.0).unwrap();
    p.set_expr("a", "c").unwrap();
    let e = p.update(3.0).unwrap_err();
    assert!(e.message.contains("depends on itself"), "{e}");
    assert!(e.message.contains("a → c → b → a"), "{e}");
    let failed: Vec<&str> = p.errors().iter().map(|e| e.param.as_str()).collect();
    assert_eq!(failed.len(), 4, "{failed:?}");
    assert_eq!(p.number("free"), Some(3.0));
    assert_eq!(p.number("after"), Some(4.0), "keeps its last value");
    p.set("a", 5.0).unwrap();
    p.update(3.0).unwrap();
    assert_eq!(p.number("after"), Some(12.0));
    p.set_expr("a", "a").unwrap();
    assert!(p.update(0.0).is_err(), "itself directly");
}

#[test]
fn a_whole_name_comes_before_a_component() {
    let mut p = Params::new();
    p.set("size", [1.0, 2.0, 3.0]).unwrap();
    p.set_expr("out", "size.x").unwrap();
    p.update(0.0).unwrap();
    assert_eq!(p.number("out"), Some(1.0));
    p.set("size.x", 9.0).unwrap();
    p.update(0.0).unwrap();
    assert_eq!(p.number("out"), Some(9.0));
    assert!(p.remove("size.x") && !p.remove("size.x"));
    p.update(0.0).unwrap();
    assert_eq!(p.number("out"), Some(1.0));
}

#[test]
fn removing_keeps_the_others_in_their_places() {
    let mut p = Params::new();
    for (n, v) in [("a", 1.0), ("b", 2.0), ("c", 3.0)] {
        p.set(n, v).unwrap();
    }
    p.set_expr("sum", "a + c").unwrap();
    p.update(0.0).unwrap();
    p.remove("a");
    assert_eq!((p.number("b"), p.number("c")), (Some(2.0), Some(3.0)));
    assert!(p.update(0.0).unwrap_err().message.contains("\"a\""));
    assert_eq!(p.number("sum"), Some(4.0));
}

#[test]
fn names_and_values_that_cannot_be_are_refused() {
    let mut p = Params::new();
    for bad in [
        "", "1a", "a b", "a.", ".a", "a..b", "a-b", "time", "pi", "é",
    ] {
        assert!(p.set(bad, 1.0).is_err(), "{bad:?}");
    }
    assert!(p.set("a", f64::NAN).is_err());
    assert!(p.set_keys("k", Keys::new()).is_err());
    assert!(p
        .set_keys("k", Keys::new().key(0.0, 1.0).key(1.0, true))
        .is_err());
    assert!(p.set_keys("k", Keys::new().key(f64::NAN, 1.0)).is_err());
    let steep = Ease::Bezier(1.5, 0.0, 0.0, 1.0);
    assert!(p.set_keys("k", Keys::new().eased(0.0, 1.0, steep)).is_err());
    assert!(p.is_empty(), "nothing half made");
    p.set("a", 1.0).unwrap();
    assert!(p.set_range("a", 2.0, 1.0).is_err());
    assert!(p.update(f64::INFINITY).is_err());
}

#[test]
fn a_range_holds_whatever_the_source() {
    let mut p = Params::new();
    p.set("a", 5.0).unwrap();
    p.set_range("a", 0.0, 2.0).unwrap();
    assert_eq!(p.number("a"), Some(2.0));
    p.update(0.0).unwrap();
    assert_eq!(p.number("a"), Some(2.0));
    p.set_expr("a", "time").unwrap();
    p.update(-4.0).unwrap();
    assert_eq!(p.number("a"), Some(0.0));
}

#[test]
fn keys_ease_and_carry_on_past_their_ends() {
    let ramp = |after| {
        Keys::new()
            .key(1.0, 10.0)
            .key(3.0, 20.0)
            .before(after)
            .after(after)
    };
    let s = |k: &Keys, t: f64| k.sample(t).unwrap().as_number().unwrap();
    let k = ramp(Extrapolate::Hold);
    assert_eq!(
        [s(&k, 0.0), s(&k, 1.0), s(&k, 2.0), s(&k, 9.0)],
        [10.0, 10.0, 15.0, 20.0]
    );
    let k = ramp(Extrapolate::Repeat);
    assert_eq!([s(&k, 4.0), s(&k, 0.0), s(&k, 6.0)], [15.0, 15.0, 15.0]);
    let k = ramp(Extrapolate::PingPong);
    assert_eq!([s(&k, 3.5), s(&k, 5.5), s(&k, 0.5)], [17.5, 12.5, 12.5]);
    let k = ramp(Extrapolate::Offset);
    assert_eq!([s(&k, 4.0), s(&k, 0.0), s(&k, 8.0)], [25.0, 5.0, 45.0]);
    let lone = Keys::new().key(1.0, 7.0).after(Extrapolate::Repeat);
    assert_eq!([s(&lone, 0.0), s(&lone, 5.0)], [7.0, 7.0]);

    let mid = |e| s(&Keys::new().eased(0.0, 0.0, e).key(1.0, 1.0), 0.25);
    assert_eq!(mid(Ease::Hold), 0.0);
    assert_eq!(mid(Ease::Curve(Easing::QuadIn)), 0.0625);
    assert!(
        (mid(Ease::Bezier(0.3, 0.3, 0.7, 0.7)) - 0.25).abs() < 1e-9,
        "a straight one"
    );
    // CSS's `ease`, as browsers have it.
    assert!((mid(Ease::Bezier(0.25, 0.1, 0.25, 1.0)) - 0.408511).abs() < 1e-5);
}

#[test]
fn smooth_keys_have_no_corner() {
    let e = Ease::Smooth;
    let k = Keys::new()
        .eased(0.0, 0.0, e)
        .eased(1.0, 3.0, e)
        .eased(3.0, 4.0, e)
        .key(4.0, 0.0);
    let s = |t: f64| k.sample(t).unwrap().as_number().unwrap();
    for (t, v) in [(0.0, 0.0), (1.0, 3.0), (3.0, 4.0), (4.0, 0.0)] {
        assert!((s(t) - v).abs() < 1e-12);
    }
    let h = 1e-5;
    for t in [1.0, 3.0] {
        let (l, r) = ((s(t) - s(t - h)) / h, (s(t + h) - s(t)) / h);
        assert!((l - r).abs() < 1e-3, "{l} before {t}, {r} after");
    }
    // A straight run stays straight, uneven times and all.
    let k = Keys::new()
        .eased(0.0, 0.0, e)
        .eased(1.0, 1.0, e)
        .eased(4.0, 4.0, e)
        .key(5.0, 5.0);
    assert!((k.sample(2.5).unwrap().as_number().unwrap() - 2.5).abs() < 1e-12);
}

#[test]
fn rotations_turn_the_short_way_at_an_even_rate() {
    let half = std::f64::consts::PI / 2.0;
    let a = ParamValue::Rotation(quaternion_from_euler([0.0, 0.0, 0.0]));
    let ParamValue::Rotation(q) = ParamValue::Rotation(quaternion_from_euler([0.0, half, 0.0]))
    else {
        unreachable!()
    };
    let b = ParamValue::Rotation(q.map(|c| -c)); // the same rotation, negated
    for ease in [Ease::Linear, Ease::Smooth] {
        let ParamValue::Rotation(m) = Keys::new()
            .eased(0.0, a, ease)
            .key(1.0, b)
            .sample(0.5)
            .unwrap()
        else {
            unreachable!()
        };
        let want = quaternion_from_euler([0.0, half / 2.0, 0.0]);
        let dot: f64 = (0..4).map(|i| m[i] * want[i]).sum();
        assert!(dot.abs() > 1.0 - 1e-9, "{ease:?}: {m:?}");
    }
    let e = Euler::new(0.3, -0.7, 1.9);
    let ours = quaternion_from_euler([0.3, -0.7, 1.9]).map(|c| c as f32);
    assert!(same(
        Quaternion::from_euler(e),
        Quaternion::new(ours[0], ours[1], ours[2], ours[3])
    ));
}

#[test]
fn a_loaded_track_can_drive_a_parameter() {
    let mut scene = Scene::new();
    let id = scene.add(Object3D::group());
    let track = KeyframeTrack::scalar(id, TrackTarget::Scalar, vec![0.0, 2.0], vec![1.0, 5.0]);
    let mut p = Params::new();
    p.set_keys("a", Keys::from_track(&track).unwrap()).unwrap();
    p.update(0.5).unwrap();
    assert_eq!(p.number("a"), Some(2.0));
    let empty = KeyframeTrack::scalar(id, TrackTarget::Scalar, vec![], vec![]);
    assert!(Keys::from_track(&empty).is_none());
}

#[test]
fn value_at_follows_late_and_wiggle_stays_in_bounds() {
    let mut p = Params::new();
    p.set_keys("lead", Keys::new().key(0.0, 0.0).key(1.0, 10.0))
        .unwrap();
    p.set_expr("follow", "value_at(lead, time - 0.25)").unwrap();
    p.set_expr("w", "wiggle(3, 2)").unwrap();
    p.set_expr("other", "wiggle(3, 2, 1)").unwrap();
    p.set_expr("w3", "wiggle(3, vec(1, 2, 3))").unwrap();
    p.update(0.75).unwrap();
    assert_eq!(p.number("follow"), Some(5.0));
    let mut seen = Vec::new();
    for i in 0..2000 {
        p.update(i as f64 / 100.0).unwrap();
        let (w, o) = (p.number("w").unwrap(), p.number("other").unwrap());
        assert!(w.abs() <= 2.0 && o.abs() <= 2.0);
        seen.push((w, o, p.get("w3").unwrap().as_vector().unwrap()));
    }
    let (lo, hi) = seen
        .iter()
        .fold((9.0f64, -9.0f64), |a, s| (a.0.min(s.0), a.1.max(s.0)));
    assert!(lo < -1.0 && hi > 1.0, "it moves: {lo} to {hi}");
    let jump = seen
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).abs())
        .fold(0.0, f64::max);
    assert!(jump < 0.3, "it is smooth: {jump}");
    assert!(seen.iter().any(|s| (s.0 - s.1).abs() > 0.5), "seeds differ");
    assert!(
        seen.iter().any(|s| (s.2[0] - s.2[1] / 2.0).abs() > 0.5),
        "axes differ"
    );
    p.update(0.0).unwrap();
    assert_eq!(p.number("w"), Some(seen[0].0), "the same every time");
}

#[test]
fn a_scene_is_driven_by_path() {
    let mut s = Scene::new();
    let a = s.add(mesh("A box", standard()));
    let glass = s.add(mesh(
        "Glass",
        Material::Physical(PhysicalMaterial::default()),
    ));
    let mut spot = Object3D::light(SpotLight::new(Color::WHITE, 1.0));
    spot.name = "Spot".into();
    let spot = s.add(spot);
    let unnamed = s.add(Object3D::group());
    let at = format!(
        "{}.position.y",
        crate::animation::three::SceneHost::uuid_of(unnamed)
    );
    for (path, v) in [
        ("A box.position", ParamValue::Vector([1.0, 2.0, 3.0])),
        ("A box.position.y", 9.0.into()),
        ("A box.scale", 2.0.into()),
        ("A box.visible", 0.0.into()),
        ("A box.material.color", ParamValue::Color([0.5, 0.25, 0.0])),
        ("A box.material.color.b", 1.0.into()),
        ("Glass.material.transmission", 0.75.into()),
        ("Glass.material.clearcoatRoughness", 0.5.into()),
        ("Spot.angle", 0.5.into()),
        ("Spot.color.r", 0.5.into()),
        (&at, 4.0.into()),
        ("scene.background", Color::new(0.25, 0.5, 0.75).into()),
        ("scene.fog.density", 0.125.into()),
        ("scene.environmentRotation.y", 1.5.into()),
    ] {
        s.set_param(path, v)
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        if !path.ends_with("scale") && !path.ends_with("visible") {
            assert_eq!(s.get_param(path), Ok(v), "{path} reads back");
        }
    }
    let o = s.arena.get(a).unwrap();
    assert_eq!(o.position, Vector3::new(1.0, 9.0, 3.0));
    assert_eq!(o.scale, Vector3::new(2.0, 2.0, 2.0));
    assert!(!o.visible);
    let ObjectKind::Mesh(m) = &s.arena.get(glass).unwrap().kind else {
        panic!()
    };
    let Material::Physical(m) = &*m.material else {
        panic!()
    };
    assert_eq!((m.transmission, m.clearcoat_roughness), (0.75, 0.5));
    assert!(matches!(&s.arena.get(spot).unwrap().kind,
        ObjectKind::Light(crate::lights::Light::Spot(l)) if l.angle == 0.5));

    for (path, v, says) in [
        ("Nobody.position", ParamValue::Number(1.0), "no object"),
        ("A box.nothing", 1.0.into(), "no property"),
        ("A box.material.transmission", 1.0.into(), "no property"),
        ("A box.intensity", 1.0.into(), "no property"),
        ("A box.position", 1.0.into(), "takes a vector"),
        ("A box.position.w", 1.0.into(), "component"),
        (
            "A box.material.roughness",
            [0.0; 3].into(),
            "takes a number",
        ),
        ("Spot.width", 1.0.into(), "no property"),
        ("position", 1.0.into(), "a dot and a property"),
        ("", 1.0.into(), "a dot and a property"),
    ] {
        let e = s.set_param(path, v).expect_err(path);
        assert!(e.contains(says), "{path}: {e}");
    }
}

#[test]
fn a_shaders_named_uniforms_are_driven() {
    let layout =
        UniformLayout::new([("glow", UniformKind::Float), ("tint", UniformKind::Vec4)]).unwrap();
    let shader = ShaderMaterial::new("").with_uniforms(layout);
    let mut s = Scene::new();
    s.add(mesh("Orb", Material::Shader(shader)));
    s.set_param("Orb.uniforms.glow", 2.5.into()).unwrap();
    s.set_param("Orb.uniforms.tint", Color::new(0.5, 0.25, 0.0).into())
        .unwrap();
    let id = *s.arena.get(s.root).unwrap().children.first().unwrap();
    let ObjectKind::Mesh(m) = &s.arena.get(id).unwrap().kind else {
        panic!()
    };
    let Material::Shader(sh) = &*m.material else {
        panic!()
    };
    assert_eq!(
        sh.data_slots()[..2],
        [[2.5, 0.0, 0.0, 0.0], [0.5, 0.25, 0.0, 1.0]]
    );
    assert!(s.set_param("Orb.uniforms.glow", [0.0; 3].into()).is_err());
    assert!(s.set_param("Orb.uniforms.none", 1.0.into()).is_err());
}

/// Angles read back from the quaternion are another set past a quarter
/// turn; driving one of them must turn all the way round regardless.
#[test]
fn one_angle_turns_all_the_way_round() {
    let mut s = Scene::new();
    let id = s.add(mesh("Wheel", standard()));
    s.set_param("Wheel.rotation", [0.4, 0.0, 0.2].into())
        .unwrap();
    let mut p = Params::new();
    p.set_expr("turn", "time").unwrap();
    let mut l = ParamLinks::new();
    l.link("turn", "Wheel.rotation.y");
    for i in 0..200 {
        let t = i as f32 * 0.07;
        p.update(t as f64).unwrap();
        l.apply(&p, &mut s).unwrap();
        let want = Quaternion::from_euler(Euler::new(0.4, t, 0.2));
        assert!(same(quaternion(&s, id), want), "at {t}");
    }
    // Something else turns it: that is what the link then starts from.
    s.set_param("Wheel.rotation", [1.0, 0.0, 0.0].into())
        .unwrap();
    p.update(0.5).unwrap();
    l.apply(&p, &mut s).unwrap();
    let want = Quaternion::from_euler(Euler::new(1.0, 0.5, 0.0));
    assert!(same(quaternion(&s, id), want));
}

#[test]
fn links_write_only_what_changed() {
    let mut s = Scene::new();
    let id = s.add(mesh("A", standard()));
    let material = |s: &Scene| match &s.arena.get(id).unwrap().kind {
        ObjectKind::Mesh(m) => m.material.clone(),
        _ => unreachable!(),
    };
    let mut p = Params::new();
    p.set("rough", 0.25).unwrap();
    p.set_expr("x", "time").unwrap();
    let mut l = ParamLinks::new();
    l.link("rough", "A.material.roughness")
        .link("x", "A.position.x");
    p.update(0.0).unwrap();
    assert_eq!(l.apply(&p, &mut s), Ok(2));
    let before = material(&s);
    p.update(1.0).unwrap();
    assert_eq!(l.apply(&p, &mut s), Ok(1));
    assert!(
        Arc::ptr_eq(&before, &material(&s)),
        "a still material is left alone"
    );
    l.reset();
    assert_eq!(l.apply(&p, &mut s), Ok(2));

    // One path, one parameter; and a failure does not stop the others.
    l.link("nobody", "A.position.x")
        .link("x", "B.position.x")
        .link("x", "A.position.z");
    assert_eq!(l.driver("A.position.x"), Some("nobody"));
    p.update(2.0).unwrap();
    assert!(l.apply(&p, &mut s).is_err());
    assert_eq!(l.errors().len(), 2);
    assert_eq!(l.errors()[0].param, "nobody -> A.position.x");
    assert_eq!(s.arena.get(id).unwrap().position.z, 2.0);
    // What was missing is written once it is there.
    let b = s.add(mesh("B", standard()));
    l.unlink("A.position.x");
    assert_eq!(l.apply(&p, &mut s), Ok(1));
    assert_eq!(s.arena.get(b).unwrap().position.x, 2.0);
}

#[test]
fn a_camera_is_driven_in_degrees() {
    let mut c = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    c.set_param("fov", 30.0.into()).unwrap();
    c.set_param("position.z", 12.0.into()).unwrap();
    c.set_param("focusDistance", 4.0.into()).unwrap();
    assert!((c.fov_degrees() - 30.0).abs() < 1e-4);
    assert_eq!((c.position.z, c.focus_distance), (12.0, 4.0));
    assert!(c.set_param("roll", 1.0.into()).is_err());
}

/// The keyframe drives a node tree's input, and only what follows it in the
/// tree is worked out again.
#[cfg(not(threers_lean))]
#[test]
fn a_node_modifiers_inputs_are_animated() {
    use crate::geometry_nodes::{GeometryNodesModifier, NodeTree, Value};
    let tree = NodeTree::from_json(
        r#"{"inputs": {"Size": 1.0},
            "nodes": [{"id": "g", "type": "MeshGrid", "inputs": {
              "Size X": {"group": "Size"}, "Size Y": 1,
              "Vertices X": {"group": "Count"}, "Vertices Y": 2}}],
            "output": {"node": "g"}}"#,
    )
    .unwrap();
    let mut m = GeometryNodesModifier::new(tree);
    m.set_input("Count", Value::Int(2));
    let mut p = Params::new();
    p.set_keys("n", Keys::new().key(0.0, 2.0).key(1.0, 6.0))
        .unwrap();
    p.set_expr("size", "n * 0.5").unwrap();
    let mut l = ParamLinks::new();
    l.link("n", "Count").link("size", "Size");
    for (t, n, half) in [(0.0, 2, 0.5), (0.4, 4, 0.9), (1.0, 6, 1.5)] {
        p.update(t).unwrap();
        l.apply(&p, &mut m).unwrap();
        assert!(
            matches!(m.tree.group_inputs["Count"], Value::Int(i) if i == n),
            "at {t}"
        );
        let g = m.evaluate().unwrap();
        let mesh = g.mesh.unwrap();
        assert_eq!(mesh.positions.len(), 2 * n as usize);
        let far = mesh.positions.iter().map(|p| p.x).fold(0.0, f32::max);
        assert!((far - half).abs() < 1e-5, "{far} at {t}");
    }
    assert!(m.set_param("Nope", 1.0.into()).is_err());
    m.set_param("Frame", 7.0.into()).unwrap();
    assert_eq!(m.frame, 7.0);
}

/// A dimension reaches a CAD part and the scene alike.
#[cfg(feature = "openscad")]
#[test]
fn a_scad_model_takes_the_parameters_over_its_own() {
    let mut p = Params::new();
    p.set("plate.w", 30.0).unwrap();
    p.set_expr("plate.h", "plate.w / 3").unwrap();
    p.set("tint", Color::WHITE).unwrap();
    p.update(0.0).unwrap();
    let solid = p
        .build_scad("plate_w = 1; plate_h = 1; cube([plate_w, plate_h, 2]);")
        .unwrap();
    let mut g = solid.to_geometry_exact();
    let b = g.compute_bounding_box();
    let size = b.max - b.min;
    assert_eq!([size.x, size.y, size.z], [30.0, 10.0, 2.0]);
}

#[test]
fn json_gives_back_the_same_set() {
    let mut p = Params::new();
    p.set("z", 0.1 + 0.2).unwrap();
    p.set("on", true).unwrap();
    p.set("tint", Color::new(0.1, 0.2, 0.3)).unwrap();
    p.set_range("z", 0.0, f64::INFINITY).unwrap();
    p.set_expr("a.b", "z > 0 && on ? \n 1 : 2").unwrap();
    p.set_keys(
        "k",
        Keys::new()
            .eased(0.0, [0.0, 1.0, 2.0], Ease::Bezier(0.1, -0.5, 0.9, 1.5))
            .eased(1.0, [1.0, 1.0, 1.0], Ease::Curve(Easing::ElasticInOut))
            .eased(2.0, [1.0, 0.0, 1.0], Ease::Hold)
            .eased(3.0, [1.0, 0.0, 1.0], Ease::Smooth)
            .after(Extrapolate::Offset),
    )
    .unwrap();
    p.set_keys(
        "r",
        Keys::new().key(0.5, Quaternion::from_axis_angle(Vector3::UP, 1.0)),
    )
    .unwrap();
    let text = p.to_json();
    let mut q = Params::from_json(&text).unwrap();
    assert_eq!(q.to_json(), text);
    assert_eq!(p.names().collect::<Vec<_>>(), q.names().collect::<Vec<_>>());
    assert_eq!(q.range("z"), Some((0.0, f64::INFINITY)));
    for t in [0.0, 0.3, 1.7, 9.4] {
        p.update(t).unwrap();
        q.update(t).unwrap();
        for n in p.names() {
            assert_eq!(p.get(n), q.get(n), "{n} at {t}");
        }
    }
    for bad in [
        "",
        "{}",
        r#"{"params": [{}]}"#,
        r#"{"params": [{"name": "a"}]}"#,
        r#"{"params": [{"name": "a", "value": "x"}]}"#,
        r#"{"params": [{"name": "a", "value": 1}, {"name": "a", "value": 2}]}"#,
        r#"{"params": [{"name": "a", "keys": []}]}"#,
        r#"{"params": [{"name": "a", "keys": [{"time": 0, "value": 1, "ease": "Soft"}]}]}"#,
        r#"{"params": [{"name": "a", "value": 1, "range": [1]}]}"#,
        r#"{"params": [{"name": "a", "value": {"vector": [1, 2]}}]}"#,
    ] {
        assert!(Params::from_json(bad).is_err(), "{bad}");
    }
}

/// Any text at all is an error or a value, never a panic.
#[test]
fn no_text_breaks_the_parser() {
    let bits = [
        "a", "1", ".", "(", ")", ",", "+", "-", "^", "?", ":", "x", "vec", "value_at", "&&", "<=",
        " ", "e", "1e", "é", "time", "%", "/", "!", "noise", "rand", "wiggle", "9e99", "euler",
    ];
    let mut seed = 1u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let mut parsed = 0;
    for _ in 0..60_000 {
        let n = 1 + next() % 9;
        let src: String = (0..n).map(|_| bits[next() % bits.len()]).collect();
        let mut p = Params::new();
        p.set("a", [1.0, -2.0, 1e300]).unwrap();
        if p.set_expr("out", &src).is_ok() {
            parsed += 1;
            let _ = p.update(1e18);
        }
    }
    assert!(parsed > 500, "only {parsed} were expressions");
}

#[test]
fn a_point_light_follows_too() {
    let mut s = Scene::new();
    let mut o = Object3D::light(PointLight::new(Color::WHITE, 1.0));
    o.name = "Lamp".into();
    s.add(o);
    s.set_param("Lamp.intensity", 40.0.into()).unwrap();
    s.set_param("Lamp.distance", 8.0.into()).unwrap();
    assert_eq!(s.get_param("Lamp.intensity"), Ok(40.0.into()));
    assert_eq!(s.get_param("Lamp.distance"), Ok(8.0.into()));
    assert!(s.set_param("Lamp.angle", 1.0.into()).is_err());
}

#[test]
fn an_expression_is_worked_out_without_being_a_parameter() {
    let mut p = Params::new();
    p.set("size", [1.0, 2.0, 3.0]).unwrap();
    p.set_expr("w", "size.y * 4").unwrap();
    // Before any update, and after one.
    assert_eq!(p.evaluate("w + size.x").unwrap().as_number(), Some(9.0));
    p.update(2.0).unwrap();
    assert_eq!(p.evaluate("w * time").unwrap().as_number(), Some(16.0));
    assert!(p.evaluate("nope").is_err());
    assert!(p.evaluate("1 / 0").is_err());
    assert_eq!(p.len(), 2);
}
