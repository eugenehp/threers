//! The geometry classes whose three.js constructors call back into page code
//! (`ParametricGeometry`'s surface function, `ExtrudeGeometry`'s custom
//! `UVGenerator`) or compute their parameters in JS (`RoundedBoxGeometry`):
//! what is decided around those calls, so the glue only makes them.

use crate::three_shim::math::{js_max, v3_cross, vec_normalize, Vec3};

/// three.js r165 `ParametricGeometry`'s finite-difference step.
pub const PARAMETRIC_EPS: f64 = 0.00001;

/// The `(u, v)` grid `ParametricGeometry` samples: rows of `slices + 1` from
/// `v = 0`, counted in doubles as three.js's loops count.
fn parametric_grid(slices: f64, stacks: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut i = 0.0;
    while i <= stacks {
        let mut j = 0.0;
        while j <= slices {
            out.push((j / slices, i / stacks));
            j += 1.0;
        }
        i += 1.0;
    }
    out
}

/// The step from `x` three.js takes for a difference: back when it stays in
/// range, else forward (and whether it went back).
fn parametric_step(x: f64) -> (f64, bool) {
    if x - PARAMETRIC_EPS >= 0.0 {
        (x - PARAMETRIC_EPS, true)
    } else {
        (x + PARAMETRIC_EPS, false)
    }
}

/// The `func(u, v, target)` calls `ParametricGeometry` makes, in its order:
/// per vertex the point, its `u` neighbour and its `v` neighbour. Every `u`,
/// then every `v`, then every call's target: three.js r165 writes the point
/// into `p0` (0) and both neighbours into `p1` (1), so a `func` that leaves a
/// component alone sees what was last written to that vector.
pub fn parametric_samples(slices: f64, stacks: f64) -> Vec<f64> {
    let grid = parametric_grid(slices, stacks);
    let mut us = Vec::with_capacity(grid.len() * 9);
    let mut vs = Vec::with_capacity(grid.len() * 3);
    for (u, v) in grid {
        us.extend([u, parametric_step(u).0, u]);
        vs.extend([v, v, parametric_step(v).0]);
    }
    let targets = us.len() / 3;
    us.extend(vs);
    us.extend([0.0, 1.0, 1.0].repeat(targets));
    us
}

/// `ParametricGeometry`'s buffers, as three.js stores them.
#[derive(Debug, Clone, PartialEq)]
pub struct Parametric {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Vec<f32>,
    pub index: Vec<u32>,
}

/// three.js r165 `ParametricGeometry` from the points `func` gave for
/// [`parametric_samples`] (xyz each, in that order): positions, normals by
/// the cross product of the differences, uvs and the two triangles a quad.
pub fn parametric(points: &[f64], slices: f64, stacks: f64) -> Parametric {
    let point = |k: usize| -> Vec3 {
        std::array::from_fn(|c| points.get(k * 3 + c).copied().unwrap_or(0.0))
    };
    let diff = |back: bool, p0: Vec3, p1: Vec3| -> Vec3 {
        let (a, b) = if back { (p0, p1) } else { (p1, p0) };
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    };
    let grid = parametric_grid(slices, stacks);
    let mut out = Parametric {
        positions: vec![],
        normals: vec![],
        uvs: vec![],
        index: vec![],
    };
    for (n, &(u, v)) in grid.iter().enumerate() {
        let p0 = point(n * 3);
        let pu = diff(parametric_step(u).1, p0, point(n * 3 + 1));
        let pv = diff(parametric_step(v).1, p0, point(n * 3 + 2));
        let normal = vec_normalize(v3_cross(pu, pv));
        out.positions.extend(p0.map(|x| x as f32));
        out.normals.extend(normal.map(|x| x as f32));
        out.uvs.extend([u as f32, v as f32]);
    }
    let slice_count = slices + 1.0;
    let mut i = 0.0;
    while i < stacks {
        let mut j = 0.0;
        while j < slices {
            let a = i * slice_count + j;
            let b = i * slice_count + j + 1.0;
            let c = (i + 1.0) * slice_count + j + 1.0;
            let d = (i + 1.0) * slice_count + j;
            out.index.extend([a, b, d, b, c, d].map(|x| x as u32));
            j += 1.0;
        }
        i += 1.0;
    }
    out
}

/// three.js r165 `ParametricGeometry`'s default surface's `z`.
pub fn parametric_default_z(u: f64, v: f64) -> f64 {
    u.cos() * v.sin()
}

/// How `_extrudeCustomUVs` replays three.js's `UVGenerator` calls over an
/// `ExtrudeGeometry`'s faces (`faceKinds`: 3 a cap triangle, else a side
/// quad of 6 vertices). Seven planes of one entry a face — the floats of
/// `verticesArray` when the face's call is made; its vertex arguments `a`,
/// `b`, `c`, `d` (`d` 0 for a cap); the range of the picks for it — then
/// the picks: which of the call's returned UVs go out, in order.
pub fn extrude_uv_plan(face_kinds: &[u8]) -> Vec<u32> {
    let n = face_kinds.len();
    let mut planes = vec![0u32; n * 7];
    let mut picks: Vec<u32> = Vec::new();
    let mut vertex = 0u32;
    for (f, &kind) in face_kinds.iter().enumerate() {
        let (args, order, count): ([u32; 4], &[u32], u32) = if kind == 3 {
            ([vertex, vertex + 1, vertex + 2, 0], &[0, 1, 2], 3)
        } else {
            (
                [vertex, vertex + 3, vertex + 4, vertex + 5],
                &[0, 1, 3, 1, 2, 3],
                6,
            )
        };
        vertex += count;
        let start = picks.len() as u32;
        picks.extend_from_slice(order);
        let row = [
            vertex * 3,
            args[0],
            args[1],
            args[2],
            args[3],
            start,
            picks.len() as u32,
        ];
        for (p, value) in row.into_iter().enumerate() {
            planes[p * n + f] = value;
        }
    }
    planes.extend(picks);
    planes
}

/// three.js r165 `RoundedBoxGeometry`'s box divisions: `segments * 2 + 1`.
pub fn rounded_box_divisions(segments: f64) -> f64 {
    segments * 2.0 + 1.0
}

/// The segment count the rounded box is built with: `max(0, floor(n))`.
pub fn rounded_box_segments(segments: f64) -> f64 {
    js_max(0.0, segments.floor())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// three.js r165 `new ParametricGeometry(func, 2, 1)` with
    /// `func = (u, v, t) => t.set(u, v, u * v)`; buffers printed from it.
    #[test]
    fn parametric_matches_three_r165() {
        let samples = parametric_samples(2.0, 1.0);
        let n = samples.len() / 3;
        let (us, vs) = (&samples[..n], &samples[n..2 * n]);
        assert_eq!(us.len(), 18);
        assert_eq!(&us[..6], &[0.0, 0.00001, 0.0, 0.5, 0.49999, 0.5]);
        assert_eq!(&vs[..3], &[0.0, 0.0, 0.00001]);
        assert_eq!(&vs[9..12], &[1.0, 1.0, 0.99999]);
        let points: Vec<f64> = us
            .iter()
            .zip(vs)
            .flat_map(|(&u, &v)| [u, v, u * v])
            .collect();
        let g = parametric(&points, 2.0, 1.0);
        assert_eq!(g.index, vec![0, 1, 3, 1, 4, 3, 1, 2, 4, 2, 5, 4]);
        assert_eq!(
            g.uvs,
            vec![0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0, 1.0, 0.5, 1.0, 1.0, 1.0]
        );
        assert_eq!(
            g.positions,
            vec![
                0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.5, 1.0, 0.5, 1.0,
                1.0, 1.0
            ]
        );
        #[rustfmt::skip]
        let normals: [f32; 18] = [
            0.0, 0.0, 1.0, 0.0, -0.4472135901451111, 0.8944271802902222,
            0.0, -0.7071067690849304, 0.7071067690849304, -0.7071067690849304, 0.0, 0.7071067690849304,
            -0.6666666865348816, -0.3333333432674408, 0.6666666865348816,
            -0.5773502588272095, -0.5773502588272095, 0.5773502588272095,
        ];
        assert_eq!(g.normals, normals);
    }

    /// three.js r165 `new ParametricGeometry(func, 2, 1)` with a `func` that
    /// sets only x and y, from the y already in its target:
    /// `(u, v, t) => { t.x = u + t.y; t.y = v; }`. The point goes to `p0`, the
    /// neighbours to `p1`; one shared vector gives other normals.
    #[test]
    fn parametric_keeps_three_r165s_two_targets() {
        let samples = parametric_samples(2.0, 1.0);
        let n = samples.len() / 3;
        let (us, vs, targets) = (&samples[..n], &samples[n..2 * n], &samples[2 * n..]);
        assert_eq!(&targets[..6], &[0.0, 1.0, 1.0, 0.0, 1.0, 1.0]);
        let run = |shared: bool| {
            let mut p = [[0.0f64; 3]; 2];
            let mut points = Vec::new();
            for i in 0..n {
                let t = &mut p[if shared { 0 } else { targets[i] as usize }];
                t[0] = us[i] + t[1];
                t[1] = vs[i];
                points.extend(*t);
            }
            parametric(&points, 2.0, 1.0)
        };
        let g = run(false);
        assert_eq!(
            g.positions,
            vec![
                0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.5, 1.0, 0.0, 2.0,
                1.0, 0.0
            ]
        );
        #[rustfmt::skip]
        let normals: [f32; 18] = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
        let bits = |n: &[f32]| n.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&g.normals), bits(&normals));
        assert_ne!(run(true).normals, normals);
    }

    /// three.js r165 `ExtrudeGeometry`: a cap triangle calls
    /// `generateTopUV(…, n, n + 1, n + 2)` with `3(n + 3)` floats built and
    /// a side quad `generateSideWallUV(…, n, n + 3, n + 4, n + 5)` with
    /// `3(n + 6)`.
    #[test]
    fn extrude_uv_plan_follows_three_r165_calls() {
        let plan = extrude_uv_plan(&[3, 3, 6]);
        let n = 3;
        let plane = |p: usize| &plan[p * n..p * n + n];
        assert_eq!(plane(0), &[9, 18, 36]);
        assert_eq!(plane(1), &[0, 3, 6]);
        assert_eq!(plane(2), &[1, 4, 9]);
        assert_eq!(plane(3), &[2, 5, 10]);
        assert_eq!(plane(4), &[0, 0, 11]);
        assert_eq!(plane(5), &[0, 3, 6]);
        assert_eq!(plane(6), &[3, 6, 12]);
        assert_eq!(&plan[7 * n..], &[0, 1, 2, 0, 1, 2, 0, 1, 3, 1, 2, 3]);
        assert!(extrude_uv_plan(&[]).is_empty());
    }

    /// three.js r165 `new RoundedBoxGeometry(1, 1, 1, 2)`: a 5 × 5 × 5 box.
    #[test]
    fn rounded_box_counts_match_three_r165() {
        assert_eq!(rounded_box_divisions(2.0), 5.0);
        assert_eq!(rounded_box_divisions(1.5), 4.0);
        assert_eq!(rounded_box_segments(2.7), 2.0);
        assert_eq!(rounded_box_segments(-1.0), 0.0);
    }
}
