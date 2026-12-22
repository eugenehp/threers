//! MuJoCo's side of the parity harness: step a model and write its trajectory.
//!
//!     mjref scene.xml steps every out.txt
//!     mjref scene.xml steps every out.txt perturb
//!     mjref scene.xml bodies out.txt
//!     mjref scene.xml contacts steps out.txt
//!     mjref scene.xml inverse steps out.txt
//!     mjref scene.xml state steps out.txt
//!     mjref scene.xml light steps out.txt
//!     mjref scene.xml octree geom out.txt
//!     mjref scene.xml rayflex steps out.txt
//!     mjref scene.xml lights steps out.txt
//!     mjref scene.xml skins steps out.txt
//!     mjref scene.xml mjb out.mjb
//!
//! With `perturb`, every qpos is nudged by up to that much at the start
//! (quaternions renormalized): MuJoCo against itself, the scene's noise
//! floor — how far a run strays from a difference that small.
//!
//! The contacts form is for debugging collisions: after each step's
//! `mj_forward`, one line per contact — step, geoms, distance, position and
//! normal. The inverse form steps the model and after each step runs
//! `mj_forward` then `mj_inverse`: step and `qfrc_inverse`. The state form,
//! for debugging, writes after each step's `mj_forward` one line per
//! quantity ("step name values..."); the light form is its qpos and qvel
//! alone, for models whose dense inertia matrix would take minutes to
//! write. The octree form writes what the compiler built for a mesh or sdf
//! geom: its octree's nodes ("N"), its BVH's ("B"), the mesh's vertices and
//! faces ("V", "F") and the geom's box and bounding radius ("G"). The
//! bodies form writes the compiled bodies: name, mass, centre of mass and
//! principal moments (sorted). The rayflex form steps the model, then casts
//! a fixed fan of rays at each flex with `mj_rayFlex` under each choice of
//! parts. The lights and skins forms write `light_xpos`/`light_xdir` and
//! the skins' vertices and normals after each step. The mjb form saves the
//! model as MuJoCo's binary file, with the plugin registry beside it.
//!
//! A model with keyframes starts from its first. Every `every` steps (and
//! at step 0) one line: time, qpos, qvel, sensordata and the contact count.
//! Controls follow `parity_ctrl`, the formula the Rust side uses. Numbers
//! are written as C's `%.17g` (`%.9g` for single precision).

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{BufWriter, Write};
use threers_mujoco_ref::sys::*;
use threers_mujoco_ref::{arr, g, g17, load, parity_ctrl};

type Out = BufWriter<File>;

fn create(path: &str) -> Out {
    BufWriter::new(File::create(path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(1)
    }))
}

fn model(path: &str) -> *mut mjModel {
    load(path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(1)
    })
}

fn nums(out: &mut Out, v: &[f64]) {
    for x in v {
        write!(out, " {}", g17(*x)).unwrap();
    }
}

unsafe fn set_ctrl(m: *mut mjModel, d: *mut mjData) {
    unsafe {
        for k in 0..(*m).nu as usize {
            *(*d).ctrl.add(k) = parity_ctrl(m, k, (*d).time);
        }
    }
}

/// Step `steps` times from the first keyframe, calling `each(step)` after
/// each step's (and step 0's) `mj_forward`.
unsafe fn run(m: *mut mjModel, d: *mut mjData, steps: usize, mut each: impl FnMut(usize)) {
    unsafe {
        if (*m).nkey > 0 {
            mj_resetDataKeyframe(m, d, 0);
        }
        for s in 0..=steps {
            if s > 0 {
                set_ctrl(m, d);
                mj_step(m, d);
            }
            mj_forward(m, d);
            each(s);
        }
    }
}

fn name(m: *const mjModel, ty: mjtObj, id: i32) -> String {
    let p = unsafe { mj_id2name(m, ty as i32, id) };
    if p.is_null() { "(null)".into() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

/// MuJoCo's warnings to stderr, not to a `MUJOCO_LOG.TXT` in the scenes'
/// directory.
unsafe extern "C" fn warn(msg: *const std::os::raw::c_char) {
    eprintln!("MuJoCo: {}", unsafe { CStr::from_ptr(msg) }.to_string_lossy());
}

fn main() {
    unsafe { mju_user_warning = Some(warn) };
    let args: Vec<String> = std::env::args().collect();
    // MuJoCo's first-party plugins (elasticity, actuators, sensors), when
    // built: loaded in name order, so their slots, which MJB files record,
    // do not depend on the directory's.
    if let Ok(dir) = std::env::var("MUJOCO_PLUGIN_DIR") {
        let mut libs: Vec<_> = std::fs::read_dir(&dir)
            .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        libs.retain(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("so" | "dylib")));
        libs.sort();
        for lib in libs {
            let c = CString::new(lib.to_string_lossy().as_bytes()).unwrap();
            unsafe { mj_loadPluginLibrary(c.as_ptr()) };
        }
    }
    let mode = args.get(2).map(String::as_str).unwrap_or("");
    let steps = |i: usize| -> usize { args[i].parse().unwrap() };
    unsafe {
        match (args.len(), mode) {
            (4, "mjb") => {
                let m = model(&args[1]);
                let path = CString::new(args[3].clone()).unwrap();
                mj_saveModel(m, path.as_ptr(), std::ptr::null_mut(), 0);
                mj_deleteModel(m);
                // The plugin registry the file's slot numbers refer to.
                let mut f = create(&format!("{}.plugins", args[3]));
                for i in 0..mjp_pluginCount() {
                    let p = mjp_getPluginAtSlot(i);
                    writeln!(f, "{i} {}", CStr::from_ptr((*p).name).to_string_lossy()).unwrap();
                }
            }
            (5, "octree") => {
                let m = model(&args[1]);
                let mm = &*m;
                let mut f = create(&args[4]);
                let gi: usize = args[3].parse().unwrap();
                let mesh = *mm.geom_dataid.add(gi) as usize;
                let oa = *mm.mesh_octadr.add(mesh);
                for i in 0..if oa >= 0 { *mm.mesh_octnum.add(mesh) } else { 0 } {
                    let n = (oa + i) as usize;
                    write!(f, "N {i}").unwrap();
                    nums(&mut f, arr(mm.oct_aabb.add(6 * n), 6));
                    for k in 0..8 {
                        write!(f, " {}", *mm.oct_child.add(8 * n + k)).unwrap();
                    }
                    nums(&mut f, arr(mm.oct_coeff.add(8 * n), 8));
                    writeln!(f).unwrap();
                }
                let ba = *mm.mesh_bvhadr.add(mesh);
                for i in 0..if ba >= 0 { *mm.mesh_bvhnum.add(mesh) } else { 0 } {
                    let n = (ba + i) as usize;
                    write!(f, "B {i}").unwrap();
                    nums(&mut f, arr(mm.bvh_aabb.add(6 * n), 6));
                    writeln!(f, " {} {} {}", *mm.bvh_child.add(2 * n), *mm.bvh_child.add(2 * n + 1), *mm.bvh_nodeid.add(n)).unwrap();
                }
                for i in 0..*mm.mesh_vertnum.add(mesh) as usize {
                    let v = mm.mesh_vert.add(3 * (*mm.mesh_vertadr.add(mesh) as usize + i));
                    writeln!(f, "V {i} {} {} {}", g(*v as f64, 9), g(*v.add(1) as f64, 9), g(*v.add(2) as f64, 9)).unwrap();
                }
                for i in 0..*mm.mesh_facenum.add(mesh) as usize {
                    let c = mm.mesh_face.add(3 * (*mm.mesh_faceadr.add(mesh) as usize + i));
                    writeln!(f, "F {i} {} {} {}", *c, *c.add(1), *c.add(2)).unwrap();
                }
                write!(f, "G").unwrap();
                nums(&mut f, arr(mm.geom_aabb.add(6 * gi), 6));
                writeln!(f, " {}", g17(*mm.geom_rbound.add(gi))).unwrap();
                drop(f);
                mj_deleteModel(m);
            }
            (4, "bodies") => {
                let m = model(&args[1]);
                let mm = &*m;
                let mut f = create(&args[3]);
                for b in 1..mm.nbody as usize {
                    let mut moments = arr(mm.body_inertia.add(3 * b), 3).to_vec();
                    moments.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
                    write!(f, "{} {}", name(m, mjOBJ_BODY, b as i32), g17(*mm.body_mass.add(b))).unwrap();
                    nums(&mut f, arr(mm.body_ipos.add(3 * b), 3));
                    nums(&mut f, &moments);
                    writeln!(f).unwrap();
                }
                drop(f);
                mj_deleteModel(m);
            }
            (5, "skins") => {
                let m = model(&args[1]);
                let d = mj_makeData(m);
                let mut scn: mjvScene = std::mem::zeroed();
                mjv_defaultScene(&mut scn);
                mjv_makeScene(m, &mut scn, 100);
                let mut opt: mjvOption = std::mem::zeroed();
                mjv_defaultOption(&mut opt);
                let mut f = create(&args[4]);
                let nv = 3 * (*m).nskinvert;
                run(m, d, steps(3), |s| {
                    mjv_updateActiveSkin(m, d, &mut scn, &opt);
                    write!(f, "{s}").unwrap();
                    for v in arr(scn.skinvert, nv).iter().chain(arr(scn.skinnormal, nv)) {
                        write!(f, " {}", g(*v as f64, 9)).unwrap();
                    }
                    writeln!(f).unwrap();
                });
                drop(f);
                mjv_freeScene(&mut scn);
                mj_deleteData(d);
                mj_deleteModel(m);
            }
            (5, "lights") => {
                let m = model(&args[1]);
                let d = mj_makeData(m);
                let mut f = create(&args[4]);
                let n = 3 * (*m).nlight;
                run(m, d, steps(3), |s| {
                    write!(f, "{s}").unwrap();
                    nums(&mut f, arr((*d).light_xpos, n));
                    nums(&mut f, arr((*d).light_xdir, n));
                    writeln!(f).unwrap();
                });
                drop(f);
                mj_deleteData(d);
                mj_deleteModel(m);
            }
            (5, "rayflex") => {
                let m = model(&args[1]);
                let d = mj_makeData(m);
                let mm = &*m;
                let mut f = create(&args[4]);
                if mm.nkey > 0 {
                    mj_resetDataKeyframe(m, d, 0);
                }
                for _ in 0..steps(3) {
                    set_ctrl(m, d);
                    mj_step(m, d);
                }
                mj_forward(m, d);
                // vert, edge, face, skin, layer
                const PARTS: [[i32; 5]; 7] =
                    [[1, 0, 0, 0, 0], [0, 1, 0, 0, 0], [0, 0, 1, 0, 0], [0, 0, 1, 0, 1], [0, 0, 0, 1, 0], [1, 1, 1, 0, 0], [1, 0, 0, 1, 0]];
                for fl in 0..mm.nflex as usize {
                    let n = *mm.flex_vertnum.add(fl) as usize;
                    let x = arr((*d).flexvert_xpos.add(3 * *mm.flex_vertadr.add(fl) as usize), 3 * n as i64);
                    let (mut c, mut lo, mut hi) = ([0.0f64; 3], [0.0f64; 3], [0.0f64; 3]);
                    for i in 0..n {
                        for j in 0..3 {
                            c[j] += x[3 * i + j];
                            if i == 0 || x[3 * i + j] < lo[j] {
                                lo[j] = x[3 * i + j];
                            }
                            if i == 0 || x[3 * i + j] > hi[j] {
                                hi[j] = x[3 * i + j];
                            }
                        }
                    }
                    let mut e = 0.0;
                    for j in 0..3 {
                        c[j] /= n as f64;
                        if (hi[j] - lo[j]) / 2.0 > e {
                            e = (hi[j] - lo[j]) / 2.0;
                        }
                    }
                    e += *mm.flex_radius.add(fl);
                    for (p, parts) in PARTS.iter().enumerate() {
                        for k in 0..98i32 {
                            let r = k % 49;
                            let a = (r % 7 - 3) as f64 / 3.0 * 0.8;
                            let b = (r / 7 - 3) as f64 / 3.0 * 0.8;
                            let (pnt, vec) = if k < 49 {
                                ([c[0] + e * a, c[1] + e * b, c[2] + e * 2.0], [0.05 * a, -0.03 * b, -1.0])
                            } else {
                                ([c[0] + e * 2.0, c[1] + e * a, c[2] + e * b], [-1.0, 0.02 * b, 0.04 * a])
                            };
                            let mut vid = 0i32;
                            let mut nrm = [0.0f64; 3];
                            let dist = mj_rayFlex(
                                m, d, parts[4], parts[0] != 0, parts[1] != 0, parts[2] != 0, parts[3] != 0, fl as i32,
                                pnt.as_ptr(), vec.as_ptr(), &mut vid, nrm.as_mut_ptr(),
                            );
                            writeln!(f, "{fl} {p} {k} {} {vid} {} {} {}", g17(dist), g17(nrm[0]), g17(nrm[1]), g17(nrm[2])).unwrap();
                        }
                    }
                }
                drop(f);
                mj_deleteData(d);
                mj_deleteModel(m);
            }
            (5, "inverse") => {
                let m = model(&args[1]);
                let d = mj_makeData(m);
                let mut f = create(&args[4]);
                if (*m).nkey > 0 {
                    mj_resetDataKeyframe(m, d, 0);
                }
                for s in 0..=steps(3) {
                    if s > 0 {
                        set_ctrl(m, d);
                        mj_step(m, d);
                    }
                    mj_forward(m, d);
                    mj_inverse(m, d);
                    write!(f, "{s}").unwrap();
                    nums(&mut f, arr((*d).qfrc_inverse, (*m).nv));
                    writeln!(f).unwrap();
                }
                drop(f);
                mj_deleteData(d);
                mj_deleteModel(m);
            }
            (5, "state" | "light") => {
                let light = mode == "light";
                let m = model(&args[1]);
                let d = mj_makeData(m);
                let (mm, dd) = (&*m, &*d);
                let mut f = create(&args[4]);
                if mm.nkey > 0 {
                    mj_resetDataKeyframe(m, d, 0);
                }
                for s in 0..=steps(3) {
                    if s > 0 {
                        set_ctrl(m, d);
                        mj_step(m, d);
                    }
                    set_ctrl(m, d);
                    mj_forward(m, d);
                    let rows: [(&str, *const f64, i64); 10] = [
                        ("qpos", dd.qpos, mm.nq),
                        ("qvel", dd.qvel, mm.nv),
                        ("qacc", dd.qacc, mm.nv),
                        ("qfrc_actuator", dd.qfrc_actuator, mm.nv),
                        ("qfrc_passive", dd.qfrc_passive, mm.nv),
                        ("qfrc_constraint", dd.qfrc_constraint, mm.nv),
                        ("actuator_force", dd.actuator_force, mm.nout),
                        ("act", dd.act, mm.na),
                        ("act_dot", dd.act_dot, mm.na),
                        ("sensordata", dd.sensordata, mm.nsensordata),
                    ];
                    for (q, (nm, p, n)) in rows.iter().enumerate() {
                        if light && q >= 2 {
                            break;
                        }
                        write!(f, "{s} {nm}").unwrap();
                        nums(&mut f, arr(*p, *n));
                        writeln!(f).unwrap();
                    }
                    if light {
                        continue;
                    }
                    // The smooth dynamics' terms, and the lower triangle of the dense inertia matrix.
                    let (nb, nv, ng) = (mm.nbody, mm.nv, mm.ngeom);
                    let srows: [(&str, *const f64, i64); 9] = [
                        ("qfrc_bias", dd.qfrc_bias, nv),
                        ("qfrc_smooth", dd.qfrc_smooth, nv),
                        ("xpos", dd.xpos, 3 * nb),
                        ("xquat", dd.xquat, 4 * nb),
                        ("xipos", dd.xipos, 3 * nb),
                        ("ximat", dd.ximat, 9 * nb),
                        ("cinert", dd.cinert, 10 * nb),
                        ("cdof", dd.cdof, 6 * nv),
                        ("geom_xmat", dd.geom_xmat, 9 * ng),
                    ];
                    for (nm, p, n) in srows {
                        write!(f, "{s} {nm}").unwrap();
                        nums(&mut f, arr(p, n));
                        writeln!(f).unwrap();
                    }
                    let nvu = nv as usize;
                    let mut full = vec![0.0f64; nvu * nvu];
                    mj_fullM(m, d, full.as_mut_ptr());
                    write!(f, "{s} qM").unwrap();
                    for i in 0..nvu {
                        for j in 0..=i {
                            write!(f, " {}", g17(full[i * nvu + j])).unwrap();
                        }
                    }
                    writeln!(f).unwrap();
                    writeln!(f, "{s} niter {} {} {} {}", dd.nisland, dd.solver_niter[0], dd.solver_niter[1], dd.solver_niter[2]).unwrap();
                    let erows: [(&str, *const f64); 6] = [
                        ("efc_pos", dd.efc_pos),
                        ("efc_margin", dd.efc_margin),
                        ("efc_D", dd.efc_D),
                        ("efc_R", dd.efc_R),
                        ("efc_aref", dd.efc_aref),
                        ("efc_force", dd.efc_force),
                    ];
                    for (nm, p) in erows {
                        write!(f, "{s} {nm}").unwrap();
                        nums(&mut f, arr(p, dd.nefc as i64));
                        writeln!(f).unwrap();
                    }
                    write!(f, "{s} geom_xpos").unwrap();
                    nums(&mut f, arr(dd.geom_xpos, 3 * ng));
                    write!(f, "\n{s} geom_xmat").unwrap();
                    nums(&mut f, arr(dd.geom_xmat, 9 * ng));
                    writeln!(f).unwrap();
                }
                drop(f);
                mj_deleteData(d);
                mj_deleteModel(m);
            }
            (5, "contacts") => {
                let m = model(&args[1]);
                let d = mj_makeData(m);
                let mut f = create(&args[4]);
                run(m, d, steps(3), |s| {
                    for c in 0..(*d).ncon as usize {
                        let con = &*(*d).contact.add(c);
                        // a flex side as -1000 - element, or -100000 - vertex
                        let id = [0, 1].map(|k| {
                            if con.geom[k] >= 0 {
                                con.geom[k]
                            } else if con.elem[k] >= 0 {
                                -1000 - con.elem[k]
                            } else {
                                -100000 - con.vert[k]
                            }
                        });
                        write!(f, "{s} {} {}", id[0], id[1]).unwrap();
                        nums(&mut f, &[con.dist, con.pos[0], con.pos[1], con.pos[2], con.frame[0], con.frame[1], con.frame[2]]);
                        writeln!(f).unwrap();
                    }
                });
                drop(f);
                mj_deleteData(d);
                mj_deleteModel(m);
            }
            (5 | 6, _) => trajectory(&args),
            _ => {
                eprintln!("usage: {} scene.xml steps every out.txt [perturb]", args[0]);
                std::process::exit(2);
            }
        }
    }
}

/// The trajectory: every `every` steps, time, qpos, qvel, sensordata and
/// the contact count.
unsafe fn trajectory(args: &[String]) {
    unsafe {
        let m = model(&args[1]);
        let d = mj_makeData(m);
        let (mm, dd) = (&*m, &mut *d);
        let (steps, every): (usize, usize) = (args[2].parse().unwrap(), args[3].parse().unwrap());
        let mut f = create(&args[4]);
        writeln!(
            f,
            "# mujoco {} nq {} nv {} nsensordata {} nu {} timestep {}",
            CStr::from_ptr(mj_versionString()).to_string_lossy(),
            mm.nq,
            mm.nv,
            mm.nsensordata,
            mm.nu,
            g17(mm.opt.timestep)
        )
        .unwrap();
        if mm.nkey > 0 {
            mj_resetDataKeyframe(m, d, 0);
        }
        if let Some(eps) = args.get(5) {
            let eps: f64 = eps.parse().unwrap();
            let mut seed: u32 = 12345;
            for i in 0..mm.nq as usize {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                *dd.qpos.add(i) += eps * (2.0 * ((seed >> 8) & 0xFFFF) as f64 / 65535.0 - 1.0);
            }
            for j in 0..mm.njnt as usize {
                let adr = *mm.jnt_qposadr.add(j) as usize;
                match *mm.jnt_type.add(j) as u32 {
                    t if t == mjJNT_FREE as u32 => {
                        mju_normalize4(dd.qpos.add(adr + 3));
                    }
                    t if t == mjJNT_BALL as u32 => {
                        mju_normalize4(dd.qpos.add(adr));
                    }
                    _ => {}
                }
            }
        }
        let row = |f: &mut Out, d: &mjData| {
            write!(f, "{}", g17(d.time)).unwrap();
            nums(f, arr(d.qpos, mm.nq));
            nums(f, arr(d.qvel, mm.nv));
            nums(f, arr(d.sensordata, mm.nsensordata));
            writeln!(f, " {}", d.ncon).unwrap();
        };
        mj_forward(m, d);
        row(&mut f, &*d);
        for s in 1..=steps {
            set_ctrl(m, d);
            mj_step(m, d);
            if s % every == 0 {
                row(&mut f, &*d);
            }
        }
        drop(f);
        mj_deleteData(d);
        mj_deleteModel(m);
    }
}
