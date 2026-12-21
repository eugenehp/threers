//! `<compiler fusestatic="true">` (`mjCModel::FuseStatic`): each body with
//! no joints that nothing refers to becomes a frame in its parent, holding
//! what it held in the same coordinates — its geoms, sites, cameras and
//! lights, and its children, which take its place among the parent's. Its
//! mass joins the parent's (but the world's), as the compiler had both.
//!
//! The model is compiled once unfused for the bodies' compiled inertias,
//! fused here, and compiled again.

use super::math::*;
use super::model::{frame_child, pose64, Model};
use threers::loaders::robot::{GeomExact, Inertial, InertialExact, RobotModel, SensorKind};
use threers::math::Vector3;

/// A body's compiled frame and inertial, in its parent's frame.
#[derive(Clone, Copy)]
struct Compiled {
    pos: V3,
    quat: Q4,
    mass: f64,
    ipos: V3,
    iquat: Q4,
    inertia: V3,
}

/// `mjCBody::AccumulateInertia`: `other`'s inertial joined to `this`'s.
fn accumulate(this: &Compiled, other: &Compiled) -> Result<(f64, V3, Q4, V3), String> {
    let (oipos, oiquat) = frame_child((other.pos, other.quat), (other.ipos, other.iquat));
    let mass = [this.mass, other.mass];
    let inertia = [this.inertia, other.inertia];
    let ipos = [this.ipos, oipos];
    let iquat = [this.iquat, oiquat];
    let mut total = 0.0;
    let mut com = [0.0; 3];
    for j in 0..2 {
        total += mass[j];
        for k in 0..3 {
            com[k] += mass[j] * ipos[j][k];
        }
    }
    if total < MINVAL {
        return Ok((0.0, [0.0; 3], [1.0, 0.0, 0.0, 0.0], [0.0; 3]));
    }
    for c in com.iter_mut() {
        *c /= total;
    }
    let mut toti = [0.0; 6];
    for j in 0..2 {
        let d = sub(ipos[j], com);
        // `mjuu_globalinertia`.
        let r = user_quat_to_mat(iquat[j]);
        let l = inertia[j];
        let tmp = [
            r[0] * l[0],
            r[3] * l[0],
            r[6] * l[0],
            r[1] * l[1],
            r[4] * l[1],
            r[7] * l[1],
            r[2] * l[2],
            r[5] * l[2],
            r[8] * l[2],
        ];
        let a = [
            r[0] * tmp[0] + r[1] * tmp[3] + r[2] * tmp[6],
            r[3] * tmp[1] + r[4] * tmp[4] + r[5] * tmp[7],
            r[6] * tmp[2] + r[7] * tmp[5] + r[8] * tmp[8],
            r[0] * tmp[1] + r[1] * tmp[4] + r[2] * tmp[7],
            r[0] * tmp[2] + r[1] * tmp[5] + r[2] * tmp[8],
            r[3] * tmp[2] + r[4] * tmp[5] + r[5] * tmp[8],
        ];
        // `mjuu_offcenter`.
        let m = mass[j];
        let b = [
            m * (d[1] * d[1] + d[2] * d[2]),
            m * (d[0] * d[0] + d[2] * d[2]),
            m * (d[0] * d[0] + d[1] * d[1]),
            -m * d[0] * d[1],
            -m * d[0] * d[2],
            -m * d[1] * d[2],
        ];
        for k in 0..6 {
            toti[k] += a[k] + b[k];
        }
    }
    // `mjuu_fullInertia`.
    let t = toti;
    let (moments, quat) = eig3(&[t[0], t[3], t[4], t[3], t[1], t[5], t[4], t[5], t[2]]);
    if moments[2] < 1e-14 {
        return Err(
            "error 'inertia must have positive eigenvalues' in fusing static body inertias".into(),
        );
    }
    Ok((total, com, quat, moments))
}

/// The model with its static bodies fused (`mjCModel::FuseStatic`).
pub(super) fn fuse_static(model: &RobotModel) -> Result<RobotModel, String> {
    let mut out = model.clone();
    out.fusestatic = false;
    // The world as a body, for what top-level bodies leave to it.
    let world = match out
        .bodies
        .iter()
        .position(|b| b.parent.is_none() && b.name == "world" && b.joints.is_empty())
    {
        Some(w) => w,
        None => {
            out.bodies.push(threers::loaders::robot::RobotBody {
                name: "world".into(),
                ..Default::default()
            });
            out.bodies.len() - 1
        }
    };
    let first = Model::compile(&out)?;
    let nb = out.bodies.len();
    let is_world = |m: &RobotModel, ri: usize| {
        let b = &m.bodies[ri];
        b.parent.is_none() && b.name == "world" && b.joints.is_empty()
    };
    let mut c: Vec<Compiled> = (0..nb)
        .map(|ri| {
            let b = &first.bodies[first.body_of[ri]];
            let (pos, quat) = pose64(&out.bodies[ri].pose);
            Compiled {
                pos,
                quat,
                mass: b.mass,
                ipos: b.ipos,
                iquat: b.iquat,
                inertia: b.inertia,
            }
        })
        .collect();

    // What refers to a body by name, and a force or torque sensor's site's.
    let mut referenced: std::collections::HashSet<String> =
        model.fuse_referenced.iter().cloned().collect();
    for s in &model.sensors {
        if let SensorKind::Force(n) | SensorKind::Torque(n) = &s.kind
            && let Some(site) = model.sites.iter().find(|x| &x.name == n)
        {
            referenced.insert(model.bodies[site.body].name.clone());
        }
    }
    let fusable = |m: &RobotModel, ri: usize| {
        let b = &m.bodies[ri];
        !is_world(m, ri)
            && b.joints.is_empty()
            && !b.mocap
            && (b.sleep.is_empty() || b.sleep == "auto")
            && !referenced.contains(&b.name)
    };
    let candidates: Vec<usize> = (0..nb).filter(|&ri| fusable(&out, ri)).collect();
    if let Some(&ri) = candidates
        .iter()
        .find(|&&ri| out.flexes.iter().any(|f| f.body == ri))
    {
        return Err(format!(
            "fusestatic: body {:?} holds a flex; fusing it is not modelled",
            out.bodies[ri].name
        ));
    }

    let fluid = first.opt.density != 0.0 || first.opt.viscosity != 0.0;
    let mut parent: Vec<Option<usize>> = out.bodies.iter().map(|b| b.parent).collect();
    let mut alive = vec![true; nb];
    for &body in &candidates {
        let par = parent[body].unwrap_or(world);
        let par_world = is_world(&out, par);
        let fusemass = !par_world && c[body].mass >= MINVAL;
        if fusemass && out.bodies[body].gravcomp != out.bodies[par].gravcomp {
            continue;
        }
        if fluid
            && !par_world
            && (fusemass || out.bodies[body].geoms.iter().any(|g| g.fluid.is_some()))
        {
            continue;
        }
        let (bc, pc) = (out.bodies[body].compile, out.bodies[par].compile);
        let reinfers = pc.infers && bc.infers;
        let keepinertia =
            !fusemass && !reinfers && !par_world && pc.infers && !out.bodies[body].geoms.is_empty();
        if (fusemass || keepinertia) && !reinfers && pc.infers_always {
            continue;
        }
        let mut adopt = keepinertia;
        if fusemass {
            let (mass, ipos, iquat, inertia) = accumulate(&c[par], &c[body])?;
            c[par] = Compiled {
                mass,
                ipos,
                iquat,
                inertia,
                ..c[par]
            };
            adopt = !reinfers;
        }
        if adopt {
            // `AdoptInertial`: the parent's compiled inertial, given.
            let p = c[par];
            let of = Inertial {
                mass: p.mass as f32,
                center: Vector3::new(p.ipos[0] as f32, p.ipos[1] as f32, p.ipos[2] as f32),
                inertia: [
                    p.inertia[0] as f32,
                    p.inertia[1] as f32,
                    p.inertia[2] as f32,
                    0.0,
                    0.0,
                    0.0,
                ],
            };
            let rb = &mut out.bodies[par];
            rb.inertial = Some(of);
            rb.inertial_exact = Some(Box::new(InertialExact {
                of,
                mass: p.mass,
                pose: [
                    p.ipos[0], p.ipos[1], p.ipos[2], p.iquat[0], p.iquat[1], p.iquat[2], p.iquat[3],
                ],
                inertia: [p.inertia[0], p.inertia[1], p.inertia[2], 0.0, 0.0, 0.0],
                full: false,
            }));
            rb.inertial_frame = None;
            rb.inertia_from_geoms = false;
            rb.compile.infers = false;
        }

        // What it held, in its frame within the parent.
        let frame = (c[body].pos, c[body].quat);
        let pack = |(p, q): (V3, Q4)| [p[0], p[1], p[2], q[0], q[1], q[2], q[3]];
        let unpack = |e: [f64; 7]| ([e[0], e[1], e[2]], [e[3], e[4], e[5], e[6]]);
        let geoms = std::mem::take(&mut out.bodies[body].geoms);
        for mut g in geoms {
            let mut ex = g.exact.unwrap_or(GeomExact {
                pose: Some(pack(pose64(&g.pose))),
                fromto: None,
                frame: None,
            });
            ex.frame = Some(pack(match ex.frame {
                Some(fr) => frame_child(frame, unpack(fr)),
                None => frame,
            }));
            g.exact = Some(ex);
            out.bodies[par].geoms.push(g);
        }
        for s in out.sites.iter_mut().filter(|s| s.body == body) {
            s.pose.exact = Some(pack(frame_child(frame, pose64(&s.pose))));
            s.body = par;
        }
        for cam in out.cameras.iter_mut().filter(|x| x.body == body) {
            cam.pose.exact = Some(pack(frame_child(frame, pose64(&cam.pose))));
            cam.body = par;
        }
        let r = user_quat_to_mat(frame.1);
        for l in out.lights.iter_mut().filter(|x| x.body == body) {
            let p = [
                l.position.x as f64,
                l.position.y as f64,
                l.position.z as f64,
            ];
            let d = [
                l.direction.x as f64,
                l.direction.y as f64,
                l.direction.z as f64,
            ];
            let (p, d) = (add(frame.0, mat_vec(&r, p)), mat_vec(&r, d));
            l.position = Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32);
            l.direction = Vector3::new(d[0] as f32, d[1] as f32, d[2] as f32);
            // As compiled within the new frame: placed, turned, normalized.
            if let Some(e) = l.exact {
                let p = frame_child(frame, ([e[0], e[1], e[2]], [1.0, 0.0, 0.0, 0.0])).0;
                let d = rot_vec_quat([e[3], e[4], e[5]], frame.1);
                l.exact = Some([p[0], p[1], p[2], d[0], d[1], d[2]]);
            }
            l.body = par;
        }
        for ch in 0..nb {
            if parent[ch] == Some(body) {
                let pose = frame_child(frame, pose64(&out.bodies[ch].pose));
                out.bodies[ch].pose.exact = Some(pack(pose));
                (c[ch].pos, c[ch].quat) = pose;
                parent[ch] = if par == world { None } else { Some(par) };
            }
        }
        alive[body] = false;
    }

    // The bodies left, in the same order.
    let mut index = vec![usize::MAX; nb];
    let mut n = 0;
    for ri in 0..nb {
        if alive[ri] {
            index[ri] = n;
            n += 1;
        }
    }
    let bodies = std::mem::take(&mut out.bodies);
    out.bodies = bodies
        .into_iter()
        .enumerate()
        .filter(|(ri, _)| alive[*ri])
        .map(|(ri, mut b)| {
            b.parent = parent[ri].map(|p| index[p]);
            b
        })
        .collect();
    for s in &mut out.sites {
        s.body = index[s.body];
    }
    for x in &mut out.cameras {
        x.body = index[x.body];
    }
    for x in &mut out.lights {
        x.body = index[x.body];
    }
    for f in &mut out.flexes {
        f.body = index[f.body];
    }
    for (a, b) in &mut out.excluded_pairs {
        (*a, *b) = (index[*a], index[*b]);
    }
    Ok(out)
}
