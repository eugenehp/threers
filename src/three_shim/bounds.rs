//! three.js r165's bounding volumes and shapes in `f64`: Box2, Box3, Sphere,
//! Ray, Plane, Triangle, Frustum, Spherical, Cylindrical, Line3, and the OBB
//! and Capsule addons.
//!
//! Methods that mutate in three.js take `&mut self`; those that fill a
//! `target` return its value; three.js's `null` results are `None`. The
//! vector and matrix arithmetic is `three_shim::math`'s, which keeps
//! three.js's operation order, so the last bits agree with three.js's own.

use super::math::{
    js_max, js_min, m3_from_m4, m3_invert, m3_multiply, m3_transpose, m4_determinant, m4_invert,
    m4_max_scale_on_axis, mathutils_clamp, v3_apply_m3, v3_apply_m4, v3_cross,
    v3_transform_direction, vec_add, vec_add_scalar, vec_add_scaled, vec_distance_to_squared,
    vec_dot, vec_length, vec_length_sq, vec_max, vec_min, vec_mul_scalar, vec_normalize,
    vec_set_length, vec_sub, Mat3, Mat4, Vec2, Vec3, Vec4,
};

const INF: f64 = f64::INFINITY;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    pub min: Vec2,
    pub max: Vec2,
}

impl Default for Box2 {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Box2 {
    pub const EMPTY: Box2 = Box2 {
        min: [INF; 2],
        max: [-INF; 2],
    };

    /// `setFromPoints` over `[x0, y0, x1, y1, …]`.
    pub fn set_from_points(&mut self, xy: &[f64]) {
        *self = Self::EMPTY;
        for p in xy.chunks(2) {
            self.expand_by_point([p[0], p.get(1).copied().unwrap_or(f64::NAN)]);
        }
    }
    pub fn set_from_center_and_size(&mut self, center: Vec2, size: Vec2) {
        let half = [size[0] * 0.5, size[1] * 0.5];
        self.min = [center[0] - half[0], center[1] - half[1]];
        self.max = [center[0] + half[0], center[1] + half[1]];
    }
    pub fn is_empty(&self) -> bool {
        self.max[0] < self.min[0] || self.max[1] < self.min[1]
    }
    pub fn get_center(&self) -> Vec2 {
        if self.is_empty() {
            return [0.0, 0.0];
        }
        [
            (self.min[0] + self.max[0]) * 0.5,
            (self.min[1] + self.max[1]) * 0.5,
        ]
    }
    pub fn get_size(&self) -> Vec2 {
        if self.is_empty() {
            return [0.0, 0.0];
        }
        [self.max[0] - self.min[0], self.max[1] - self.min[1]]
    }
    pub fn expand_by_point(&mut self, p: Vec2) {
        self.min = [js_min(self.min[0], p[0]), js_min(self.min[1], p[1])];
        self.max = [js_max(self.max[0], p[0]), js_max(self.max[1], p[1])];
    }
    pub fn expand_by_vector(&mut self, v: Vec2) {
        self.min = [self.min[0] - v[0], self.min[1] - v[1]];
        self.max = [self.max[0] + v[0], self.max[1] + v[1]];
    }
    pub fn expand_by_scalar(&mut self, s: f64) {
        self.min = [self.min[0] + -s, self.min[1] + -s];
        self.max = [self.max[0] + s, self.max[1] + s];
    }
    pub fn contains_point(&self, p: Vec2) -> bool {
        !(p[0] < self.min[0] || p[0] > self.max[0] || p[1] < self.min[1] || p[1] > self.max[1])
    }
    pub fn contains_box(&self, b: &Box2) -> bool {
        self.min[0] <= b.min[0]
            && b.max[0] <= self.max[0]
            && self.min[1] <= b.min[1]
            && b.max[1] <= self.max[1]
    }
    pub fn get_parameter(&self, p: Vec2) -> Vec2 {
        [
            (p[0] - self.min[0]) / (self.max[0] - self.min[0]),
            (p[1] - self.min[1]) / (self.max[1] - self.min[1]),
        ]
    }
    pub fn intersects_box(&self, b: &Box2) -> bool {
        !(b.max[0] < self.min[0]
            || b.min[0] > self.max[0]
            || b.max[1] < self.min[1]
            || b.min[1] > self.max[1])
    }
    pub fn clamp_point(&self, p: Vec2) -> Vec2 {
        [
            mathutils_clamp(p[0], self.min[0], self.max[0]),
            mathutils_clamp(p[1], self.min[1], self.max[1]),
        ]
    }
    pub fn distance_to_point(&self, p: Vec2) -> f64 {
        let c = self.clamp_point(p);
        let (dx, dy) = (c[0] - p[0], c[1] - p[1]);
        (dx * dx + dy * dy).sqrt()
    }
    pub fn intersect(&mut self, b: &Box2) {
        self.min = [js_max(self.min[0], b.min[0]), js_max(self.min[1], b.min[1])];
        self.max = [js_min(self.max[0], b.max[0]), js_min(self.max[1], b.max[1])];
        if self.is_empty() {
            *self = Self::EMPTY;
        }
    }
    pub fn union(&mut self, b: &Box2) {
        self.min = [js_min(self.min[0], b.min[0]), js_min(self.min[1], b.min[1])];
        self.max = [js_max(self.max[0], b.max[0]), js_max(self.max[1], b.max[1])];
    }
    pub fn translate(&mut self, o: Vec2) {
        self.min = [self.min[0] + o[0], self.min[1] + o[1]];
        self.max = [self.max[0] + o[0], self.max[1] + o[1]];
    }
}

// ---- Box3 ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box3 {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Box3 {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Box3.intersectsTriangle's separating-axis test.
fn sat_for_axes(axes: &[f64], v0: Vec3, v1: Vec3, v2: Vec3, extents: Vec3) -> bool {
    for a in axes.chunks(3) {
        let axis = [a[0], a[1], a[2]];
        let r =
            extents[0] * axis[0].abs() + extents[1] * axis[1].abs() + extents[2] * axis[2].abs();
        let (p0, p1, p2) = (vec_dot(v0, axis), vec_dot(v1, axis), vec_dot(v2, axis));
        if js_max(-js_max(js_max(p0, p1), p2), js_min(js_min(p0, p1), p2)) > r {
            return false;
        }
    }
    true
}

impl Box3 {
    pub const EMPTY: Box3 = Box3 {
        min: [INF; 3],
        max: [-INF; 3],
    };

    /// `setFromArray` (and `setFromPoints` / `setFromBufferAttribute` once the
    /// glue has gathered the points) over `[x0, y0, z0, x1, …]`.
    pub fn set_from_array(&mut self, xyz: &[f64]) {
        *self = Self::EMPTY;
        for p in xyz.chunks(3) {
            let at = |i: usize| p.get(i).copied().unwrap_or(f64::NAN);
            self.expand_by_point([at(0), at(1), at(2)]);
        }
    }
    pub fn set_from_center_and_size(&mut self, center: Vec3, size: Vec3) {
        let half = vec_mul_scalar(size, 0.5);
        self.min = vec_sub(center, half);
        self.max = vec_add(center, half);
    }
    pub fn is_empty(&self) -> bool {
        self.max[0] < self.min[0] || self.max[1] < self.min[1] || self.max[2] < self.min[2]
    }
    pub fn get_center(&self) -> Vec3 {
        if self.is_empty() {
            return [0.0; 3];
        }
        vec_mul_scalar(vec_add(self.min, self.max), 0.5)
    }
    pub fn get_size(&self) -> Vec3 {
        if self.is_empty() {
            return [0.0; 3];
        }
        vec_sub(self.max, self.min)
    }
    pub fn expand_by_point(&mut self, p: Vec3) {
        self.min = vec_min(self.min, p);
        self.max = vec_max(self.max, p);
    }
    pub fn expand_by_vector(&mut self, v: Vec3) {
        self.min = vec_sub(self.min, v);
        self.max = vec_add(self.max, v);
    }
    pub fn expand_by_scalar(&mut self, s: f64) {
        self.min = vec_add_scalar(self.min, -s);
        self.max = vec_add_scalar(self.max, s);
    }
    /// `expandByObject`'s step for one object: `bounds` (its geometry's or
    /// object-level box, in its own space) placed by `matrix_world`, then
    /// merged in.
    pub fn union_transformed(&mut self, bounds: &Box3, matrix_world: &Mat4) {
        let mut b = *bounds;
        b.apply_matrix4(matrix_world);
        self.union(&b);
    }
    pub fn contains_point(&self, p: Vec3) -> bool {
        !(p[0] < self.min[0]
            || p[0] > self.max[0]
            || p[1] < self.min[1]
            || p[1] > self.max[1]
            || p[2] < self.min[2]
            || p[2] > self.max[2])
    }
    pub fn contains_box(&self, b: &Box3) -> bool {
        self.min[0] <= b.min[0]
            && b.max[0] <= self.max[0]
            && self.min[1] <= b.min[1]
            && b.max[1] <= self.max[1]
            && self.min[2] <= b.min[2]
            && b.max[2] <= self.max[2]
    }
    pub fn get_parameter(&self, p: Vec3) -> Vec3 {
        [
            (p[0] - self.min[0]) / (self.max[0] - self.min[0]),
            (p[1] - self.min[1]) / (self.max[1] - self.min[1]),
            (p[2] - self.min[2]) / (self.max[2] - self.min[2]),
        ]
    }
    pub fn intersects_box(&self, b: &Box3) -> bool {
        !(b.max[0] < self.min[0]
            || b.min[0] > self.max[0]
            || b.max[1] < self.min[1]
            || b.min[1] > self.max[1]
            || b.max[2] < self.min[2]
            || b.min[2] > self.max[2])
    }
    pub fn intersects_sphere(&self, s: &Sphere) -> bool {
        vec_distance_to_squared(self.clamp_point(s.center), s.center) <= s.radius * s.radius
    }
    pub fn intersects_plane(&self, plane: &Plane) -> bool {
        let n = plane.normal;
        let (mut min, mut max);
        if n[0] > 0.0 {
            min = n[0] * self.min[0];
            max = n[0] * self.max[0];
        } else {
            min = n[0] * self.max[0];
            max = n[0] * self.min[0];
        }
        for i in 1..3 {
            if n[i] > 0.0 {
                min += n[i] * self.min[i];
                max += n[i] * self.max[i];
            } else {
                min += n[i] * self.max[i];
                max += n[i] * self.min[i];
            }
        }
        min <= -plane.constant && max >= -plane.constant
    }
    pub fn intersects_triangle(&self, t: &Triangle) -> bool {
        if self.is_empty() {
            return false;
        }
        let center = self.get_center();
        let extents = vec_sub(self.max, center);
        let v0 = vec_sub(t.a, center);
        let v1 = vec_sub(t.b, center);
        let v2 = vec_sub(t.c, center);
        let f0 = vec_sub(v1, v0);
        let f1 = vec_sub(v2, v1);
        let f2 = vec_sub(v0, v2);
        #[rustfmt::skip]
        let axes = [
            0.0, -f0[2], f0[1], 0.0, -f1[2], f1[1], 0.0, -f2[2], f2[1],
            f0[2], 0.0, -f0[0], f1[2], 0.0, -f1[0], f2[2], 0.0, -f2[0],
            -f0[1], f0[0], 0.0, -f1[1], f1[0], 0.0, -f2[1], f2[0], 0.0,
        ];
        if !sat_for_axes(&axes, v0, v1, v2, extents) {
            return false;
        }
        let axes = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        if !sat_for_axes(&axes, v0, v1, v2, extents) {
            return false;
        }
        sat_for_axes(&v3_cross(f0, f1), v0, v1, v2, extents)
    }
    pub fn clamp_point(&self, p: Vec3) -> Vec3 {
        [
            mathutils_clamp(p[0], self.min[0], self.max[0]),
            mathutils_clamp(p[1], self.min[1], self.max[1]),
            mathutils_clamp(p[2], self.min[2], self.max[2]),
        ]
    }
    pub fn distance_to_point(&self, p: Vec3) -> f64 {
        vec_distance_to_squared(self.clamp_point(p), p).sqrt()
    }
    pub fn get_bounding_sphere(&self) -> Sphere {
        if self.is_empty() {
            return Sphere::EMPTY;
        }
        Sphere {
            center: self.get_center(),
            radius: vec_length(self.get_size()) * 0.5,
        }
    }
    pub fn intersect(&mut self, b: &Box3) {
        self.min = vec_max(self.min, b.min);
        self.max = vec_min(self.max, b.max);
        if self.is_empty() {
            *self = Self::EMPTY;
        }
    }
    pub fn union(&mut self, b: &Box3) {
        self.min = vec_min(self.min, b.min);
        self.max = vec_max(self.max, b.max);
    }
    pub fn apply_matrix4(&mut self, m: &Mat4) {
        if self.is_empty() {
            return;
        }
        let (lo, hi) = (self.min, self.max);
        let corners = [
            [lo[0], lo[1], lo[2]],
            [lo[0], lo[1], hi[2]],
            [lo[0], hi[1], lo[2]],
            [lo[0], hi[1], hi[2]],
            [hi[0], lo[1], lo[2]],
            [hi[0], lo[1], hi[2]],
            [hi[0], hi[1], lo[2]],
            [hi[0], hi[1], hi[2]],
        ];
        *self = Self::EMPTY;
        for c in corners {
            self.expand_by_point(v3_apply_m4(c, m));
        }
    }
    pub fn translate(&mut self, o: Vec3) {
        self.min = vec_add(self.min, o);
        self.max = vec_add(self.max, o);
    }
}

// ---- Sphere ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sphere {
    pub center: Vec3,
    pub radius: f64,
}

impl Default for Sphere {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Sphere {
    pub const EMPTY: Sphere = Sphere {
        center: [0.0; 3],
        radius: -1.0,
    };

    /// `setFromPoints(points, optionalCenter)` over `[x0, y0, z0, x1, …]`.
    pub fn set_from_points(&mut self, xyz: &[f64], optional_center: Option<Vec3>) {
        self.center = optional_center.unwrap_or_else(|| {
            let mut b = Box3::EMPTY;
            b.set_from_array(xyz);
            b.get_center()
        });
        let mut max_radius_sq = 0.0;
        for p in xyz.chunks(3) {
            let at = |i: usize| p.get(i).copied().unwrap_or(f64::NAN);
            max_radius_sq = js_max(
                max_radius_sq,
                vec_distance_to_squared(self.center, [at(0), at(1), at(2)]),
            );
        }
        self.radius = f64::sqrt(max_radius_sq);
    }
    pub fn is_empty(&self) -> bool {
        self.radius < 0.0
    }
    pub fn contains_point(&self, p: Vec3) -> bool {
        vec_distance_to_squared(p, self.center) <= self.radius * self.radius
    }
    pub fn distance_to_point(&self, p: Vec3) -> f64 {
        vec_distance_to_squared(p, self.center).sqrt() - self.radius
    }
    pub fn intersects_sphere(&self, s: &Sphere) -> bool {
        let sum = self.radius + s.radius;
        vec_distance_to_squared(s.center, self.center) <= sum * sum
    }
    pub fn intersects_box(&self, b: &Box3) -> bool {
        b.intersects_sphere(self)
    }
    pub fn intersects_plane(&self, p: &Plane) -> bool {
        p.distance_to_point(self.center).abs() <= self.radius
    }
    pub fn clamp_point(&self, p: Vec3) -> Vec3 {
        let delta_length_sq = vec_distance_to_squared(self.center, p);
        if delta_length_sq > self.radius * self.radius {
            return vec_add(
                vec_mul_scalar(vec_normalize(vec_sub(p, self.center)), self.radius),
                self.center,
            );
        }
        p
    }
    pub fn get_bounding_box(&self) -> Box3 {
        if self.is_empty() {
            return Box3::EMPTY;
        }
        let mut b = Box3 {
            min: self.center,
            max: self.center,
        };
        b.expand_by_scalar(self.radius);
        b
    }
    pub fn apply_matrix4(&mut self, m: &Mat4) {
        self.center = v3_apply_m4(self.center, m);
        self.radius *= m4_max_scale_on_axis(m);
    }
    pub fn translate(&mut self, o: Vec3) {
        self.center = vec_add(self.center, o);
    }
    pub fn expand_by_point(&mut self, p: Vec3) {
        if self.is_empty() {
            self.center = p;
            self.radius = 0.0;
            return;
        }
        let v1 = vec_sub(p, self.center);
        let length_sq = vec_length_sq(v1);
        if length_sq > self.radius * self.radius {
            let length = length_sq.sqrt();
            let delta = (length - self.radius) * 0.5;
            self.center = vec_add_scaled(self.center, v1, delta / length);
            self.radius += delta;
        }
    }
    pub fn union(&mut self, s: &Sphere) {
        if s.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = *s;
            return;
        }
        if self.center == s.center {
            self.radius = js_max(self.radius, s.radius);
        } else {
            let v2 = vec_set_length(vec_sub(s.center, self.center), s.radius);
            self.expand_by_point(vec_add(s.center, v2));
            self.expand_by_point(vec_sub(s.center, v2));
        }
    }
    pub fn equals(&self, s: &Sphere) -> bool {
        s.center == self.center && s.radius == self.radius
    }
}

// ---- Ray ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Default for Ray {
    fn default() -> Self {
        Ray {
            origin: [0.0; 3],
            direction: [0.0, 0.0, -1.0],
        }
    }
}

/// `Ray.distanceSqToSegment`: the squared distance, the closest point on the
/// ray and the closest point on the segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaySegmentDistance {
    pub distance_sq: f64,
    pub point_on_ray: Vec3,
    pub point_on_segment: Vec3,
}

impl Ray {
    pub fn at(&self, t: f64) -> Vec3 {
        vec_add_scaled(self.origin, self.direction, t)
    }
    pub fn look_at(&mut self, v: Vec3) {
        self.direction = vec_normalize(vec_sub(v, self.origin));
    }
    pub fn recast(&mut self, t: f64) {
        self.origin = self.at(t);
    }
    pub fn closest_point_to_point(&self, p: Vec3) -> Vec3 {
        let direction_distance = vec_dot(vec_sub(p, self.origin), self.direction);
        if direction_distance < 0.0 {
            return self.origin;
        }
        self.at(direction_distance)
    }
    pub fn distance_to_point(&self, p: Vec3) -> f64 {
        self.distance_sq_to_point(p).sqrt()
    }
    pub fn distance_sq_to_point(&self, p: Vec3) -> f64 {
        let direction_distance = vec_dot(vec_sub(p, self.origin), self.direction);
        if direction_distance < 0.0 {
            return vec_distance_to_squared(self.origin, p);
        }
        vec_distance_to_squared(self.at(direction_distance), p)
    }
    pub fn distance_sq_to_segment(&self, v0: Vec3, v1: Vec3) -> RaySegmentDistance {
        let seg_center = vec_mul_scalar(vec_add(v0, v1), 0.5);
        let seg_dir = vec_normalize(vec_sub(v1, v0));
        let diff = vec_sub(self.origin, seg_center);
        let seg_extent = vec_distance_to_squared(v0, v1).sqrt() * 0.5;
        let a01 = -vec_dot(self.direction, seg_dir);
        let b0 = vec_dot(diff, self.direction);
        let b1 = -vec_dot(diff, seg_dir);
        let c = vec_length_sq(diff);
        let det = (1.0 - a01 * a01).abs();
        let (s0, s1, sqr_dist);
        if det > 0.0 {
            let (mut t0, mut t1) = (a01 * b1 - b0, a01 * b0 - b1);
            let ext_det = seg_extent * det;
            if t0 >= 0.0 {
                if t1 >= -ext_det {
                    if t1 <= ext_det {
                        let inv_det = 1.0 / det;
                        t0 *= inv_det;
                        t1 *= inv_det;
                        sqr_dist =
                            t0 * (t0 + a01 * t1 + 2.0 * b0) + t1 * (a01 * t0 + t1 + 2.0 * b1) + c;
                    } else {
                        t1 = seg_extent;
                        t0 = js_max(0.0, -(a01 * t1 + b0));
                        sqr_dist = -t0 * t0 + t1 * (t1 + 2.0 * b1) + c;
                    }
                } else {
                    t1 = -seg_extent;
                    t0 = js_max(0.0, -(a01 * t1 + b0));
                    sqr_dist = -t0 * t0 + t1 * (t1 + 2.0 * b1) + c;
                }
            } else if t1 <= -ext_det {
                t0 = js_max(0.0, -(-a01 * seg_extent + b0));
                t1 = if t0 > 0.0 {
                    -seg_extent
                } else {
                    js_min(js_max(-seg_extent, -b1), seg_extent)
                };
                sqr_dist = -t0 * t0 + t1 * (t1 + 2.0 * b1) + c;
            } else if t1 <= ext_det {
                t0 = 0.0;
                t1 = js_min(js_max(-seg_extent, -b1), seg_extent);
                sqr_dist = t1 * (t1 + 2.0 * b1) + c;
            } else {
                t0 = js_max(0.0, -(a01 * seg_extent + b0));
                t1 = if t0 > 0.0 {
                    seg_extent
                } else {
                    js_min(js_max(-seg_extent, -b1), seg_extent)
                };
                sqr_dist = -t0 * t0 + t1 * (t1 + 2.0 * b1) + c;
            }
            (s0, s1) = (t0, t1);
        } else {
            s1 = if a01 > 0.0 { -seg_extent } else { seg_extent };
            s0 = js_max(0.0, -(a01 * s1 + b0));
            sqr_dist = -s0 * s0 + s1 * (s1 + 2.0 * b1) + c;
        }
        RaySegmentDistance {
            distance_sq: sqr_dist,
            point_on_ray: self.at(s0),
            point_on_segment: vec_add_scaled(seg_center, seg_dir, s1),
        }
    }
    pub fn intersect_sphere(&self, s: &Sphere) -> Option<Vec3> {
        let v = vec_sub(s.center, self.origin);
        let tca = vec_dot(v, self.direction);
        let d2 = vec_dot(v, v) - tca * tca;
        let radius2 = s.radius * s.radius;
        if d2 > radius2 {
            return None;
        }
        let thc = (radius2 - d2).sqrt();
        let t0 = tca - thc;
        let t1 = tca + thc;
        if t1 < 0.0 {
            return None;
        }
        Some(self.at(if t0 < 0.0 { t1 } else { t0 }))
    }
    pub fn intersects_sphere(&self, s: &Sphere) -> bool {
        self.distance_sq_to_point(s.center) <= s.radius * s.radius
    }
    pub fn distance_to_plane(&self, p: &Plane) -> Option<f64> {
        let denominator = vec_dot(p.normal, self.direction);
        if denominator == 0.0 {
            return (p.distance_to_point(self.origin) == 0.0).then_some(0.0);
        }
        let t = -(vec_dot(self.origin, p.normal) + p.constant) / denominator;
        (t >= 0.0).then_some(t)
    }
    pub fn intersect_plane(&self, p: &Plane) -> Option<Vec3> {
        self.distance_to_plane(p).map(|t| self.at(t))
    }
    pub fn intersects_plane(&self, p: &Plane) -> bool {
        let dist_to_point = p.distance_to_point(self.origin);
        if dist_to_point == 0.0 {
            return true;
        }
        vec_dot(p.normal, self.direction) * dist_to_point < 0.0
    }
    pub fn intersect_box(&self, b: &Box3) -> Option<Vec3> {
        let o = self.origin;
        let inv = [
            1.0 / self.direction[0],
            1.0 / self.direction[1],
            1.0 / self.direction[2],
        ];
        let slab = |i: usize| {
            if inv[i] >= 0.0 {
                ((b.min[i] - o[i]) * inv[i], (b.max[i] - o[i]) * inv[i])
            } else {
                ((b.max[i] - o[i]) * inv[i], (b.min[i] - o[i]) * inv[i])
            }
        };
        let (mut tmin, mut tmax) = slab(0);
        let (tymin, tymax) = slab(1);
        if tmin > tymax || tymin > tmax {
            return None;
        }
        if tymin > tmin || tmin.is_nan() {
            tmin = tymin;
        }
        if tymax < tmax || tmax.is_nan() {
            tmax = tymax;
        }
        let (tzmin, tzmax) = slab(2);
        if tmin > tzmax || tzmin > tmax {
            return None;
        }
        if tzmin > tmin || tmin.is_nan() {
            tmin = tzmin;
        }
        if tzmax < tmax || tmax.is_nan() {
            tmax = tzmax;
        }
        if tmax < 0.0 {
            return None;
        }
        Some(self.at(if tmin >= 0.0 { tmin } else { tmax }))
    }
    pub fn intersects_box(&self, b: &Box3) -> bool {
        self.intersect_box(b).is_some()
    }
    pub fn intersect_triangle(
        &self,
        a: Vec3,
        b: Vec3,
        c: Vec3,
        backface_culling: bool,
    ) -> Option<Vec3> {
        let edge1 = vec_sub(b, a);
        let edge2 = vec_sub(c, a);
        let normal = v3_cross(edge1, edge2);
        let mut ddn = vec_dot(self.direction, normal);
        let sign;
        if ddn > 0.0 {
            if backface_culling {
                return None;
            }
            sign = 1.0;
        } else if ddn < 0.0 {
            sign = -1.0;
            ddn = -ddn;
        } else {
            return None;
        }
        let diff = vec_sub(self.origin, a);
        let ddqxe2 = sign * vec_dot(self.direction, v3_cross(diff, edge2));
        if ddqxe2 < 0.0 {
            return None;
        }
        let dde1xq = sign * vec_dot(self.direction, v3_cross(edge1, diff));
        if dde1xq < 0.0 {
            return None;
        }
        if ddqxe2 + dde1xq > ddn {
            return None;
        }
        let qdn = -sign * vec_dot(diff, normal);
        if qdn < 0.0 {
            return None;
        }
        Some(self.at(qdn / ddn))
    }
    pub fn apply_matrix4(&mut self, m: &Mat4) {
        self.origin = v3_apply_m4(self.origin, m);
        self.direction = v3_transform_direction(self.direction, m);
    }
}

// ---- Plane ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub constant: f64,
}

impl Default for Plane {
    fn default() -> Self {
        Plane {
            normal: [1.0, 0.0, 0.0],
            constant: 0.0,
        }
    }
}

impl Plane {
    pub fn set_from_normal_and_coplanar_point(&mut self, normal: Vec3, point: Vec3) {
        self.normal = normal;
        self.constant = -vec_dot(point, normal);
    }
    pub fn set_from_coplanar_points(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let normal = vec_normalize(v3_cross(vec_sub(c, b), vec_sub(a, b)));
        self.set_from_normal_and_coplanar_point(normal, a);
    }
    pub fn normalize(&mut self) {
        let inverse_normal_length = 1.0 / vec_length(self.normal);
        self.normal = vec_mul_scalar(self.normal, inverse_normal_length);
        self.constant *= inverse_normal_length;
    }
    pub fn negate(&mut self) {
        self.constant *= -1.0;
        self.normal = [-self.normal[0], -self.normal[1], -self.normal[2]];
    }
    pub fn distance_to_point(&self, p: Vec3) -> f64 {
        vec_dot(self.normal, p) + self.constant
    }
    pub fn distance_to_sphere(&self, s: &Sphere) -> f64 {
        self.distance_to_point(s.center) - s.radius
    }
    pub fn project_point(&self, p: Vec3) -> Vec3 {
        vec_add_scaled(p, self.normal, -self.distance_to_point(p))
    }
    pub fn intersect_line(&self, line: &Line3) -> Option<Vec3> {
        let direction = line.delta();
        let denominator = vec_dot(self.normal, direction);
        if denominator == 0.0 {
            return (self.distance_to_point(line.start) == 0.0).then_some(line.start);
        }
        let t = -(vec_dot(line.start, self.normal) + self.constant) / denominator;
        if t < 0.0 || t > 1.0 {
            return None;
        }
        Some(vec_add_scaled(line.start, direction, t))
    }
    pub fn intersects_line(&self, line: &Line3) -> bool {
        let start_sign = self.distance_to_point(line.start);
        let end_sign = self.distance_to_point(line.end);
        (start_sign < 0.0 && end_sign > 0.0) || (end_sign < 0.0 && start_sign > 0.0)
    }
    pub fn intersects_box(&self, b: &Box3) -> bool {
        b.intersects_plane(self)
    }
    pub fn intersects_sphere(&self, s: &Sphere) -> bool {
        s.intersects_plane(self)
    }
    pub fn coplanar_point(&self) -> Vec3 {
        vec_mul_scalar(self.normal, -self.constant)
    }
    /// `applyMatrix4(matrix, optionalNormalMatrix)`.
    pub fn apply_matrix4(&mut self, m: &Mat4, normal_matrix: Option<&Mat3>) {
        let nm = normal_matrix
            .copied()
            .unwrap_or_else(|| m3_transpose(&m3_invert(&m3_from_m4(m))));
        let reference_point = v3_apply_m4(self.coplanar_point(), m);
        let normal = vec_normalize(v3_apply_m3(self.normal, &nm));
        self.normal = normal;
        self.constant = -vec_dot(reference_point, normal);
    }
    pub fn translate(&mut self, o: Vec3) {
        self.constant -= vec_dot(o, self.normal);
    }
    pub fn equals(&self, p: &Plane) -> bool {
        p.normal == self.normal && p.constant == self.constant
    }
}

// ---- Triangle ----

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Triangle {
    pub a: Vec3,
    pub b: Vec3,
    pub c: Vec3,
}

impl Triangle {
    /// `Triangle.getNormal(a, b, c)`.
    pub fn normal_of(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
        let t = v3_cross(vec_sub(c, b), vec_sub(a, b));
        let lsq = vec_length_sq(t);
        if lsq > 0.0 {
            return vec_mul_scalar(t, 1.0 / lsq.sqrt());
        }
        [0.0; 3]
    }
    /// `Triangle.getBarycoord(point, a, b, c)`; `None` for a degenerate
    /// triangle (three.js then sets the target to zero and returns null).
    pub fn barycoord_of(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<Vec3> {
        let v0 = vec_sub(c, a);
        let v1 = vec_sub(b, a);
        let v2 = vec_sub(p, a);
        let dot00 = vec_dot(v0, v0);
        let dot01 = vec_dot(v0, v1);
        let dot02 = vec_dot(v0, v2);
        let dot11 = vec_dot(v1, v1);
        let dot12 = vec_dot(v1, v2);
        let denom = dot00 * dot11 - dot01 * dot01;
        if denom == 0.0 {
            return None;
        }
        let inv_denom = 1.0 / denom;
        let u = (dot11 * dot02 - dot01 * dot12) * inv_denom;
        let v = (dot00 * dot12 - dot01 * dot02) * inv_denom;
        Some([1.0 - u - v, v, u])
    }
    /// `Triangle.containsPoint(point, a, b, c)`.
    pub fn contains_point_of(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> bool {
        match Self::barycoord_of(p, a, b, c) {
            None => false,
            Some(w) => w[0] >= 0.0 && w[1] >= 0.0 && (w[0] + w[1]) <= 1.0,
        }
    }
    /// `Triangle.getInterpolation(point, p1, p2, p3, v1, v2, v3)` over up to
    /// four components (pad a Vector2/3 with zeros and read back what it has).
    #[allow(clippy::too_many_arguments)]
    pub fn interpolation_of(
        p: Vec3,
        p1: Vec3,
        p2: Vec3,
        p3: Vec3,
        v1: Vec4,
        v2: Vec4,
        v3: Vec4,
    ) -> Option<Vec4> {
        let w = Self::barycoord_of(p, p1, p2, p3)?;
        let mut t = [0.0; 4];
        for i in 0..4 {
            t[i] += v1[i] * w[0];
            t[i] += v2[i] * w[1];
            t[i] += v3[i] * w[2];
        }
        Some(t)
    }
    /// `Triangle.isFrontFacing(a, b, c, direction)`.
    pub fn is_front_facing_of(a: Vec3, b: Vec3, c: Vec3, direction: Vec3) -> bool {
        vec_dot(v3_cross(vec_sub(c, b), vec_sub(a, b)), direction) < 0.0
    }
    pub fn get_area(&self) -> f64 {
        vec_length(v3_cross(vec_sub(self.c, self.b), vec_sub(self.a, self.b))) * 0.5
    }
    pub fn get_midpoint(&self) -> Vec3 {
        vec_mul_scalar(vec_add(vec_add(self.a, self.b), self.c), 1.0 / 3.0)
    }
    pub fn get_normal(&self) -> Vec3 {
        Self::normal_of(self.a, self.b, self.c)
    }
    pub fn get_plane(&self) -> Plane {
        let mut p = Plane::default();
        p.set_from_coplanar_points(self.a, self.b, self.c);
        p
    }
    pub fn get_barycoord(&self, p: Vec3) -> Option<Vec3> {
        Self::barycoord_of(p, self.a, self.b, self.c)
    }
    pub fn contains_point(&self, p: Vec3) -> bool {
        Self::contains_point_of(p, self.a, self.b, self.c)
    }
    pub fn is_front_facing(&self, direction: Vec3) -> bool {
        Self::is_front_facing_of(self.a, self.b, self.c, direction)
    }
    pub fn intersects_box(&self, b: &Box3) -> bool {
        b.intersects_triangle(self)
    }
    /// Real-Time Collision Detection 5.1.5, as three.js.
    pub fn closest_point_to_point(&self, p: Vec3) -> Vec3 {
        let (a, b, c) = (self.a, self.b, self.c);
        let vab = vec_sub(b, a);
        let vac = vec_sub(c, a);
        let vap = vec_sub(p, a);
        let d1 = vec_dot(vab, vap);
        let d2 = vec_dot(vac, vap);
        if d1 <= 0.0 && d2 <= 0.0 {
            return a;
        }
        let vbp = vec_sub(p, b);
        let d3 = vec_dot(vab, vbp);
        let d4 = vec_dot(vac, vbp);
        if d3 >= 0.0 && d4 <= d3 {
            return b;
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            return vec_add_scaled(a, vab, d1 / (d1 - d3));
        }
        let vcp = vec_sub(p, c);
        let d5 = vec_dot(vab, vcp);
        let d6 = vec_dot(vac, vcp);
        if d6 >= 0.0 && d5 <= d6 {
            return c;
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            return vec_add_scaled(a, vac, d2 / (d2 - d6));
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            return vec_add_scaled(b, vec_sub(c, b), w);
        }
        let denom = 1.0 / (va + vb + vc);
        vec_add_scaled(vec_add_scaled(a, vab, vb * denom), vac, vc * denom)
    }
}

// ---- Frustum ----

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Frustum {
    pub planes: [Plane; 6],
}

/// `Sprite`'s bounding sphere radius in three.js's Frustum.intersectsSprite.
const SPRITE_RADIUS: f64 = std::f64::consts::FRAC_1_SQRT_2;

impl Frustum {
    /// `setFromProjectionMatrix(m, coordinateSystem)`: `false` (three.js
    /// throws) for a coordinate system other than WebGL (2000) or WebGPU (2001).
    #[rustfmt::skip]
    pub fn set_from_projection_matrix(&mut self, me: &Mat4, coordinate_system: f64) -> bool {
        let p = |x: f64, y: f64, z: f64, w: f64| {
            let mut p = Plane { normal: [x, y, z], constant: w };
            p.normalize();
            p
        };
        let near = if coordinate_system == 2000.0 {
            p(me[3] + me[2], me[7] + me[6], me[11] + me[10], me[15] + me[14])
        } else if coordinate_system == 2001.0 {
            p(me[2], me[6], me[10], me[14])
        } else {
            return false;
        };
        self.planes = [
            p(me[3] - me[0], me[7] - me[4], me[11] - me[8], me[15] - me[12]),
            p(me[3] + me[0], me[7] + me[4], me[11] + me[8], me[15] + me[12]),
            p(me[3] + me[1], me[7] + me[5], me[11] + me[9], me[15] + me[13]),
            p(me[3] - me[1], me[7] - me[5], me[11] - me[9], me[15] - me[13]),
            p(me[3] - me[2], me[7] - me[6], me[11] - me[10], me[15] - me[14]),
            near,
        ];
        true
    }
    pub fn intersects_sphere(&self, s: &Sphere) -> bool {
        let neg_radius = -s.radius;
        self.planes
            .iter()
            .all(|p| !(p.distance_to_point(s.center) < neg_radius))
    }
    /// `intersectsObject`'s test: the object's (or its geometry's) bounding
    /// sphere placed by its `matrixWorld`.
    pub fn intersects_sphere_transformed(&self, s: &Sphere, matrix_world: &Mat4) -> bool {
        let mut s = *s;
        s.apply_matrix4(matrix_world);
        self.intersects_sphere(&s)
    }
    pub fn intersects_sprite(&self, matrix_world: &Mat4) -> bool {
        self.intersects_sphere_transformed(
            &Sphere {
                center: [0.0; 3],
                radius: SPRITE_RADIUS,
            },
            matrix_world,
        )
    }
    pub fn intersects_box(&self, b: &Box3) -> bool {
        self.planes.iter().all(|p| {
            let n = p.normal;
            let corner = [
                if n[0] > 0.0 { b.max[0] } else { b.min[0] },
                if n[1] > 0.0 { b.max[1] } else { b.min[1] },
                if n[2] > 0.0 { b.max[2] } else { b.min[2] },
            ];
            !(p.distance_to_point(corner) < 0.0)
        })
    }
    pub fn contains_point(&self, point: Vec3) -> bool {
        self.planes
            .iter()
            .all(|p| !(p.distance_to_point(point) < 0.0))
    }
}

// ---- Spherical, Cylindrical ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spherical {
    pub radius: f64,
    /// Polar angle.
    pub phi: f64,
    /// Azimuthal angle.
    pub theta: f64,
}

impl Default for Spherical {
    fn default() -> Self {
        Spherical {
            radius: 1.0,
            phi: 0.0,
            theta: 0.0,
        }
    }
}

impl Spherical {
    /// Restricts `phi` to `[EPS, PI - EPS]`.
    pub fn make_safe(&mut self) {
        const EPS: f64 = 0.000001;
        self.phi = js_max(EPS, js_min(std::f64::consts::PI - EPS, self.phi));
    }
    pub fn set_from_cartesian_coords(&mut self, x: f64, y: f64, z: f64) {
        self.radius = (x * x + y * y + z * z).sqrt();
        if self.radius == 0.0 {
            self.theta = 0.0;
            self.phi = 0.0;
        } else {
            self.theta = x.atan2(z);
            self.phi = mathutils_clamp(y / self.radius, -1.0, 1.0).acos();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylindrical {
    /// Distance from the origin to a point in the x-z plane.
    pub radius: f64,
    /// Counterclockwise angle in the x-z plane from the positive z-axis.
    pub theta: f64,
    /// Height above the x-z plane.
    pub y: f64,
}

impl Default for Cylindrical {
    fn default() -> Self {
        Cylindrical {
            radius: 1.0,
            theta: 0.0,
            y: 0.0,
        }
    }
}

impl Cylindrical {
    pub fn set_from_cartesian_coords(&mut self, x: f64, y: f64, z: f64) {
        self.radius = (x * x + z * z).sqrt();
        self.theta = x.atan2(z);
        self.y = y;
    }
}

// ---- Line3 ----

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Line3 {
    pub start: Vec3,
    pub end: Vec3,
}

impl Line3 {
    pub fn get_center(&self) -> Vec3 {
        vec_mul_scalar(vec_add(self.start, self.end), 0.5)
    }
    pub fn delta(&self) -> Vec3 {
        vec_sub(self.end, self.start)
    }
    pub fn distance_sq(&self) -> f64 {
        vec_distance_to_squared(self.start, self.end)
    }
    pub fn distance(&self) -> f64 {
        self.distance_sq().sqrt()
    }
    pub fn at(&self, t: f64) -> Vec3 {
        vec_add(vec_mul_scalar(self.delta(), t), self.start)
    }
    pub fn closest_point_to_point_parameter(&self, p: Vec3, clamp_to_line: bool) -> f64 {
        let start_p = vec_sub(p, self.start);
        let start_end = vec_sub(self.end, self.start);
        let t = vec_dot(start_end, start_p) / vec_dot(start_end, start_end);
        if clamp_to_line {
            mathutils_clamp(t, 0.0, 1.0)
        } else {
            t
        }
    }
    pub fn closest_point_to_point(&self, p: Vec3, clamp_to_line: bool) -> Vec3 {
        self.at(self.closest_point_to_point_parameter(p, clamp_to_line))
    }
    pub fn apply_matrix4(&mut self, m: &Mat4) {
        self.start = v3_apply_m4(self.start, m);
        self.end = v3_apply_m4(self.end, m);
    }
}

// ---- OBB (examples/jsm/math/OBB.js) ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obb {
    pub center: Vec3,
    pub half_size: Vec3,
    /// Column-major, as `Matrix3.elements`.
    pub rotation: Mat3,
}

const M3_IDENTITY: Mat3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

impl Default for Obb {
    fn default() -> Self {
        Obb {
            center: [0.0; 3],
            half_size: [0.0; 3],
            rotation: M3_IDENTITY,
        }
    }
}

impl Obb {
    /// `rotation.extractBasis`: its columns.
    fn basis(&self) -> [Vec3; 3] {
        let r = &self.rotation;
        [[r[0], r[1], r[2]], [r[3], r[4], r[5]], [r[6], r[7], r[8]]]
    }
    pub fn get_size(&self) -> Vec3 {
        vec_mul_scalar(self.half_size, 2.0)
    }
    /// Real-Time Collision Detection 5.1.4.
    pub fn clamp_point(&self, p: Vec3) -> Vec3 {
        let h = self.half_size;
        let v1 = vec_sub(p, self.center);
        let mut result = self.center;
        for (i, axis) in self.basis().into_iter().enumerate() {
            let d = mathutils_clamp(vec_dot(v1, axis), -h[i], h[i]);
            result = vec_add(result, vec_mul_scalar(axis, d));
        }
        result
    }
    pub fn contains_point(&self, p: Vec3) -> bool {
        let v1 = vec_sub(p, self.center);
        let [x, y, z] = self.basis();
        vec_dot(v1, x).abs() <= self.half_size[0]
            && vec_dot(v1, y).abs() <= self.half_size[1]
            && vec_dot(v1, z).abs() <= self.half_size[2]
    }
    pub fn intersects_box3(&self, b: &Box3) -> bool {
        self.intersects_obb(&Obb::from_box3(b), f64::EPSILON)
    }
    pub fn intersects_sphere(&self, s: &Sphere) -> bool {
        vec_distance_to_squared(self.clamp_point(s.center), s.center) <= s.radius * s.radius
    }
    /// Real-Time Collision Detection 4.4.1.
    #[rustfmt::skip]
    pub fn intersects_obb(&self, other: &Obb, epsilon: f64) -> bool {
        let (ae, au) = (self.half_size, self.basis());
        let (be, bu) = (other.half_size, other.basis());
        let mut r = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                r[i][j] = vec_dot(au[i], bu[j]);
            }
        }
        let v1 = vec_sub(other.center, self.center);
        let t = [vec_dot(v1, au[0]), vec_dot(v1, au[1]), vec_dot(v1, au[2])];
        let mut abs_r = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                abs_r[i][j] = r[i][j].abs() + epsilon;
            }
        }
        for i in 0..3 {
            let ra = ae[i];
            let rb = be[0] * abs_r[i][0] + be[1] * abs_r[i][1] + be[2] * abs_r[i][2];
            if t[i].abs() > ra + rb { return false; }
        }
        for i in 0..3 {
            let ra = ae[0] * abs_r[0][i] + ae[1] * abs_r[1][i] + ae[2] * abs_r[2][i];
            let rb = be[i];
            if (t[0] * r[0][i] + t[1] * r[1][i] + t[2] * r[2][i]).abs() > ra + rb { return false; }
        }
        // L = A0 x B0, A0 x B1, A0 x B2
        let ra = ae[1] * abs_r[2][0] + ae[2] * abs_r[1][0];
        let rb = be[1] * abs_r[0][2] + be[2] * abs_r[0][1];
        if (t[2] * r[1][0] - t[1] * r[2][0]).abs() > ra + rb { return false; }
        let ra = ae[1] * abs_r[2][1] + ae[2] * abs_r[1][1];
        let rb = be[0] * abs_r[0][2] + be[2] * abs_r[0][0];
        if (t[2] * r[1][1] - t[1] * r[2][1]).abs() > ra + rb { return false; }
        let ra = ae[1] * abs_r[2][2] + ae[2] * abs_r[1][2];
        let rb = be[0] * abs_r[0][1] + be[1] * abs_r[0][0];
        if (t[2] * r[1][2] - t[1] * r[2][2]).abs() > ra + rb { return false; }
        // L = A1 x B0, A1 x B1, A1 x B2
        let ra = ae[0] * abs_r[2][0] + ae[2] * abs_r[0][0];
        let rb = be[1] * abs_r[1][2] + be[2] * abs_r[1][1];
        if (t[0] * r[2][0] - t[2] * r[0][0]).abs() > ra + rb { return false; }
        let ra = ae[0] * abs_r[2][1] + ae[2] * abs_r[0][1];
        let rb = be[0] * abs_r[1][2] + be[2] * abs_r[1][0];
        if (t[0] * r[2][1] - t[2] * r[0][1]).abs() > ra + rb { return false; }
        let ra = ae[0] * abs_r[2][2] + ae[2] * abs_r[0][2];
        let rb = be[0] * abs_r[1][1] + be[1] * abs_r[1][0];
        if (t[0] * r[2][2] - t[2] * r[0][2]).abs() > ra + rb { return false; }
        // L = A2 x B0, A2 x B1, A2 x B2
        let ra = ae[0] * abs_r[1][0] + ae[1] * abs_r[0][0];
        let rb = be[1] * abs_r[2][2] + be[2] * abs_r[2][1];
        if (t[1] * r[0][0] - t[0] * r[1][0]).abs() > ra + rb { return false; }
        let ra = ae[0] * abs_r[1][1] + ae[1] * abs_r[0][1];
        let rb = be[0] * abs_r[2][2] + be[2] * abs_r[2][0];
        if (t[1] * r[0][1] - t[0] * r[1][1]).abs() > ra + rb { return false; }
        let ra = ae[0] * abs_r[1][2] + ae[1] * abs_r[0][2];
        let rb = be[0] * abs_r[2][1] + be[1] * abs_r[2][0];
        if (t[1] * r[0][2] - t[0] * r[1][2]).abs() > ra + rb { return false; }
        true
    }
    /// Real-Time Collision Detection 5.2.3. (three.js subtracts the plane's
    /// constant here, unlike `Plane.distanceToPoint`; kept as it is.)
    pub fn intersects_plane(&self, p: &Plane) -> bool {
        let [x, y, z] = self.basis();
        let r = self.half_size[0] * vec_dot(p.normal, x).abs()
            + self.half_size[1] * vec_dot(p.normal, y).abs()
            + self.half_size[2] * vec_dot(p.normal, z).abs();
        let d = vec_dot(p.normal, self.center) - p.constant;
        d.abs() <= r
    }
    /// The ray tested against the box in its local space, the hit placed back
    /// in world space.
    pub fn intersect_ray(&self, ray: &Ray) -> Option<Vec3> {
        let mut aabb = Box3::EMPTY;
        aabb.set_from_center_and_size([0.0; 3], self.get_size());
        let r = &self.rotation;
        let c = self.center;
        #[rustfmt::skip]
        let matrix = [
            r[0], r[1], r[2], 0.0,
            r[3], r[4], r[5], 0.0,
            r[6], r[7], r[8], 0.0,
            c[0], c[1], c[2], 1.0,
        ];
        let mut local = *ray;
        local.apply_matrix4(&m4_invert(&matrix));
        local.intersect_box(&aabb).map(|p| v3_apply_m4(p, &matrix))
    }
    pub fn intersects_ray(&self, ray: &Ray) -> bool {
        self.intersect_ray(ray).is_some()
    }
    pub fn from_box3(b: &Box3) -> Obb {
        Obb {
            center: b.get_center(),
            half_size: vec_mul_scalar(b.get_size(), 0.5),
            rotation: M3_IDENTITY,
        }
    }
    pub fn equals(&self, o: &Obb) -> bool {
        o.center == self.center && o.half_size == self.half_size && o.rotation == self.rotation
    }
    pub fn apply_matrix4(&mut self, e: &Mat4) {
        let mut sx = vec_length([e[0], e[1], e[2]]);
        let sy = vec_length([e[4], e[5], e[6]]);
        let sz = vec_length([e[8], e[9], e[10]]);
        if m4_determinant(e) < 0.0 {
            sx = -sx;
        }
        let mut rot = m3_from_m4(e);
        let inv = [1.0 / sx, 1.0 / sy, 1.0 / sz];
        for (i, v) in rot.iter_mut().enumerate() {
            *v *= inv[i / 3];
        }
        self.rotation = m3_multiply(&self.rotation, &rot);
        self.half_size = [
            self.half_size[0] * sx,
            self.half_size[1] * sy,
            self.half_size[2] * sz,
        ];
        self.center = vec_add(self.center, [e[12], e[13], e[14]]);
    }
}

// ---- Capsule (examples/jsm/math/Capsule.js) ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub start: Vec3,
    pub end: Vec3,
    pub radius: f64,
}

impl Default for Capsule {
    fn default() -> Self {
        Capsule {
            start: [0.0; 3],
            end: [0.0, 1.0, 0.0],
            radius: 1.0,
        }
    }
}

impl Capsule {
    pub fn get_center(&self) -> Vec3 {
        vec_mul_scalar(vec_add(self.start, self.end), 0.5)
    }
    pub fn translate(&mut self, v: Vec3) {
        self.start = vec_add(self.start, v);
        self.end = vec_add(self.end, v);
    }
}

#[cfg(test)]
mod tests;
