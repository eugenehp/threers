//! Bindings for `crate::three_shim::bounds`: Box2, Box3, Sphere, Ray, Plane,
//! Triangle, Frustum, Spherical, Cylindrical, Line3, OBB and Capsule.
//!
//! Slots in `super::shim_abi::scratch()`: a kernel reads its receiver from
//! slot 0 and its arguments packed after it in three.js's argument order, each
//! at its natural width — Vector2 2, Vector3 3, Box2 4 and Box3 6 (`min`,
//! `max`), Sphere 4 (`center`, `radius`), Plane 4 (`normal`, `constant`), Ray
//! 6 (`origin`, `direction`), Line3 6, Triangle 9 (`a`, `b`, `c`), Matrix3 9
//! and Matrix4 16 (`elements`), OBB 15 (`center`, `halfSize`, `rotation`),
//! Frustum 24 (six planes), a number 1. A method that changes its receiver
//! writes it back at slot 0; a result value goes to slot [`OUT`]. Kernels
//! whose three.js method can return `null` return whether there is a result.
//! Exceptions are noted on the kernel.

use super::shim_abi::{scratch, SCRATCH_LEN};
use crate::three_shim::bounds::*;
use crate::three_shim::math::{Mat3, Mat4, Vec2, Vec3, Vec4};
use wasm_bindgen::prelude::*;

/// Slot of a kernel's result.
pub const OUT: usize = 128;

/// Reads the packed inputs in order and writes results.
struct Slots {
    s: &'static mut [f64; SCRATCH_LEN],
    i: usize,
}

impl Slots {
    fn new() -> Self {
        Slots { s: scratch(), i: 0 }
    }
    fn take<const N: usize>(&mut self) -> [f64; N] {
        let v: [f64; N] = self.s[self.i..self.i + N].try_into().unwrap();
        self.i += N;
        v
    }
    fn n(&mut self) -> f64 {
        self.take::<1>()[0]
    }
    fn v2(&mut self) -> Vec2 {
        self.take()
    }
    fn v3(&mut self) -> Vec3 {
        self.take()
    }
    fn m3(&mut self) -> Mat3 {
        self.take()
    }
    fn m4(&mut self) -> Mat4 {
        self.take()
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
    fn sphere(&mut self) -> Sphere {
        Sphere {
            center: self.v3(),
            radius: self.n(),
        }
    }
    fn plane(&mut self) -> Plane {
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
    fn line(&mut self) -> Line3 {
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
    fn frustum(&mut self) -> Frustum {
        let mut f = Frustum::default();
        for p in &mut f.planes {
            *p = self.plane();
        }
        f
    }
    fn put(&mut self, at: usize, v: &[f64]) {
        self.s[at..at + v.len()].copy_from_slice(v);
    }
    fn put_box2(&mut self, at: usize, b: &Box2) {
        self.put(at, &[b.min[0], b.min[1], b.max[0], b.max[1]]);
    }
    fn put_box3(&mut self, at: usize, b: &Box3) {
        self.put(at, &b.min);
        self.put(at + 3, &b.max);
    }
    fn put_sphere(&mut self, at: usize, s: &Sphere) {
        self.put(at, &s.center);
        self.s[at + 3] = s.radius;
    }
    fn put_plane(&mut self, at: usize, p: &Plane) {
        self.put(at, &p.normal);
        self.s[at + 3] = p.constant;
    }
    fn put_obb(&mut self, at: usize, o: &Obb) {
        self.put(at, &o.center);
        self.put(at + 3, &o.half_size);
        self.put(at + 6, &o.rotation);
    }
    /// An optional point at [`OUT`].
    fn put_hit(&mut self, p: Option<Vec3>) -> bool {
        p.map(|p| self.put(OUT, &p)).is_some()
    }
}

/// `#[wasm_bindgen]` kernels over [`Slots`]: `"jsName" fn rust_name(slots) -> ret { … }`.
macro_rules! kernels {
    ($($(#[$doc:meta])* $js:literal fn $name:ident($r:ident) $(-> $ret:ty)? $body:block)*) => {$(
        $(#[$doc])*
        #[wasm_bindgen(js_name = $js)]
        // `$body` is a block inside the function's own: `-> bool { expr }`
        // reads as `{ { expr } }` to the lint, which is how the kernels are
        // written, not a mistake in one of them.
        #[allow(unused_braces)]
        pub fn $name() $(-> $ret)? {
            #[allow(unused_mut)]
            let mut $r = Slots::new();
            $body
        }
    )*};
}

// ---- Box2 ----

/// `Box2.setFromPoints` over `[x0, y0, x1, …]`: the box at slot 0.
#[wasm_bindgen(js_name = shimBox2SetFromPoints)]
pub fn box2_set_from_points(xy: &[f64]) {
    let mut b = Box2::EMPTY;
    b.set_from_points(xy);
    Slots::new().put_box2(0, &b);
}

kernels! {
    "shimBox2SetFromCenterAndSize" fn box2_set_from_center_and_size(r) { let (c, s) = (r.v2(), r.v2()); let mut b = Box2::EMPTY; b.set_from_center_and_size(c, s); r.put_box2(0, &b) }
    "shimBox2IsEmpty" fn box2_is_empty(r) -> bool { r.box2().is_empty() }
    "shimBox2GetCenter" fn box2_get_center(r) { let v = r.box2().get_center(); r.put(OUT, &v) }
    "shimBox2GetSize" fn box2_get_size(r) { let v = r.box2().get_size(); r.put(OUT, &v) }
    "shimBox2ExpandByPoint" fn box2_expand_by_point(r) { let mut b = r.box2(); b.expand_by_point(r.v2()); r.put_box2(0, &b) }
    "shimBox2ExpandByVector" fn box2_expand_by_vector(r) { let mut b = r.box2(); b.expand_by_vector(r.v2()); r.put_box2(0, &b) }
    "shimBox2ExpandByScalar" fn box2_expand_by_scalar(r) { let mut b = r.box2(); b.expand_by_scalar(r.n()); r.put_box2(0, &b) }
    "shimBox2ContainsPoint" fn box2_contains_point(r) -> bool { r.box2().contains_point(r.v2()) }
    "shimBox2ContainsBox" fn box2_contains_box(r) -> bool { r.box2().contains_box(&r.box2()) }
    "shimBox2GetParameter" fn box2_get_parameter(r) { let v = r.box2().get_parameter(r.v2()); r.put(OUT, &v) }
    "shimBox2IntersectsBox" fn box2_intersects_box(r) -> bool { r.box2().intersects_box(&r.box2()) }
    "shimBox2ClampPoint" fn box2_clamp_point(r) { let v = r.box2().clamp_point(r.v2()); r.put(OUT, &v) }
    "shimBox2DistanceToPoint" fn box2_distance_to_point(r) -> f64 { r.box2().distance_to_point(r.v2()) }
    "shimBox2Intersect" fn box2_intersect(r) { let mut b = r.box2(); b.intersect(&r.box2()); r.put_box2(0, &b) }
    "shimBox2Union" fn box2_union(r) { let mut b = r.box2(); b.union(&r.box2()); r.put_box2(0, &b) }
    "shimBox2Translate" fn box2_translate(r) { let mut b = r.box2(); b.translate(r.v2()); r.put_box2(0, &b) }
}

// ---- Box3 ----

/// `Box3.setFromArray` (and `setFromPoints` / `setFromBufferAttribute`, the
/// points gathered by the glue) over `[x0, y0, z0, x1, …]`: the box at slot 0.
#[wasm_bindgen(js_name = shimBox3SetFromArray)]
pub fn box3_set_from_array(xyz: &[f64]) {
    let mut b = Box3::EMPTY;
    b.set_from_array(xyz);
    Slots::new().put_box3(0, &b);
}

kernels! {
    "shimBox3SetFromCenterAndSize" fn box3_set_from_center_and_size(r) { let (c, s) = (r.v3(), r.v3()); let mut b = Box3::EMPTY; b.set_from_center_and_size(c, s); r.put_box3(0, &b) }
    "shimBox3IsEmpty" fn box3_is_empty(r) -> bool { r.box3().is_empty() }
    "shimBox3GetCenter" fn box3_get_center(r) { let v = r.box3().get_center(); r.put(OUT, &v) }
    "shimBox3GetSize" fn box3_get_size(r) { let v = r.box3().get_size(); r.put(OUT, &v) }
    "shimBox3ExpandByPoint" fn box3_expand_by_point(r) { let mut b = r.box3(); b.expand_by_point(r.v3()); r.put_box3(0, &b) }
    "shimBox3ExpandByVector" fn box3_expand_by_vector(r) { let mut b = r.box3(); b.expand_by_vector(r.v3()); r.put_box3(0, &b) }
    "shimBox3ExpandByScalar" fn box3_expand_by_scalar(r) { let mut b = r.box3(); b.expand_by_scalar(r.n()); r.put_box3(0, &b) }
    /// `expandByObject`'s step: receiver, the object's box, its `matrixWorld`.
    "shimBox3UnionTransformed" fn box3_union_transformed(r) { let mut b = r.box3(); let o = r.box3(); b.union_transformed(&o, &r.m4()); r.put_box3(0, &b) }
    "shimBox3ContainsPoint" fn box3_contains_point(r) -> bool { r.box3().contains_point(r.v3()) }
    "shimBox3ContainsBox" fn box3_contains_box(r) -> bool { r.box3().contains_box(&r.box3()) }
    "shimBox3GetParameter" fn box3_get_parameter(r) { let v = r.box3().get_parameter(r.v3()); r.put(OUT, &v) }
    "shimBox3IntersectsBox" fn box3_intersects_box(r) -> bool { r.box3().intersects_box(&r.box3()) }
    "shimBox3IntersectsSphere" fn box3_intersects_sphere(r) -> bool { r.box3().intersects_sphere(&r.sphere()) }
    "shimBox3IntersectsPlane" fn box3_intersects_plane(r) -> bool { r.box3().intersects_plane(&r.plane()) }
    "shimBox3IntersectsTriangle" fn box3_intersects_triangle(r) -> bool { r.box3().intersects_triangle(&r.tri()) }
    "shimBox3ClampPoint" fn box3_clamp_point(r) { let v = r.box3().clamp_point(r.v3()); r.put(OUT, &v) }
    "shimBox3DistanceToPoint" fn box3_distance_to_point(r) -> f64 { r.box3().distance_to_point(r.v3()) }
    "shimBox3GetBoundingSphere" fn box3_get_bounding_sphere(r) { let s = r.box3().get_bounding_sphere(); r.put_sphere(OUT, &s) }
    "shimBox3Intersect" fn box3_intersect(r) { let mut b = r.box3(); b.intersect(&r.box3()); r.put_box3(0, &b) }
    "shimBox3Union" fn box3_union(r) { let mut b = r.box3(); b.union(&r.box3()); r.put_box3(0, &b) }
    "shimBox3ApplyMatrix4" fn box3_apply_matrix4(r) { let mut b = r.box3(); b.apply_matrix4(&r.m4()); r.put_box3(0, &b) }
    "shimBox3Translate" fn box3_translate(r) { let mut b = r.box3(); b.translate(r.v3()); r.put_box3(0, &b) }
}

// ---- Sphere ----

/// `Sphere.setFromPoints(points, optionalCenter)` over `[x0, y0, z0, x1, …]`;
/// the optional center at slot 0 when `has_center`. The sphere at slot 0.
#[wasm_bindgen(js_name = shimSphereSetFromPoints)]
pub fn sphere_set_from_points(xyz: &[f64], has_center: bool) {
    let mut r = Slots::new();
    let center = has_center.then(|| r.v3());
    let mut s = Sphere::EMPTY;
    s.set_from_points(xyz, center);
    r.put_sphere(0, &s);
}

kernels! {
    "shimSphereIsEmpty" fn sphere_is_empty(r) -> bool { r.sphere().is_empty() }
    "shimSphereContainsPoint" fn sphere_contains_point(r) -> bool { r.sphere().contains_point(r.v3()) }
    "shimSphereDistanceToPoint" fn sphere_distance_to_point(r) -> f64 { r.sphere().distance_to_point(r.v3()) }
    "shimSphereIntersectsSphere" fn sphere_intersects_sphere(r) -> bool { r.sphere().intersects_sphere(&r.sphere()) }
    "shimSphereIntersectsPlane" fn sphere_intersects_plane(r) -> bool { r.sphere().intersects_plane(&r.plane()) }
    "shimSphereClampPoint" fn sphere_clamp_point(r) { let v = r.sphere().clamp_point(r.v3()); r.put(OUT, &v) }
    "shimSphereGetBoundingBox" fn sphere_get_bounding_box(r) { let b = r.sphere().get_bounding_box(); r.put_box3(OUT, &b) }
    "shimSphereApplyMatrix4" fn sphere_apply_matrix4(r) { let mut s = r.sphere(); s.apply_matrix4(&r.m4()); r.put_sphere(0, &s) }
    "shimSphereTranslate" fn sphere_translate(r) { let mut s = r.sphere(); s.translate(r.v3()); r.put_sphere(0, &s) }
    "shimSphereExpandByPoint" fn sphere_expand_by_point(r) { let mut s = r.sphere(); s.expand_by_point(r.v3()); r.put_sphere(0, &s) }
    "shimSphereUnion" fn sphere_union(r) { let mut s = r.sphere(); s.union(&r.sphere()); r.put_sphere(0, &s) }
    "shimSphereEquals" fn sphere_equals(r) -> bool { r.sphere().equals(&r.sphere()) }
}

// ---- Ray ----

kernels! {
    /// Receiver, then `t`.
    "shimRayAt" fn ray_at(r) { let v = r.ray().at(r.n()); r.put(OUT, &v) }
    "shimRayLookAt" fn ray_look_at(r) { let mut ray = r.ray(); ray.look_at(r.v3()); r.put(3, &ray.direction) }
    "shimRayRecast" fn ray_recast(r) { let mut ray = r.ray(); ray.recast(r.n()); r.put(0, &ray.origin) }
    "shimRayClosestPointToPoint" fn ray_closest_point_to_point(r) { let v = r.ray().closest_point_to_point(r.v3()); r.put(OUT, &v) }
    "shimRayDistanceToPoint" fn ray_distance_to_point(r) -> f64 { r.ray().distance_to_point(r.v3()) }
    "shimRayDistanceSqToPoint" fn ray_distance_sq_to_point(r) -> f64 { r.ray().distance_sq_to_point(r.v3()) }
    /// Receiver, `v0`, `v1`: the squared distance, the point on the ray at
    /// `OUT`, the point on the segment at `OUT + 3`.
    "shimRayDistanceSqToSegment" fn ray_distance_sq_to_segment(r) -> f64 {
        let d = r.ray().distance_sq_to_segment(r.v3(), r.v3());
        r.put(OUT, &d.point_on_ray);
        r.put(OUT + 3, &d.point_on_segment);
        d.distance_sq
    }
    "shimRayIntersectSphere" fn ray_intersect_sphere(r) -> bool { let p = r.ray().intersect_sphere(&r.sphere()); r.put_hit(p) }
    "shimRayIntersectsSphere" fn ray_intersects_sphere(r) -> bool { r.ray().intersects_sphere(&r.sphere()) }
    /// `undefined` for three.js's `null`.
    "shimRayDistanceToPlane" fn ray_distance_to_plane(r) -> Option<f64> { r.ray().distance_to_plane(&r.plane()) }
    "shimRayIntersectPlane" fn ray_intersect_plane(r) -> bool { let p = r.ray().intersect_plane(&r.plane()); r.put_hit(p) }
    "shimRayIntersectsPlane" fn ray_intersects_plane(r) -> bool { r.ray().intersects_plane(&r.plane()) }
    "shimRayIntersectBox" fn ray_intersect_box(r) -> bool { let p = r.ray().intersect_box(&r.box3()); r.put_hit(p) }
    "shimRayIntersectsBox" fn ray_intersects_box(r) -> bool { r.ray().intersects_box(&r.box3()) }
    /// Receiver, `a`, `b`, `c`, `backfaceCulling` (non-zero for true).
    "shimRayIntersectTriangle" fn ray_intersect_triangle(r) -> bool {
        let ray = r.ray();
        let (a, b, c, cull) = (r.v3(), r.v3(), r.v3(), r.n() != 0.0);
        let p = ray.intersect_triangle(a, b, c, cull);
        r.put_hit(p)
    }
    "shimRayApplyMatrix4" fn ray_apply_matrix4(r) { let mut ray = r.ray(); ray.apply_matrix4(&r.m4()); r.put(0, &ray.origin); r.put(3, &ray.direction) }
}

// ---- Plane ----

kernels! {
    /// `normal`, `point` (no receiver): the plane at slot 0.
    "shimPlaneSetFromNormalAndCoplanarPoint" fn plane_set_from_normal_and_coplanar_point(r) { let mut p = Plane::default(); p.set_from_normal_and_coplanar_point(r.v3(), r.v3()); r.put_plane(0, &p) }
    /// `a`, `b`, `c` (no receiver): the plane at slot 0.
    "shimPlaneSetFromCoplanarPoints" fn plane_set_from_coplanar_points(r) { let mut p = Plane::default(); p.set_from_coplanar_points(r.v3(), r.v3(), r.v3()); r.put_plane(0, &p) }
    "shimPlaneNormalize" fn plane_normalize(r) { let mut p = r.plane(); p.normalize(); r.put_plane(0, &p) }
    "shimPlaneNegate" fn plane_negate(r) { let mut p = r.plane(); p.negate(); r.put_plane(0, &p) }
    "shimPlaneDistanceToPoint" fn plane_distance_to_point(r) -> f64 { r.plane().distance_to_point(r.v3()) }
    "shimPlaneDistanceToSphere" fn plane_distance_to_sphere(r) -> f64 { r.plane().distance_to_sphere(&r.sphere()) }
    "shimPlaneProjectPoint" fn plane_project_point(r) { let v = r.plane().project_point(r.v3()); r.put(OUT, &v) }
    "shimPlaneIntersectLine" fn plane_intersect_line(r) -> bool { let p = r.plane().intersect_line(&r.line()); r.put_hit(p) }
    "shimPlaneIntersectsLine" fn plane_intersects_line(r) -> bool { r.plane().intersects_line(&r.line()) }
    "shimPlaneCoplanarPoint" fn plane_coplanar_point(r) { let v = r.plane().coplanar_point(); r.put(OUT, &v) }
    /// Receiver, the matrix, then a flag (non-zero when an
    /// `optionalNormalMatrix` follows) and that Matrix3.
    "shimPlaneApplyMatrix4" fn plane_apply_matrix4(r) {
        let (mut p, m) = (r.plane(), r.m4());
        let nm = (r.n() != 0.0).then(|| r.m3());
        p.apply_matrix4(&m, nm.as_ref());
        r.put_plane(0, &p)
    }
    "shimPlaneTranslate" fn plane_translate(r) { let mut p = r.plane(); p.translate(r.v3()); r.put_plane(0, &p) }
    "shimPlaneEquals" fn plane_equals(r) -> bool { r.plane().equals(&r.plane()) }
}

// ---- Triangle ----

kernels! {
    "shimTriangleGetNormal" fn triangle_get_normal(r) { let v = r.tri().get_normal(); r.put(OUT, &v) }
    /// Receiver, `point`: the coordinates at `OUT` (zero for a degenerate triangle).
    "shimTriangleGetBarycoord" fn triangle_get_barycoord(r) -> bool {
        let w = r.tri().get_barycoord(r.v3());
        r.put(OUT, &w.unwrap_or([0.0; 3]));
        w.is_some()
    }
    "shimTriangleContainsPoint" fn triangle_contains_point(r) -> bool { r.tri().contains_point(r.v3()) }
    /// Receiver, `point`, then `v1`, `v2`, `v3` at 4 slots each (zero-padded):
    /// the interpolated value at `OUT` (4 slots).
    "shimTriangleGetInterpolation" fn triangle_get_interpolation(r) -> bool {
        let (t, p) = (r.tri(), r.v3());
        let (v1, v2, v3): (Vec4, Vec4, Vec4) = (r.take(), r.take(), r.take());
        let v = Triangle::interpolation_of(p, t.a, t.b, t.c, v1, v2, v3);
        r.put(OUT, &v.unwrap_or([0.0; 4]));
        v.is_some()
    }
    "shimTriangleIsFrontFacing" fn triangle_is_front_facing(r) -> bool { r.tri().is_front_facing(r.v3()) }
    "shimTriangleGetArea" fn triangle_get_area(r) -> f64 { r.tri().get_area() }
    "shimTriangleGetMidpoint" fn triangle_get_midpoint(r) { let v = r.tri().get_midpoint(); r.put(OUT, &v) }
    "shimTriangleClosestPointToPoint" fn triangle_closest_point_to_point(r) { let v = r.tri().closest_point_to_point(r.v3()); r.put(OUT, &v) }
}

// ---- Frustum ----

kernels! {
    /// The projection matrix at slot 0 (no receiver) and the coordinate
    /// system as an argument: the six planes at `OUT`; false (three.js
    /// throws) for an unknown coordinate system.
    "shimFrustumSetFromProjectionMatrix" fn frustum_set_from_projection_matrix(r) -> bool {
        let m = r.m4();
        let sys = r.n();
        let mut f = Frustum::default();
        let ok = f.set_from_projection_matrix(&m, sys);
        for (i, p) in f.planes.iter().enumerate() {
            r.put_plane(OUT + 4 * i, p);
        }
        ok
    }
    "shimFrustumIntersectsSphere" fn frustum_intersects_sphere(r) -> bool { r.frustum().intersects_sphere(&r.sphere()) }
    /// `intersectsObject`: receiver, the bounding sphere, `matrixWorld`.
    "shimFrustumIntersectsSphereTransformed" fn frustum_intersects_sphere_transformed(r) -> bool { let (f, s) = (r.frustum(), r.sphere()); f.intersects_sphere_transformed(&s, &r.m4()) }
    /// Receiver, the sprite's `matrixWorld`.
    "shimFrustumIntersectsSprite" fn frustum_intersects_sprite(r) -> bool { r.frustum().intersects_sprite(&r.m4()) }
    "shimFrustumIntersectsBox" fn frustum_intersects_box(r) -> bool { r.frustum().intersects_box(&r.box3()) }
    "shimFrustumContainsPoint" fn frustum_contains_point(r) -> bool { r.frustum().contains_point(r.v3()) }
}

// ---- Spherical, Cylindrical (scalars as arguments) ----

/// `Spherical.makeSafe`: the clamped `phi`.
#[wasm_bindgen(js_name = shimSphericalMakeSafe)]
pub fn spherical_make_safe(phi: f64) -> f64 {
    let mut s = Spherical {
        phi,
        ..Spherical::default()
    };
    s.make_safe();
    s.phi
}

/// `Spherical.setFromCartesianCoords`: `radius`, `phi`, `theta` at `OUT`.
#[wasm_bindgen(js_name = shimSphericalSetFromCartesianCoords)]
pub fn spherical_set_from_cartesian_coords(x: f64, y: f64, z: f64) {
    let mut s = Spherical::default();
    s.set_from_cartesian_coords(x, y, z);
    Slots::new().put(OUT, &[s.radius, s.phi, s.theta]);
}

/// `Cylindrical.setFromCartesianCoords`: `radius`, `theta`, `y` at `OUT`.
#[wasm_bindgen(js_name = shimCylindricalSetFromCartesianCoords)]
pub fn cylindrical_set_from_cartesian_coords(x: f64, y: f64, z: f64) {
    let mut c = Cylindrical::default();
    c.set_from_cartesian_coords(x, y, z);
    Slots::new().put(OUT, &[c.radius, c.theta, c.y]);
}

// ---- Line3 ----

kernels! {
    "shimLine3GetCenter" fn line3_get_center(r) { let v = r.line().get_center(); r.put(OUT, &v) }
    "shimLine3Delta" fn line3_delta(r) { let v = r.line().delta(); r.put(OUT, &v) }
    "shimLine3DistanceSq" fn line3_distance_sq(r) -> f64 { r.line().distance_sq() }
    "shimLine3Distance" fn line3_distance(r) -> f64 { r.line().distance() }
    "shimLine3At" fn line3_at(r) { let v = r.line().at(r.n()); r.put(OUT, &v) }
    /// Receiver, `point`, `clampToLine` (non-zero for true).
    "shimLine3ClosestPointToPointParameter" fn line3_closest_point_to_point_parameter(r) -> f64 { let (l, p) = (r.line(), r.v3()); l.closest_point_to_point_parameter(p, r.n() != 0.0) }
    /// Receiver, `point`, `clampToLine` (non-zero for true).
    "shimLine3ClosestPointToPoint" fn line3_closest_point_to_point(r) { let (l, p) = (r.line(), r.v3()); let v = l.closest_point_to_point(p, r.n() != 0.0); r.put(OUT, &v) }
    "shimLine3ApplyMatrix4" fn line3_apply_matrix4(r) { let mut l = r.line(); l.apply_matrix4(&r.m4()); r.put(0, &l.start); r.put(3, &l.end) }
}

// ---- OBB, Capsule ----

kernels! {
    "shimObbGetSize" fn obb_get_size(r) { let v = r.obb().get_size(); r.put(OUT, &v) }
    "shimObbClampPoint" fn obb_clamp_point(r) { let v = r.obb().clamp_point(r.v3()); r.put(OUT, &v) }
    "shimObbContainsPoint" fn obb_contains_point(r) -> bool { r.obb().contains_point(r.v3()) }
    "shimObbIntersectsBox3" fn obb_intersects_box3(r) -> bool { r.obb().intersects_box3(&r.box3()) }
    "shimObbIntersectsSphere" fn obb_intersects_sphere(r) -> bool { r.obb().intersects_sphere(&r.sphere()) }
    /// Receiver, the other OBB, `epsilon`.
    "shimObbIntersectsObb" fn obb_intersects_obb(r) -> bool { let (a, b) = (r.obb(), r.obb()); a.intersects_obb(&b, r.n()) }
    "shimObbIntersectsPlane" fn obb_intersects_plane(r) -> bool { r.obb().intersects_plane(&r.plane()) }
    "shimObbIntersectRay" fn obb_intersect_ray(r) -> bool { let p = r.obb().intersect_ray(&r.ray()); r.put_hit(p) }
    "shimObbIntersectsRay" fn obb_intersects_ray(r) -> bool { r.obb().intersects_ray(&r.ray()) }
    /// The box at slot 0 (no receiver): the OBB at slot 0.
    "shimObbFromBox3" fn obb_from_box3(r) { let o = Obb::from_box3(&r.box3()); r.put_obb(0, &o) }
    "shimObbEquals" fn obb_equals(r) -> bool { r.obb().equals(&r.obb()) }
    "shimObbApplyMatrix4" fn obb_apply_matrix4(r) { let mut o = r.obb(); o.apply_matrix4(&r.m4()); r.put_obb(0, &o) }
    /// `start`, `end` (the radius is not needed): the center at `OUT`.
    "shimCapsuleGetCenter" fn capsule_get_center(r) { let c = Capsule { start: r.v3(), end: r.v3(), radius: 0.0 }; r.put(OUT, &c.get_center()) }
    /// `start`, `end`, then the offset: `start`, `end` at slot 0.
    "shimCapsuleTranslate" fn capsule_translate(r) { let mut c = Capsule { start: r.v3(), end: r.v3(), radius: 0.0 }; c.translate(r.v3()); r.put(0, &c.start); r.put(3, &c.end) }
}
