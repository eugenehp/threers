//! Each public fn against three.js r165 on the cases in `fixtures.txt`
//! (written by `web/scripts/gen-bounds-fixtures.mjs`): one line per case,
//! `Op|inputs|outputs`, numbers as JavaScript prints them and `null` for
//! three.js's null. Inputs are packed as the bindings' scratch slots
//! (`src/wasm/shim_bounds.rs`); outputs are the receiver after the call (when
//! the method changes it) and then the result.

use super::*;

const FIXTURES: &str = include_str!("fixtures.txt");

fn num(t: &str) -> Option<f64> {
    match t {
        "null" => None,
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        "NaN" => Some(f64::NAN),
        _ => Some(t.parse().unwrap_or_else(|_| panic!("bad number {t}"))),
    }
}

/// The packed inputs, read in order.
struct R(Vec<f64>, usize);
impl R {
    fn take<const N: usize>(&mut self) -> [f64; N] {
        let v = self.0[self.1..self.1 + N].try_into().unwrap();
        self.1 += N;
        v
    }
    fn n(&mut self) -> f64 {
        self.take::<1>()[0]
    }
    fn b(&mut self) -> bool {
        self.n() != 0.0
    }
    fn v2(&mut self) -> Vec2 {
        self.take()
    }
    fn v3(&mut self) -> Vec3 {
        self.take()
    }
    fn v4(&mut self) -> Vec4 {
        self.take()
    }
    fn m3(&mut self) -> Mat3 {
        self.take()
    }
    fn m4(&mut self) -> Mat4 {
        self.take()
    }
    /// A point list: its length, then the numbers.
    fn arr(&mut self) -> Vec<f64> {
        let len = self.n() as usize;
        let v = self.0[self.1..self.1 + len].to_vec();
        self.1 += len;
        v
    }
    fn box2(&mut self) -> Box2 {
        Box2 {
            min: self.v2(),
            max: self.v2(),
        }
    }
    fn box3(&mut self) -> Box3 {
        Box3 {
            min: self.v3(),
            max: self.v3(),
        }
    }
    fn sph(&mut self) -> Sphere {
        Sphere {
            center: self.v3(),
            radius: self.n(),
        }
    }
    fn pl(&mut self) -> Plane {
        Plane {
            normal: self.v3(),
            constant: self.n(),
        }
    }
    fn ray(&mut self) -> Ray {
        Ray {
            origin: self.v3(),
            direction: self.v3(),
        }
    }
    fn l3(&mut self) -> Line3 {
        Line3 {
            start: self.v3(),
            end: self.v3(),
        }
    }
    fn tri(&mut self) -> Triangle {
        Triangle {
            a: self.v3(),
            b: self.v3(),
            c: self.v3(),
        }
    }
    fn obb(&mut self) -> Obb {
        Obb {
            center: self.v3(),
            half_size: self.v3(),
            rotation: self.m3(),
        }
    }
    fn fr(&mut self) -> Frustum {
        let mut f = Frustum::default();
        for p in &mut f.planes {
            *p = self.pl();
        }
        f
    }
}

/// The outputs, flattened as the generator does.
#[derive(Default)]
struct O(Vec<Option<f64>>);
impl O {
    fn n(&mut self, v: &[f64]) {
        self.0.extend(v.iter().map(|&x| Some(x)));
    }
    fn b(&mut self, v: bool) {
        self.n(&[v as u8 as f64]);
    }
    fn opt(&mut self, v: Option<&[f64]>) {
        match v {
            Some(v) => self.n(v),
            None => self.0.push(None),
        }
    }
    fn box2(&mut self, b: &Box2) {
        self.n(&[b.min[0], b.min[1], b.max[0], b.max[1]]);
    }
    fn box3(&mut self, b: &Box3) {
        self.n(&b.min);
        self.n(&b.max);
    }
    fn sph(&mut self, s: &Sphere) {
        self.n(&s.center);
        self.n(&[s.radius]);
    }
    fn pl(&mut self, p: &Plane) {
        self.n(&p.normal);
        self.n(&[p.constant]);
    }
    fn ray(&mut self, r: &Ray) {
        self.n(&r.origin);
        self.n(&r.direction);
    }
    fn obb(&mut self, o: &Obb) {
        self.n(&o.center);
        self.n(&o.half_size);
        self.n(&o.rotation);
    }
}

fn close(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            (a.is_nan() && b.is_nan())
                || a == b
                || (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0)
        }
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// Runs `f` on every case of `op` and compares with three.js.
fn check(op: &str, f: impl Fn(&mut R, &mut O)) {
    let mut cases = 0;
    for line in FIXTURES.lines() {
        let mut parts = line.split('|');
        if parts.next() != Some(op) {
            continue;
        }
        let toks = |s: Option<&str>| -> Vec<Option<f64>> {
            s.unwrap().split_whitespace().map(num).collect()
        };
        let input: Vec<f64> = toks(parts.next()).into_iter().map(Option::unwrap).collect();
        let want = toks(parts.next());
        let mut got = O::default();
        f(&mut R(input.clone(), 0), &mut got);
        let ok = got.0.len() == want.len() && got.0.iter().zip(&want).all(|(&g, &w)| close(g, w));
        assert!(ok, "{op} on {input:?}:\n got {:?}\nwant {want:?}", got.0);
        cases += 1;
    }
    assert!(cases > 0, "no fixtures for {op}");
}

macro_rules! fixture_tests {
    ($($test:ident $op:literal |$r:ident, $o:ident| $body:block)*) => {$(
        #[test]
        fn $test() {
            check($op, |$r: &mut R, $o: &mut O| $body);
        }
    )*};
}

fixture_tests! {
    box2_set_from_points "Box2.setFromPoints" |r, o| { let mut b = Box2::EMPTY; b.set_from_points(&r.arr()); o.box2(&b) }
    box2_set_from_center_and_size "Box2.setFromCenterAndSize" |r, o| { let mut b = r.box2(); b.set_from_center_and_size(r.v2(), r.v2()); o.box2(&b) }
    box2_is_empty "Box2.isEmpty" |r, o| { o.b(r.box2().is_empty()) }
    box2_get_center "Box2.getCenter" |r, o| { o.n(&r.box2().get_center()) }
    box2_get_size "Box2.getSize" |r, o| { o.n(&r.box2().get_size()) }
    box2_expand_by_point "Box2.expandByPoint" |r, o| { let mut b = r.box2(); b.expand_by_point(r.v2()); o.box2(&b) }
    box2_expand_by_vector "Box2.expandByVector" |r, o| { let mut b = r.box2(); b.expand_by_vector(r.v2()); o.box2(&b) }
    box2_expand_by_scalar "Box2.expandByScalar" |r, o| { let mut b = r.box2(); b.expand_by_scalar(r.n()); o.box2(&b) }
    box2_contains_point "Box2.containsPoint" |r, o| { o.b(r.box2().contains_point(r.v2())) }
    box2_contains_box "Box2.containsBox" |r, o| { o.b(r.box2().contains_box(&r.box2())) }
    box2_get_parameter "Box2.getParameter" |r, o| { o.n(&r.box2().get_parameter(r.v2())) }
    box2_intersects_box "Box2.intersectsBox" |r, o| { o.b(r.box2().intersects_box(&r.box2())) }
    box2_clamp_point "Box2.clampPoint" |r, o| { o.n(&r.box2().clamp_point(r.v2())) }
    box2_distance_to_point "Box2.distanceToPoint" |r, o| { o.n(&[r.box2().distance_to_point(r.v2())]) }
    box2_intersect "Box2.intersect" |r, o| { let mut b = r.box2(); b.intersect(&r.box2()); o.box2(&b) }
    box2_union "Box2.union" |r, o| { let mut b = r.box2(); b.union(&r.box2()); o.box2(&b) }
    box2_translate "Box2.translate" |r, o| { let mut b = r.box2(); b.translate(r.v2()); o.box2(&b) }

    box3_set_from_array "Box3.setFromArray" |r, o| { let mut b = Box3::EMPTY; b.set_from_array(&r.arr()); o.box3(&b) }
    box3_set_from_center_and_size "Box3.setFromCenterAndSize" |r, o| { let mut b = r.box3(); b.set_from_center_and_size(r.v3(), r.v3()); o.box3(&b) }
    box3_is_empty "Box3.isEmpty" |r, o| { o.b(r.box3().is_empty()) }
    box3_get_center "Box3.getCenter" |r, o| { o.n(&r.box3().get_center()) }
    box3_get_size "Box3.getSize" |r, o| { o.n(&r.box3().get_size()) }
    box3_expand_by_point "Box3.expandByPoint" |r, o| { let mut b = r.box3(); b.expand_by_point(r.v3()); o.box3(&b) }
    box3_expand_by_vector "Box3.expandByVector" |r, o| { let mut b = r.box3(); b.expand_by_vector(r.v3()); o.box3(&b) }
    box3_expand_by_scalar "Box3.expandByScalar" |r, o| { let mut b = r.box3(); b.expand_by_scalar(r.n()); o.box3(&b) }
    box3_union_transformed "Box3.unionTransformed" |r, o| { let mut b = r.box3(); let x = r.box3(); b.union_transformed(&x, &r.m4()); o.box3(&b) }
    box3_contains_point "Box3.containsPoint" |r, o| { o.b(r.box3().contains_point(r.v3())) }
    box3_contains_box "Box3.containsBox" |r, o| { o.b(r.box3().contains_box(&r.box3())) }
    box3_get_parameter "Box3.getParameter" |r, o| { o.n(&r.box3().get_parameter(r.v3())) }
    box3_intersects_box "Box3.intersectsBox" |r, o| { o.b(r.box3().intersects_box(&r.box3())) }
    box3_intersects_sphere "Box3.intersectsSphere" |r, o| { o.b(r.box3().intersects_sphere(&r.sph())) }
    box3_intersects_plane "Box3.intersectsPlane" |r, o| { o.b(r.box3().intersects_plane(&r.pl())) }
    box3_intersects_triangle "Box3.intersectsTriangle" |r, o| { o.b(r.box3().intersects_triangle(&r.tri())) }
    box3_clamp_point "Box3.clampPoint" |r, o| { o.n(&r.box3().clamp_point(r.v3())) }
    box3_distance_to_point "Box3.distanceToPoint" |r, o| { o.n(&[r.box3().distance_to_point(r.v3())]) }
    box3_get_bounding_sphere "Box3.getBoundingSphere" |r, o| { o.sph(&r.box3().get_bounding_sphere()) }
    box3_intersect "Box3.intersect" |r, o| { let mut b = r.box3(); b.intersect(&r.box3()); o.box3(&b) }
    box3_union "Box3.union" |r, o| { let mut b = r.box3(); b.union(&r.box3()); o.box3(&b) }
    box3_apply_matrix4 "Box3.applyMatrix4" |r, o| { let mut b = r.box3(); b.apply_matrix4(&r.m4()); o.box3(&b) }
    box3_translate "Box3.translate" |r, o| { let mut b = r.box3(); b.translate(r.v3()); o.box3(&b) }

    sphere_set_from_points "Sphere.setFromPoints" |r, o| { let mut s = Sphere::EMPTY; let p = r.arr(); s.set_from_points(&p, None); o.sph(&s) }
    sphere_set_from_points_center "Sphere.setFromPoints+center" |r, o| { let mut s = Sphere::EMPTY; let p = r.arr(); s.set_from_points(&p, Some(r.v3())); o.sph(&s) }
    sphere_is_empty "Sphere.isEmpty" |r, o| { o.b(r.sph().is_empty()) }
    sphere_contains_point "Sphere.containsPoint" |r, o| { o.b(r.sph().contains_point(r.v3())) }
    sphere_distance_to_point "Sphere.distanceToPoint" |r, o| { o.n(&[r.sph().distance_to_point(r.v3())]) }
    sphere_intersects_sphere "Sphere.intersectsSphere" |r, o| { o.b(r.sph().intersects_sphere(&r.sph())) }
    sphere_intersects_box "Sphere.intersectsBox" |r, o| { o.b(r.sph().intersects_box(&r.box3())) }
    sphere_intersects_plane "Sphere.intersectsPlane" |r, o| { o.b(r.sph().intersects_plane(&r.pl())) }
    sphere_clamp_point "Sphere.clampPoint" |r, o| { o.n(&r.sph().clamp_point(r.v3())) }
    sphere_get_bounding_box "Sphere.getBoundingBox" |r, o| { o.box3(&r.sph().get_bounding_box()) }
    sphere_apply_matrix4 "Sphere.applyMatrix4" |r, o| { let mut s = r.sph(); s.apply_matrix4(&r.m4()); o.sph(&s) }
    sphere_translate "Sphere.translate" |r, o| { let mut s = r.sph(); s.translate(r.v3()); o.sph(&s) }
    sphere_expand_by_point "Sphere.expandByPoint" |r, o| { let mut s = r.sph(); s.expand_by_point(r.v3()); o.sph(&s) }
    sphere_union "Sphere.union" |r, o| { let mut s = r.sph(); s.union(&r.sph()); o.sph(&s) }
    sphere_equals "Sphere.equals" |r, o| { let s = r.sph(); o.b(s.equals(&s)); o.b(s.equals(&r.sph())) }

    ray_at "Ray.at" |r, o| { o.n(&r.ray().at(r.n())) }
    ray_look_at "Ray.lookAt" |r, o| { let mut x = r.ray(); x.look_at(r.v3()); o.ray(&x) }
    ray_recast "Ray.recast" |r, o| { let mut x = r.ray(); x.recast(r.n()); o.ray(&x) }
    ray_closest_point_to_point "Ray.closestPointToPoint" |r, o| { o.n(&r.ray().closest_point_to_point(r.v3())) }
    ray_distance_to_point "Ray.distanceToPoint" |r, o| { o.n(&[r.ray().distance_to_point(r.v3())]) }
    ray_distance_sq_to_point "Ray.distanceSqToPoint" |r, o| { o.n(&[r.ray().distance_sq_to_point(r.v3())]) }
    ray_distance_sq_to_segment "Ray.distanceSqToSegment" |r, o| {
        let d = r.ray().distance_sq_to_segment(r.v3(), r.v3());
        o.n(&d.point_on_ray); o.n(&d.point_on_segment); o.n(&[d.distance_sq])
    }
    ray_intersect_sphere "Ray.intersectSphere" |r, o| { o.opt(r.ray().intersect_sphere(&r.sph()).as_ref().map(|v| &v[..])) }
    ray_intersects_sphere "Ray.intersectsSphere" |r, o| { o.b(r.ray().intersects_sphere(&r.sph())) }
    ray_distance_to_plane "Ray.distanceToPlane" |r, o| { o.opt(r.ray().distance_to_plane(&r.pl()).as_ref().map(std::slice::from_ref)) }
    ray_intersect_plane "Ray.intersectPlane" |r, o| { o.opt(r.ray().intersect_plane(&r.pl()).as_ref().map(|v| &v[..])) }
    ray_intersects_plane "Ray.intersectsPlane" |r, o| { o.b(r.ray().intersects_plane(&r.pl())) }
    ray_intersect_box "Ray.intersectBox" |r, o| { o.opt(r.ray().intersect_box(&r.box3()).as_ref().map(|v| &v[..])) }
    ray_intersects_box "Ray.intersectsBox" |r, o| { o.b(r.ray().intersects_box(&r.box3())) }
    ray_intersect_triangle "Ray.intersectTriangle" |r, o| {
        let x = r.ray();
        let p = x.intersect_triangle(r.v3(), r.v3(), r.v3(), r.b());
        o.opt(p.as_ref().map(|v| &v[..]))
    }
    ray_apply_matrix4 "Ray.applyMatrix4" |r, o| { let mut x = r.ray(); x.apply_matrix4(&r.m4()); o.ray(&x) }

    plane_set_from_normal_and_coplanar_point "Plane.setFromNormalAndCoplanarPoint" |r, o| { let mut p = r.pl(); p.set_from_normal_and_coplanar_point(r.v3(), r.v3()); o.pl(&p) }
    plane_set_from_coplanar_points "Plane.setFromCoplanarPoints" |r, o| { let mut p = r.pl(); p.set_from_coplanar_points(r.v3(), r.v3(), r.v3()); o.pl(&p) }
    plane_normalize "Plane.normalize" |r, o| { let mut p = r.pl(); p.normalize(); o.pl(&p) }
    plane_negate "Plane.negate" |r, o| { let mut p = r.pl(); p.negate(); o.pl(&p) }
    plane_distance_to_point "Plane.distanceToPoint" |r, o| { o.n(&[r.pl().distance_to_point(r.v3())]) }
    plane_distance_to_sphere "Plane.distanceToSphere" |r, o| { o.n(&[r.pl().distance_to_sphere(&r.sph())]) }
    plane_project_point "Plane.projectPoint" |r, o| { o.n(&r.pl().project_point(r.v3())) }
    plane_intersect_line "Plane.intersectLine" |r, o| { o.opt(r.pl().intersect_line(&r.l3()).as_ref().map(|v| &v[..])) }
    plane_intersects_line "Plane.intersectsLine" |r, o| { o.b(r.pl().intersects_line(&r.l3())) }
    plane_intersects_box "Plane.intersectsBox" |r, o| { o.b(r.pl().intersects_box(&r.box3())) }
    plane_intersects_sphere "Plane.intersectsSphere" |r, o| { o.b(r.pl().intersects_sphere(&r.sph())) }
    plane_coplanar_point "Plane.coplanarPoint" |r, o| { o.n(&r.pl().coplanar_point()) }
    plane_apply_matrix4 "Plane.applyMatrix4" |r, o| { let mut p = r.pl(); p.apply_matrix4(&r.m4(), None); o.pl(&p) }
    plane_apply_matrix4_normal_matrix "Plane.applyMatrix4+normalMatrix" |r, o| { let mut p = r.pl(); let m = r.m4(); p.apply_matrix4(&m, Some(&r.m3())); o.pl(&p) }
    plane_translate "Plane.translate" |r, o| { let mut p = r.pl(); p.translate(r.v3()); o.pl(&p) }
    plane_equals "Plane.equals" |r, o| { let p = r.pl(); o.b(p.equals(&p)); o.b(p.equals(&r.pl())) }

    triangle_normal_of "Triangle.getNormal" |r, o| { let t = r.tri(); o.n(&Triangle::normal_of(t.a, t.b, t.c)) }
    triangle_get_normal "Triangle.getNormal" |r, o| { o.n(&r.tri().get_normal()) }
    triangle_barycoord_of "Triangle.getBarycoord" |r, o| { let t = r.tri(); let w = Triangle::barycoord_of(r.v3(), t.a, t.b, t.c); o.n(&w.unwrap_or([0.0; 3])); o.b(w.is_some()) }
    triangle_get_barycoord "Triangle.getBarycoord" |r, o| { let w = r.tri().get_barycoord(r.v3()); o.n(&w.unwrap_or([0.0; 3])); o.b(w.is_some()) }
    triangle_contains_point_of "Triangle.containsPoint" |r, o| { let t = r.tri(); o.b(Triangle::contains_point_of(r.v3(), t.a, t.b, t.c)) }
    triangle_contains_point "Triangle.containsPoint" |r, o| { o.b(r.tri().contains_point(r.v3())) }
    triangle_interpolation_of "Triangle.getInterpolation" |r, o| {
        let t = r.tri();
        let v = Triangle::interpolation_of(r.v3(), t.a, t.b, t.c, r.v4(), r.v4(), r.v4());
        o.n(&v.unwrap_or([0.0; 4])); o.b(v.is_some())
    }
    triangle_is_front_facing_of "Triangle.isFrontFacing" |r, o| { let t = r.tri(); o.b(Triangle::is_front_facing_of(t.a, t.b, t.c, r.v3())) }
    triangle_is_front_facing "Triangle.isFrontFacing" |r, o| { o.b(r.tri().is_front_facing(r.v3())) }
    triangle_get_area "Triangle.getArea" |r, o| { o.n(&[r.tri().get_area()]) }
    triangle_get_midpoint "Triangle.getMidpoint" |r, o| { o.n(&r.tri().get_midpoint()) }
    triangle_get_plane "Triangle.getPlane" |r, o| { o.pl(&r.tri().get_plane()) }
    triangle_intersects_box "Triangle.intersectsBox" |r, o| { o.b(r.tri().intersects_box(&r.box3())) }
    triangle_closest_point_to_point "Triangle.closestPointToPoint" |r, o| { o.n(&r.tri().closest_point_to_point(r.v3())) }

    frustum_set_from_projection_matrix "Frustum.setFromProjectionMatrix" |r, o| {
        let mut f = Frustum::default();
        let ok = f.set_from_projection_matrix(&r.m4(), r.n());
        f.planes.iter().for_each(|p| o.pl(p)); o.b(ok)
    }
    frustum_intersects_sphere "Frustum.intersectsSphere" |r, o| { o.b(r.fr().intersects_sphere(&r.sph())) }
    frustum_intersects_sphere_transformed "Frustum.intersectsSphereTransformed" |r, o| { let (f, s) = (r.fr(), r.sph()); o.b(f.intersects_sphere_transformed(&s, &r.m4())) }
    frustum_intersects_sprite "Frustum.intersectsSprite" |r, o| { o.b(r.fr().intersects_sprite(&r.m4())) }
    frustum_intersects_box "Frustum.intersectsBox" |r, o| { o.b(r.fr().intersects_box(&r.box3())) }
    frustum_contains_point "Frustum.containsPoint" |r, o| { o.b(r.fr().contains_point(r.v3())) }

    spherical_make_safe "Spherical.makeSafe" |r, o| { let mut s = Spherical { radius: r.n(), phi: r.n(), theta: r.n() }; s.make_safe(); o.n(&[s.radius, s.phi, s.theta]) }
    spherical_set_from_cartesian_coords "Spherical.setFromCartesianCoords" |r, o| { let mut s = Spherical::default(); s.set_from_cartesian_coords(r.n(), r.n(), r.n()); o.n(&[s.radius, s.phi, s.theta]) }
    cylindrical_set_from_cartesian_coords "Cylindrical.setFromCartesianCoords" |r, o| { let mut c = Cylindrical::default(); c.set_from_cartesian_coords(r.n(), r.n(), r.n()); o.n(&[c.radius, c.theta, c.y]) }

    line3_get_center "Line3.getCenter" |r, o| { o.n(&r.l3().get_center()) }
    line3_delta "Line3.delta" |r, o| { o.n(&r.l3().delta()) }
    line3_distance_sq "Line3.distanceSq" |r, o| { o.n(&[r.l3().distance_sq()]) }
    line3_distance "Line3.distance" |r, o| { o.n(&[r.l3().distance()]) }
    line3_at "Line3.at" |r, o| { o.n(&r.l3().at(r.n())) }
    line3_closest_point_to_point_parameter "Line3.closestPointToPointParameter" |r, o| { let (l, p) = (r.l3(), r.v3()); o.n(&[l.closest_point_to_point_parameter(p, r.b())]) }
    line3_closest_point_to_point "Line3.closestPointToPoint" |r, o| { let (l, p) = (r.l3(), r.v3()); o.n(&l.closest_point_to_point(p, r.b())) }
    line3_apply_matrix4 "Line3.applyMatrix4" |r, o| { let mut l = r.l3(); l.apply_matrix4(&r.m4()); o.n(&l.start); o.n(&l.end) }

    obb_get_size "OBB.getSize" |r, o| { o.n(&r.obb().get_size()) }
    obb_clamp_point "OBB.clampPoint" |r, o| { o.n(&r.obb().clamp_point(r.v3())) }
    obb_contains_point "OBB.containsPoint" |r, o| { o.b(r.obb().contains_point(r.v3())) }
    obb_intersects_box3 "OBB.intersectsBox3" |r, o| { o.b(r.obb().intersects_box3(&r.box3())) }
    obb_intersects_sphere "OBB.intersectsSphere" |r, o| { o.b(r.obb().intersects_sphere(&r.sph())) }
    obb_intersects_obb "OBB.intersectsOBB" |r, o| { let (a, b) = (r.obb(), r.obb()); o.b(a.intersects_obb(&b, r.n())) }
    obb_intersects_plane "OBB.intersectsPlane" |r, o| { o.b(r.obb().intersects_plane(&r.pl())) }
    obb_intersect_ray "OBB.intersectRay" |r, o| { o.opt(r.obb().intersect_ray(&r.ray()).as_ref().map(|v| &v[..])) }
    obb_intersects_ray "OBB.intersectsRay" |r, o| { o.b(r.obb().intersects_ray(&r.ray())) }
    obb_from_box3 "OBB.fromBox3" |r, o| { o.obb(&Obb::from_box3(&r.box3())) }
    obb_equals "OBB.equals" |r, o| { let a = r.obb(); o.b(a.equals(&a)); o.b(a.equals(&r.obb())) }
    obb_apply_matrix4 "OBB.applyMatrix4" |r, o| { let mut a = r.obb(); a.apply_matrix4(&r.m4()); o.obb(&a) }

    capsule_get_center "Capsule.getCenter" |r, o| { let c = Capsule { start: r.v3(), end: r.v3(), radius: r.n() }; o.n(&c.get_center()) }
    capsule_translate "Capsule.translate" |r, o| { let mut c = Capsule { start: r.v3(), end: r.v3(), radius: r.n() }; c.translate(r.v3()); o.n(&c.start); o.n(&c.end) }
}
