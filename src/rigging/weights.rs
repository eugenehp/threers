//! How much each point of a skin follows each bone.
//!
//! Baran and Popović's bone heat (Pinocchio, 2007): each point is held at the
//! warmth of the bone nearest to it, as strongly as the bone is near, and the
//! skin carries warmth between points.

use super::{add, cross, dot, norm, scale, sub, unit, Skin, V3};
use crate::geometries::quad_remesh::Tree;
use crate::utils::parallel::{par_map_range, par_map_range_coarse};
use crate::utils::sparse::Symmetric;

/// For each point, the joints it follows and by how much, adding up to one.
pub(super) fn heat(skin: &Skin, bones: &[(usize, V3, V3)], joints: usize) -> Vec<Vec<(u32, f32)>> {
    let n = skin.points.len();
    let tree = Tree::new(skin.corners());
    let mut normal = vec![[0.0; 3]; n];
    let mut area = vec![0.0; n];
    let mut entries = Vec::with_capacity(skin.triangles.len() * 3);
    let mut diagonal = vec![0.0; n];
    for t in &skin.triangles {
        let p = t.map(|i| skin.points[i]);
        let across = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        let twice = norm(across);
        for k in 0..3 {
            normal[t[k]] = add(normal[t[k]], across);
            area[t[k]] += twice / 6.0;
            let (i, j) = (t[(k + 1) % 3], t[(k + 2) % 3]);
            let (a, b) = (sub(p[(k + 1) % 3], p[k]), sub(p[(k + 2) % 3], p[k]));
            let w = (0.5 * dot(a, b) / twice.max(1e-300)).clamp(1e-3, 1e3);
            diagonal[i] += w;
            diagonal[j] += w;
            entries.push((i as u32, j as u32, -w));
        }
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &skin.points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = norm(sub(hi, lo)).max(1e-300);

    // The nearest bones of each point, how far, and whether it sees them from
    // inside.
    let near: Vec<(Vec<usize>, f64, bool)> = par_map_range(n, |i| {
        let p = skin.points[i];
        let feet: Vec<V3> = bones.iter().map(|b| foot(p, b.1, b.2)).collect();
        let off: Vec<f64> = feet.iter().map(|q| norm(sub(*q, p))).collect();
        let least = off.iter().copied().fold(f64::MAX, f64::min);
        let out = unit(normal[i]);
        let inside = sub(p, scale(out, 1e-4 * size));
        let sees = |b: usize| {
            let way = sub(feet[b], p);
            dot(way, out) <= 0.2 * off[b] && tree.first(inside, feet[b]).is_none()
        };
        // Of those about as near, the ones it sees; and else the nearest it
        // sees anywhere near.
        let mut order: Vec<usize> = (0..bones.len()).collect();
        order.sort_by(|a, b| off[*a].total_cmp(&off[*b]));
        let first = order
            .iter()
            .copied()
            .take_while(|&b| off[b] <= 3.0 * least + 0.02 * size)
            .find(|&b| sees(b));
        match first {
            Some(f) => {
                let like = |&b: &usize| off[b] <= off[f] * 1.0001 + 1e-9 * size;
                let all = order.iter().copied().filter(like).filter(|&b| sees(b));
                (all.collect(), off[f], true)
            }
            None => (vec![order[0]], least, false),
        }
    });

    // A piece that no point of sees a bone has to take what is nearest.
    let mut piece: Vec<usize> = (0..n).collect();
    fn root(piece: &mut [usize], mut i: usize) -> usize {
        while piece[i] != i {
            piece[i] = piece[piece[i]];
            i = piece[i];
        }
        i
    }
    for t in &skin.triangles {
        for k in 1..3 {
            let (a, b) = (root(&mut piece, t[0]), root(&mut piece, t[k]));
            piece[b] = a;
        }
    }
    let roots: Vec<usize> = (0..n).map(|i| root(&mut piece, i)).collect();
    let mut lit = vec![false; n];
    for i in 0..n {
        lit[roots[i]] |= near[i].2;
    }
    let mut pull = vec![0.0; n];
    for i in 0..n {
        let (_, far, seen) = &near[i];
        if *seen || !lit[roots[i]] {
            pull[i] = area[i].max(1e-12 * size * size) / far.max(1e-4 * size).powi(2);
            diagonal[i] += pull[i];
        }
        diagonal[i] = diagonal[i].max(1e-300);
    }
    let matrix = Symmetric::new(diagonal, &entries);
    let each: Vec<Vec<f64>> = par_map_range_coarse(joints, |j| {
        let mut b = vec![0.0; n];
        let mut any = false;
        for i in 0..n {
            let all = &near[i].0;
            let own = all.iter().filter(|&&b| bones[b].0 == j).count();
            if own > 0 && pull[i] > 0.0 {
                b[i] = pull[i] * own as f64 / all.len() as f64;
                any = true;
            }
        }
        let mut x = vec![0.0; n];
        if any {
            matrix.solve(&b, &mut x, 1e-7, 2000);
        }
        x
    });
    (0..n)
        .map(|i| {
            let all = each.iter().enumerate();
            let all = all.map(|(j, x)| (j as u32, x[i] as f32));
            all.filter(|w| w.1 > 1e-3).collect()
        })
        .collect()
}

/// The nearest point of a bone.
fn foot(p: V3, a: V3, b: V3) -> V3 {
    let d = sub(b, a);
    let l = dot(d, d);
    let t = if l > 0.0 {
        (dot(sub(p, a), d) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    add(a, scale(d, t))
}
