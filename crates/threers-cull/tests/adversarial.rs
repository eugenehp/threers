//! Attacks on the hard claims, with inputs chosen to sit where they would
//! break: volumes pressed against the occluder that might hide them, cameras
//! far from the origin with a depth range of seven decades, spheres all but
//! touching the near plane, meshes cut by every clip plane at once, and
//! scenes whose boxes lie exactly on the frustum's planes.

mod common;

use common::{apply, invert, m64, random_box, random_camera, to_ndc, truly_visible, Volume};
use std::collections::HashMap;
use threers_cull::{
    project_box, project_sphere, BvhError, DepthBuffer, HzbPyramid, ObjectId, Projection, SceneBvh,
    ScreenBounds,
};
use threers_math::{Box3, Frustum, Matrix4, Plane, Rng, Sphere, Vector3};

struct Camera {
    eye: Vector3,
    dir: Vector3,
    near: f32,
    view_proj: Matrix4,
}

/// A camera that may stand thousands of units from the origin, with a near
/// plane down to 2 mm and a far plane up to 50 km.
fn extreme_camera(rng: &mut Rng, aspect: f32) -> Camera {
    let far_off = if rng.chance(0.5) {
        Vector3::ZERO
    } else {
        Vector3::new(
            rng.range(-8000.0, 8000.0),
            rng.range(-8000.0, 8000.0),
            rng.range(-8000.0, 8000.0),
        )
    };
    let eye = far_off
        + Vector3::new(
            rng.range(-10.0, 10.0),
            rng.range(-10.0, 10.0),
            rng.range(-10.0, 10.0),
        );
    let mut dir = rng.on_sphere();
    if dir.y.abs() > 0.95 {
        dir = Vector3::new(0.6, 0.0, -0.8);
    }
    let view = Matrix4::look_at(eye, eye + dir * 10.0, Vector3::UP);
    let (near, projection) = if rng.chance(0.2) {
        let half = rng.range(2.0, 10.0);
        (
            0.1,
            Matrix4::orthographic(-half * aspect, half * aspect, half, -half, 0.1, 100.0),
        )
    } else {
        let near = 10f32.powf(rng.range(-2.7, -1.0));
        let far = 10f32.powf(rng.range(2.5, 4.7));
        (
            near,
            Matrix4::perspective(rng.range(0.4, 1.8), aspect, near, far),
        )
    };
    Camera {
        eye,
        dir,
        near,
        view_proj: projection.multiply(&view),
    }
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

/// f moved by n units in the last place.
fn step(mut f: f32, n: i32) -> f32 {
    for _ in 0..n.abs() {
        f = if n > 0 { f.next_up() } else { f.next_down() };
    }
    f
}

/// A small volume pressed against a face of the occluder: touching it, a
/// few units in the last place off it, or sunk a little into it.
fn hugging(rng: &mut Rng, occluder: &Box3) -> Volume {
    let lo = occluder.min.to_array();
    let hi = occluder.max.to_array();
    let k = rng.below(3);
    let outward = if rng.chance(0.5) { 1.0f32 } else { -1.0 };
    let face = if outward > 0.0 { hi[k] } else { lo[k] };
    let mut at = [0.0f32; 3];
    for j in 0..3 {
        let slack = 0.1 * (hi[j] - lo[j]);
        at[j] = rng.range(lo[j] - slack, hi[j] + slack);
    }
    let start = if rng.chance(0.6) {
        step(face, rng.below(7) as i32 - 3)
    } else {
        face + rng.range(-1e-2, 1e-2)
    };
    if rng.chance(0.5) {
        let thick = rng.range(0.0, 0.5);
        let (mut min, mut max) = (at, at);
        for j in 0..3 {
            let half = rng.range(0.01, 1.5);
            min[j] -= half;
            max[j] += half;
        }
        let end = start + outward * thick;
        min[k] = start.min(end);
        max[k] = start.max(end);
        Volume::Box(Box3::new(v3(min), v3(max)))
    } else {
        let r = rng.range(0.01, 1.5);
        at[k] = start + outward * r;
        Volume::Sphere(Sphere::new(v3(at), r))
    }
}

fn test_visible(pyramid: &HzbPyramid, view_proj: &Matrix4, volume: &Volume) -> bool {
    match volume {
        Volume::Box(b) => pyramid.box_visible(view_proj, b),
        Volume::Sphere(s) => pyramid.sphere_visible(view_proj, s),
    }
}

#[test]
fn volumes_pressed_against_their_occluder_are_never_wrongly_hidden() {
    let mut rng = Rng::new(0xA77AC);
    let sizes = [(64u32, 48u32), (61, 47), (33, 70), (97, 31)];
    let (mut volumes, mut hidden, mut culled) = (0usize, 0usize, 0usize);
    for scene in 0..160 {
        let (w, h) = sizes[scene % sizes.len()];
        let camera = extreme_camera(&mut rng, w as f32 / h as f32);
        let side = Vector3::new(
            rng.range(-3.0, 3.0),
            rng.range(-3.0, 3.0),
            rng.range(-3.0, 3.0),
        );
        let mut size = Vector3::new(
            rng.range(2.0, 15.0),
            rng.range(2.0, 15.0),
            rng.range(2.0, 15.0),
        );
        if rng.chance(0.3) {
            size.z = 0.05;
        }
        let occluder =
            Box3::from_center_and_size(camera.eye + camera.dir * rng.range(5.0, 30.0) + side, size);
        let mut depth = DepthBuffer::new(w, h).unwrap();
        depth.rasterize_box(&camera.view_proj, &occluder);
        let pyramids: Vec<HzbPyramid> =
            (0..3).map(|base| HzbPyramid::build(&depth, base)).collect();

        for i in 0..36 {
            let volume = if i % 6 == 5 {
                // Just past the near plane, where the projection is at its
                // most magnified.
                let centre = camera.eye
                    + camera.dir * (camera.near * rng.range(0.5, 4.0))
                    + rng.on_sphere() * (camera.near * rng.range(0.0, 2.0));
                let r = camera.near * rng.range(0.05, 2.0);
                if rng.chance(0.5) {
                    Volume::Sphere(Sphere::new(centre, r))
                } else {
                    Volume::Box(Box3::from_center_and_size(centre, Vector3::ONE * r))
                }
            } else {
                hugging(&mut rng, &occluder)
            };
            let truth = truly_visible(&depth, &camera.view_proj, &volume);
            volumes += 1;
            hidden += usize::from(!truth);
            for (base, pyramid) in pyramids.iter().enumerate() {
                let test = test_visible(pyramid, &camera.view_proj, &volume);
                assert!(
                    test || !truth,
                    "scene {scene}, base {base}: {volume:?} against {occluder:?} has a visible pixel and was culled"
                );
                culled += usize::from(!test && base == 0);
            }
        }
    }
    assert!(volumes >= 5000);
    // The scenes must not be ones where nothing is ever hidden or culled.
    assert!(hidden > volumes / 8, "{hidden} of {volumes} hidden");
    assert!(culled * 3 > hidden, "culled {culled} of {hidden} hidden");
}

/// The exact range of row k over row 3 across a ball, in doubles: the two
/// values whose level planes are tangent to it.
fn ratio_range64(m: &[f64; 16], k: usize, c: [f64; 3], r: f64) -> Option<(f64, f64)> {
    let a = [m[k], m[k + 4], m[k + 8]];
    let d = [m[3], m[7], m[11]];
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let n = dot(a, c) + m[k + 12];
    let w = dot(d, c) + m[15];
    let qa = w * w - r * r * dot(d, d);
    if qa <= 0.0 || w <= 0.0 {
        return None;
    }
    // Tangency of the plane (a - t d).p + (a4 - t d4) = 0:
    // (n - t w)^2 = r^2 |a - t d|^2.
    let qb = n * w - r * r * dot(a, d);
    let qc = n * n - r * r * dot(a, a);
    let disc = (qb * qb - qa * qc).max(0.0);
    Some(((qb - disc.sqrt()) / qa, (qb + disc.sqrt()) / qa))
}

#[test]
fn sphere_bounds_hold_at_the_near_plane_and_far_from_the_origin() {
    let mut rng = Rng::new(0x5F3E);
    let screen = (640.0f32, 360.0f32);
    let mut bounded = 0;
    for _ in 0..6000 {
        let camera = extreme_camera(&mut rng, screen.0 / screen.1);
        let r = 10f32.powf(rng.range(-3.0, 2.0));
        // The nearest point of the sphere is this far past the near plane,
        // as a fraction of the radius: from a millionth up.
        let clear = 10f32.powf(rng.range(-6.0, 0.5));
        let centre = camera.eye
            + camera.dir * (camera.near + r * (1.0 + clear))
            + rng.on_sphere() * (r * rng.range(0.0, 3.0));
        let sphere = Sphere::new(centre, r);
        let Projection::Bounded(b) = project_sphere(&camera.view_proj, &sphere, screen) else {
            continue;
        };
        let m = m64(&camera.view_proj);
        let c = [centre.x as f64, centre.y as f64, centre.z as f64];
        let pixel = |ndc: f64, k: usize| {
            if k == 0 {
                (ndc * 0.5 + 0.5) * screen.0 as f64
            } else {
                (0.5 - ndc * 0.5) * screen.1 as f64
            }
        };
        // The closed-form extremes in doubles.
        let (Some(x), Some(y), Some(z)) = (
            ratio_range64(&m, 0, c, r as f64),
            ratio_range64(&m, 1, c, r as f64),
            ratio_range64(&m, 2, c, r as f64),
        ) else {
            continue;
        };
        bounded += 1;
        assert!(
            b.min[0] as f64 <= pixel(x.0, 0) && pixel(x.1, 0) <= b.max[0] as f64,
            "x {:?} outside {b:?} for {sphere:?}",
            (pixel(x.0, 0), pixel(x.1, 0))
        );
        assert!(
            b.min[1] as f64 <= pixel(y.1, 1) && pixel(y.0, 1) <= b.max[1] as f64,
            "y {:?} outside {b:?} for {sphere:?}",
            (pixel(y.1, 1), pixel(y.0, 1))
        );
        assert!(
            b.min_depth as f64 <= z.0,
            "depth {} nearer than {} for {sphere:?}",
            z.0,
            b.min_depth
        );
        // And points of the sphere itself, by a route that shares nothing
        // with the closed form.
        let n = 600;
        for i in 0..n {
            let t = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let (ring, turn) = ((1.0 - t * t).sqrt(), i as f64 * 2.399963229728653);
            let p = [
                c[0] + r as f64 * ring * turn.cos(),
                c[1] + r as f64 * ring * turn.sin(),
                c[2] + r as f64 * t,
            ];
            let clip = apply(&m, [p[0], p[1], p[2], 1.0]);
            if clip[3] <= 0.0 || clip[2] < 0.0 {
                continue;
            }
            let ndc = to_ndc(&m, p);
            let (px, py) = (pixel(ndc[0], 0), pixel(ndc[1], 1));
            assert!(
                b.min[0] as f64 <= px
                    && px <= b.max[0] as f64
                    && b.min[1] as f64 <= py
                    && py <= b.max[1] as f64
                    && b.min_depth as f64 <= ndc[2],
                "({px}, {py}, {}) outside {b:?} for {sphere:?}",
                ndc[2]
            );
        }
    }
    assert!(bounded > 2000, "{bounded} bounded");
}

#[test]
fn a_tiled_plane_cut_by_the_clip_planes_has_no_cracks() {
    // A flat sheet of triangles with shared, jittered inner corners, at any
    // angle, often through the near plane and off the screen's sides. Every
    // pixel whose ray meets the sheet inside the view volume must be drawn,
    // at the sheet's depth: a crack along a shared or clipped edge would
    // leave it at 1.
    let mut rng = Rng::new(0xC4AC);
    let (w, h) = (53u32, 41u32);
    const N: usize = 5;
    let (mut covered, mut open) = (0usize, 0usize);
    for _ in 0..500 {
        let (_, view_proj) = random_camera(&mut rng, 10.0, w as f32 / h as f32);
        let m = m64(&view_proj);
        let inverse = invert(&m);
        let origin = random_box(&mut rng, 10.0, 0.0).min;
        let u = rng.on_sphere();
        let v = rng.on_sphere().cross(u);
        if v.length() < 0.2 {
            continue;
        }
        let v = v.normalize();
        let cell = rng.range(1.0, 5.0);
        let mut positions = Vec::new();
        for j in 0..=N {
            for i in 0..=N {
                let inner = i > 0 && i < N && j > 0 && j < N;
                let jitter = |rng: &mut Rng| if inner { rng.range(-0.35, 0.35) } else { 0.0 };
                let (a, b) = (i as f32 + jitter(&mut rng), j as f32 + jitter(&mut rng));
                positions.push(origin + u * (a * cell) + v * (b * cell));
            }
        }
        let mut indices = Vec::new();
        for j in 0..N {
            for i in 0..N {
                let at = |i: usize, j: usize| (j * (N + 1) + i) as u32;
                let (p00, p10, p01, p11) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
                if rng.chance(0.5) {
                    indices.extend([p00, p10, p11, p00, p11, p01]);
                } else {
                    indices.extend([p10, p11, p01, p10, p01, p00]);
                }
            }
        }
        let mut target = DepthBuffer::new(w, h).unwrap();
        target
            .rasterize_triangles(&view_proj, &positions, &indices)
            .unwrap();

        let f = |p: Vector3| [p.x as f64, p.y as f64, p.z as f64];
        let (o, u, v) = (f(origin), f(u), f(v));
        let normal = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        // The sheet's depth along the ray through a point of the screen:
        // None where the ray misses it, Err where it is too close to call.
        let sheet = |px: f64, py: f64| -> Result<Option<f64>, ()> {
            let (nx, ny) = (px / w as f64 * 2.0 - 1.0, 1.0 - py / h as f64 * 2.0);
            let unproject = |z: f64| {
                let p = apply(&inverse, [nx, ny, z, 1.0]);
                [p[0] / p[3], p[1] / p[3], p[2] / p[3]]
            };
            let (near, far) = (unproject(0.0), unproject(1.0));
            let d = [far[0] - near[0], far[1] - near[1], far[2] - near[2]];
            let denom = dot(normal, d);
            let length = dot(d, d).sqrt();
            // Rays within a third of a degree of the sheet: its depth
            // changes too fast across a pixel to say anything.
            if denom.abs() < 5e-3 * length {
                return Err(());
            }
            let t = dot(normal, [o[0] - near[0], o[1] - near[1], o[2] - near[2]]) / denom;
            if !(0.0..=1.0).contains(&t) {
                return Ok(None);
            }
            let hit = [near[0] + d[0] * t, near[1] + d[1] * t, near[2] + d[2] * t];
            let rel = [hit[0] - o[0], hit[1] - o[1], hit[2] - o[2]];
            let (a, b) = (dot(rel, u) / cell as f64, dot(rel, v) / cell as f64);
            if a < 0.0 || a > N as f64 || b < 0.0 || b > N as f64 {
                return Ok(None);
            }
            Ok(Some(to_ndc(&m, hit)[2]))
        };
        for y in 0..h {
            for x in 0..w {
                let samples: Vec<Result<Option<f64>, ()>> = [
                    (0.0, 0.0),
                    (-1.0, -1.0),
                    (1.0, -1.0),
                    (-1.0, 1.0),
                    (1.0, 1.0),
                ]
                .iter()
                .map(|(dx, dy)| sheet(x as f64 + 0.5 + dx / 64.0, y as f64 + 0.5 + dy / 64.0))
                .collect();
                if samples.iter().any(|s| s.is_err()) {
                    continue;
                }
                let samples: Vec<Option<f64>> = samples.into_iter().map(|s| s.unwrap()).collect();
                let got = target.get(x, y).unwrap() as f64;
                if samples.iter().all(|s| s.is_some()) {
                    let depths: Vec<f64> = samples.iter().map(|s| s.unwrap()).collect();
                    let spread = depths
                        .iter()
                        .map(|d| (d - depths[0]).abs())
                        .fold(0.0, f64::max);
                    assert!(
                        (got - depths[0]).abs() <= spread + 1e-6,
                        "depth {got}, the sheet is at {} at ({x}, {y})",
                        depths[0]
                    );
                    covered += 1;
                } else if samples.iter().all(|s| s.is_none()) {
                    assert_eq!(got, 1.0, "({x}, {y}) is off the sheet");
                    open += 1;
                }
            }
        }
    }
    assert!(
        covered > 50_000 && open > 100_000,
        "{covered} covered, {open} open"
    );
}

fn lattice_box(rng: &mut Rng) -> Box3 {
    // Whole-number corners in a small range, often flat or a single point:
    // boxes that land exactly on each other and on the frustum's planes.
    let mut min = [0.0f32; 3];
    let mut max = [0.0f32; 3];
    for k in 0..3 {
        let a = rng.below(13) as f32 - 6.0;
        min[k] = a;
        max[k] = a + rng.below(4) as f32;
    }
    Box3::new(v3(min), v3(max))
}

fn lattice_frustum(rng: &mut Rng) -> Frustum {
    match rng.below(3) {
        // An axis-aligned slab region with whole-number planes, some with
        // a zero in the normal's sign test (negative zero included).
        0 => {
            let mut planes = [Plane::new(Vector3::ZERO, 0.0); 6];
            for k in 0..3 {
                let lo = rng.below(9) as f32 - 5.0;
                let hi = lo + rng.below(5) as f32;
                let mut n = [if rng.chance(0.5) { 0.0 } else { -0.0f32 }; 3];
                n[k] = 1.0;
                planes[2 * k] = Plane::new(v3(n), -lo);
                n[k] = -1.0;
                planes[2 * k + 1] = Plane::new(v3(n), hi);
            }
            Frustum::new(planes)
        }
        1 => {
            let half = 1.0 + rng.below(5) as f32;
            let view = Matrix4::look_at(Vector3::new(0.0, 0.0, 8.0), Vector3::ZERO, Vector3::UP);
            Frustum::from_projection_matrix(
                &Matrix4::orthographic(-half, half, half, -half, 2.0, 12.0).multiply(&view),
            )
        }
        _ => {
            let (_, view_proj) = random_camera(rng, 8.0, 1.5);
            Frustum::from_projection_matrix(&view_proj)
        }
    }
}

#[test]
fn a_long_history_of_edits_on_a_lattice_never_changes_a_query() {
    let mut rng = Rng::new(0xB7B);
    for round in 0..12 {
        let start: Vec<Box3> = (0..rng.below(60)).map(|_| lattice_box(&mut rng)).collect();
        let mut tree = SceneBvh::build(&start).unwrap();
        let mut truth: HashMap<ObjectId, Box3> = tree.iter().collect();
        assert_eq!(truth.len(), start.len());
        let mut dead: Vec<ObjectId> = Vec::new();
        for op in 0..700 {
            let live: Vec<ObjectId> = {
                let mut ids: Vec<ObjectId> = truth.keys().copied().collect();
                ids.sort();
                ids
            };
            let pick = |rng: &mut Rng| live[rng.below(live.len())];
            match rng.below(if live.is_empty() { 1 } else { 7 }) {
                0 | 5 => {
                    let b = lattice_box(&mut rng);
                    let id = tree.insert(b).unwrap();
                    assert!(truth.insert(id, b).is_none(), "an id was handed out twice");
                }
                1 => {
                    let id = pick(&mut rng);
                    assert_eq!(tree.remove(id).unwrap(), truth.remove(&id).unwrap());
                    dead.push(id);
                }
                2 => {
                    let (id, b) = (pick(&mut rng), lattice_box(&mut rng));
                    tree.refit_object(id, b).unwrap();
                    truth.insert(id, b);
                }
                3 => {
                    let (id, b) = (pick(&mut rng), lattice_box(&mut rng));
                    tree.reinsert(id, b).unwrap();
                    truth.insert(id, b);
                }
                4 => {
                    let updates: Vec<(ObjectId, Box3)> = (0..1 + rng.below(8))
                        .map(|_| (pick(&mut rng), lattice_box(&mut rng)))
                        .collect();
                    tree.refit_many(&updates).unwrap();
                    for (id, b) in updates {
                        truth.insert(id, b);
                    }
                }
                _ => tree.rebuild(),
            }
            // Ids of removed objects stay dead, whoever has their slot now.
            if let Some(&id) = dead.last() {
                assert!(!tree.contains(id));
                assert_eq!(
                    tree.refit_object(id, lattice_box(&mut rng)),
                    Err(BvhError::StaleId)
                );
                assert_eq!(tree.remove(id), Err(BvhError::StaleId));
            }
            if op % 5 != 0 {
                continue;
            }
            tree.validate()
                .unwrap_or_else(|e| panic!("round {round}, op {op}: {e}"));
            assert_eq!(tree.len(), truth.len());
            let mut listed: Vec<(ObjectId, Box3)> = tree.iter().collect();
            listed.sort_by_key(|e| e.0);
            let mut expected: Vec<(ObjectId, Box3)> = truth.iter().map(|(k, v)| (*k, *v)).collect();
            expected.sort_by_key(|e| e.0);
            assert_eq!(listed, expected);
            for _ in 0..4 {
                let frustum = lattice_frustum(&mut rng);
                let mut got = Vec::new();
                tree.query_frustum(&frustum, &mut got);
                got.sort();
                let mut want: Vec<ObjectId> = truth
                    .iter()
                    .filter(|(_, b)| frustum.intersects_box(b))
                    .map(|(id, _)| *id)
                    .collect();
                want.sort();
                assert_eq!(got, want, "round {round}, op {op}");

                let volume = lattice_box(&mut rng);
                let mut got = Vec::new();
                tree.query_box(&volume, &mut got);
                got.sort();
                let mut want: Vec<ObjectId> = truth
                    .iter()
                    .filter(|(_, b)| volume.intersects_box(b))
                    .map(|(id, _)| *id)
                    .collect();
                want.sort();
                assert_eq!(got, want, "round {round}, op {op}");
            }
        }
    }
}

#[test]
fn nothing_reaching_past_the_near_plane_is_called_clipped() {
    // Boxes and spheres whose farthest point is within a few units in the
    // last place of the near plane, either side. "Clipped" drops the object
    // outright, so it may only be said when, by the matrix's own numbers
    // worked in doubles, no point of the volume is at or past the plane.
    let mut rng = Rng::new(0x9EA2);
    let screen = (320.0f32, 200.0f32);
    let (mut clipped, mut kept) = (0, 0);
    for _ in 0..40_000 {
        let camera = extreme_camera(&mut rng, 1.6);
        let m = m64(&camera.view_proj);
        let z_of = |p: [f64; 3]| apply(&m, [p[0], p[1], p[2], 1.0])[2];
        // A point on the near plane, then a volume that ends there.
        let on_plane = camera.eye
            + camera.dir * camera.near
            + rng.on_sphere() * (camera.near * rng.range(0.0, 3.0));
        let nudge = |rng: &mut Rng, f: f32| step(f, rng.below(9) as i32 - 4);
        if rng.chance(0.5) {
            // The corner furthest along the view direction is the point.
            let size = [
                rng.range(0.0, 2.0),
                rng.range(0.0, 2.0),
                rng.range(0.0, 2.0),
            ];
            let (at, dir) = (on_plane.to_array(), camera.dir.to_array());
            let (mut min, mut max) = ([0.0f32; 3], [0.0f32; 3]);
            for k in 0..3 {
                let end = nudge(&mut rng, at[k]);
                if dir[k] > 0.0 {
                    (min[k], max[k]) = (end - size[k], end);
                } else {
                    (min[k], max[k]) = (end, end + size[k]);
                }
            }
            let b = Box3::new(v3(min), v3(max));
            if b.is_empty() {
                continue;
            }
            let farthest = (0..8)
                .map(|i| {
                    z_of(std::array::from_fn(|k| {
                        (if i >> k & 1 != 0 { max[k] } else { min[k] }) as f64
                    }))
                })
                .fold(f64::NEG_INFINITY, f64::max);
            if project_box(&camera.view_proj, &b, screen) == Projection::Clipped {
                clipped += 1;
                assert!(
                    farthest < 0.0,
                    "{b:?} reaches clip z {farthest} and was clipped"
                );
            } else {
                kept += 1;
            }
        } else {
            let r = 10f32.powf(rng.range(-3.0, 1.0));
            let centre = on_plane - camera.dir * r;
            let centre = v3(centre.to_array().map(|f| nudge(&mut rng, f)));
            let row = [m[2], m[6], m[10]];
            let length = (row[0] * row[0] + row[1] * row[1] + row[2] * row[2]).sqrt();
            let farthest =
                z_of([centre.x as f64, centre.y as f64, centre.z as f64]) + r as f64 * length;
            let sphere = Sphere::new(centre, r);
            if project_sphere(&camera.view_proj, &sphere, screen) == Projection::Clipped {
                clipped += 1;
                assert!(
                    farthest < 0.0,
                    "{sphere:?} reaches clip z {farthest} and was clipped"
                );
            } else {
                kept += 1;
            }
        }
    }
    assert!(
        clipped > 2000 && kept > 2000,
        "{clipped} clipped, {kept} kept"
    );
}

/// The shader's occluded(), line for line, reading the mips of a texture
/// as a GPU holds them. A read outside a mip, or outside the part of it the
/// level's own texels fill, fails the test.
fn shader_occluded(pyramid: &HzbPyramid, mips: &[(u32, u32, Vec<f32>)], p: &ScreenBounds) -> bool {
    let size = pyramid.screen_size();
    let size = [size.0 as f32, size.1 as f32];
    if !(p.min[0] <= p.max[0] && p.min[1] <= p.max[1]) {
        return false;
    }
    if p.max[0] < 0.0 || p.max[1] < 0.0 || p.min[0] >= size[0] || p.min[1] >= size[1] {
        return true;
    }
    let lo: [u32; 2] = std::array::from_fn(|k| p.min[k].floor().clamp(0.0, size[k] - 1.0) as u32);
    let hi: [u32; 2] = std::array::from_fn(|k| p.max[k].floor().clamp(0.0, size[k] - 1.0) as u32);
    let base = pyramid.base_level();
    let top = base + mips.len() as u32 - 1;
    let mut level = base;
    loop {
        let span = [
            (hi[0] >> level) - (lo[0] >> level),
            (hi[1] >> level) - (lo[1] >> level),
        ];
        if level >= top || (span[0] <= 1 && span[1] <= 1) {
            break;
        }
        level += 1;
    }
    let (t0, t1) = (
        [lo[0] >> level, lo[1] >> level],
        [hi[0] >> level, hi[1] >> level],
    );
    if t1[0] - t0[0] > 1 || t1[1] - t0[1] > 1 {
        return false;
    }
    let mip = level - base;
    let (width, height, texels) = &mips[mip as usize];
    let (own_width, own_height, _) = pyramid.level(mip).unwrap();
    let load = |x: u32, y: u32| {
        assert!(x < *width && y < *height, "a read outside mip {mip}");
        assert!(
            x < own_width && y < own_height,
            "a read of padding in mip {mip}"
        );
        texels[(y * width + x) as usize]
    };
    let farthest = load(t0[0], t0[1])
        .max(load(t1[0], t0[1]))
        .max(load(t0[0], t1[1]))
        .max(load(t1[0], t1[1]));
    p.min_depth > farthest
}

#[test]
fn the_pyramid_fits_a_texture_mip_chain_and_reads_the_same_from_it() {
    let mut rng = Rng::new(0x71F);
    for (w, h) in [
        (1u32, 1u32),
        (3, 1),
        (45, 23),
        (61, 47),
        (64, 64),
        (100, 7),
        (129, 257),
        (640, 360),
    ] {
        let mut depth = DepthBuffer::new(w, h).unwrap();
        let (_, view_proj) = random_camera(&mut rng, 10.0, w as f32 / h as f32);
        for _ in 0..10 {
            depth.rasterize_box(&view_proj, &random_box(&mut rng, 10.0, 8.0));
        }
        for base in [0u32, 1, 2, 5] {
            let pyramid = HzbPyramid::build(&depth, base);
            let (tw, th) = pyramid.texture_size();
            let (lw, lh, _) = pyramid.level(0).unwrap();
            assert!(tw.is_power_of_two() && th.is_power_of_two());
            assert!(tw >= lw && tw < 2 * lw && th >= lh && th < 2 * lh);
            // A texture's full chain: 1 + floor(log2(longest side)) mips,
            // mip k being max(1, side >> k) on each side.
            let full_chain = 32 - tw.max(th).leading_zeros();
            assert_eq!(pyramid.level_count(), full_chain);
            assert!(pyramid.texture_level(full_chain).is_none());
            let mips: Vec<(u32, u32, Vec<f32>)> = (0..full_chain)
                .map(|k| pyramid.texture_level(k).unwrap())
                .collect();
            for (k, (mw, mh, texels)) in mips.iter().enumerate() {
                assert_eq!((*mw, *mh), ((tw >> k).max(1), (th >> k).max(1)));
                assert_eq!(texels.len(), (mw * mh) as usize);
                let (ow, oh, own) = pyramid.level(k as u32).unwrap();
                for y in 0..*mh {
                    for x in 0..*mw {
                        let expected = if x < ow && y < oh {
                            own[(y * ow + x) as usize]
                        } else {
                            1.0
                        };
                        assert_eq!(texels[(y * mw + x) as usize], expected);
                    }
                }
            }
            // The shader's walk over that texture gives the CPU's answer.
            for _ in 0..3000 {
                let x = rng.range(-0.3, 1.3) * w as f32;
                let y = rng.range(-0.3, 1.3) * h as f32;
                let scale = if rng.chance(0.5) {
                    4.0
                } else {
                    w.max(h) as f32 * 1.5
                };
                let bounds = ScreenBounds {
                    min: [x, y],
                    max: [x + rng.range(0.0, scale), y + rng.range(0.0, scale)],
                    min_depth: rng.range(0.0, 1.05),
                };
                assert_eq!(
                    shader_occluded(&pyramid, &mips, &bounds),
                    !pyramid.rect_visible(&bounds),
                    "{bounds:?} on {w}x{h} from level {base}"
                );
            }
        }
    }
}
