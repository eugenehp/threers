//! Skins (`skin_*`): meshes whose vertices follow bodies' poses, drawn and
//! not simulated. Their vertices and normals for a state, as
//! `mjv_updateActiveSkin` makes them, in single precision as MuJoCo's scene
//! holds them.

use super::math::*;
use super::model::{Model, Skin};
use super::Data;

/// The skin's vertices and unit normals where the bones' bodies are.
pub fn vertices(m: &Model, d: &Data, s: &Skin) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
    let _ = m;
    let n = s.vert.len();
    let mut vert = vec![[0.0f32; 3]; n];
    let mut normal = vec![[0.0f32; 3]; n];
    for b in &s.bones {
        let bindpos = b.bindpos.map(|x| x as f64);
        let bq = b.bindquat.map(|x| x as f64);
        let quat = quat_mul(d.xquat[b.body], [bq[0], -bq[1], -bq[2], -bq[3]]);
        let rotate = quat_to_mat(quat);
        let translate = sub(d.xpos[b.body], mat_vec(&rotate, bindpos));
        for (&vid, &w) in b.vertid.iter().zip(&b.vertweight) {
            let pos = s.vert[vid].map(|x| x as f64);
            let p1 = add(mat_vec(&rotate, pos), translate);
            for k in 0..3 {
                vert[vid][k] += w * p1[k] as f32;
            }
        }
    }
    for f in &s.face {
        let e = |a: usize, r: usize| (vert[f[a]][r] - vert[f[0]][r]) as f64;
        let v01 = [e(1, 0), e(1, 1), e(1, 2)];
        let v02 = [e(2, 0), e(2, 1), e(2, 2)];
        let nrm = cross(v01, v02);
        for &v in f {
            for t in 0..3 {
                normal[v][t] = (normal[v][t] as f64 + nrm[t]) as f32;
            }
        }
    }
    for nv in normal.iter_mut() {
        let sq = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt();
        let scl = (1.0 / MINVAL.max(sq as f64)) as f32;
        for c in nv.iter_mut() {
            *c *= scl;
        }
    }
    if s.inflate != 0.0 {
        for (v, nv) in vert.iter_mut().zip(&normal) {
            for k in 0..3 {
                v[k] += s.inflate * nv[k];
            }
        }
    }
    (vert, normal)
}
