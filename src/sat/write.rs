//! Solids as SAT.

use super::{SatBody, SatError};
use crate::brep::{Body, Surface};
use crate::nurbs::{construct, v3, NurbsCurve, V3};
use crate::step::part21::{self, Entity, Value};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

fn fail<T>(m: impl Into<String>) -> Result<T, SatError> {
    Err(SatError(m.into()))
}

/// Records, each by its place in the file.
#[derive(Default)]
struct Out {
    all: Vec<String>,
}

/// What a record says of another that comes later, or of none.
const NONE: Option<usize> = None;

fn to(r: Option<usize>) -> String {
    r.map_or("$-1".into(), |i| format!("${i}"))
}

fn point(p: V3) -> String {
    // As short as it can be to come back the same.
    format!("{} {} {}", p[0], p[1], p[2])
}

impl Out {
    /// Room for one that is known when others are.
    fn room(&mut self) -> usize {
        self.all.push(String::new());
        self.all.len() - 1
    }

    fn put(&mut self, at: usize, s: String) {
        self.all[at] = s;
    }

    fn add(&mut self, s: String) -> usize {
        self.all.push(s);
        self.all.len() - 1
    }
}

/// An edge of a face, and whether it runs the other way there.
type Use = (u64, bool);

/// A face: its rings, its surface and whether it looks the other way.
struct Patch {
    rings: Vec<Vec<Use>>,
    surface: usize,
    flipped: bool,
}

/// Rings without the seams in them, which the kernel has none of: where a ring
/// goes over an edge there and back, it is the two rings beside that.
fn without_seams(ring: Vec<Use>) -> Vec<Vec<Use>> {
    let pair = (0..ring.len()).find_map(|i| {
        let back = (ring[i].0, !ring[i].1);
        let j = (i + 1..ring.len()).find(|&j| ring[j] == back)?;
        Some((i, j))
    });
    let Some((i, j)) = pair else {
        return if ring.is_empty() { vec![] } else { vec![ring] };
    };
    let inner = ring[i + 1..j].to_vec();
    let outer = [&ring[j + 1..], &ring[..i]].concat();
    let mut out = without_seams(outer);
    out.extend(without_seams(inner));
    out
}

struct Source<'a> {
    of: HashMap<u64, &'a Entity>,
}

impl Source<'_> {
    fn args(&self, id: u64) -> &[Value] {
        self.of.get(&id).map_or(&[], |e| &e.args)
    }

    fn by(&self, id: u64, k: usize) -> Option<u64> {
        self.args(id).get(k)?.as_ref()
    }

    /// The numbers of a point or a direction.
    fn place(&self, id: u64) -> Option<V3> {
        let n: Vec<f64> = self
            .args(id)
            .get(1)?
            .as_list()?
            .iter()
            .filter_map(Value::as_real)
            .collect();
        n.try_into().ok()
    }

    /// An axis placement: where, its axis, and the way it starts from.
    fn axes(&self, id: u64) -> Option<[V3; 3]> {
        let p = |k| self.place(self.by(id, k)?);
        Some([p(1)?, p(2)?, p(3)?])
    }

    fn curve(&self, id: u64) -> Option<String> {
        let e = self.of.get(&id)?;
        Some(match e.name.as_str() {
            "LINE" => {
                let p = self.place(self.by(id, 1)?)?;
                let d = self.place(self.by(self.by(id, 2)?, 1)?)?;
                format!("straight-curve $-1 {} {} I I #", point(p), point(d))
            }
            "CIRCLE" => {
                let [o, z, x] = self.axes(self.by(id, 1)?)?;
                let r = e.args.get(2)?.as_real()?;
                let x = v3::scale(x, r);
                format!(
                    "ellipse-curve $-1 {} {} {} 1 I I #",
                    point(o),
                    point(z),
                    point(x)
                )
            }
            "POLYLINE" => {
                let all = e.args.get(1)?.as_list()?.iter();
                let all: Vec<V3> = all
                    .map(|p| self.place(p.as_ref()?))
                    .collect::<Option<_>>()?;
                spline(&through(&all)?)
            }
            _ => return None,
        })
    }
}

/// A smooth line through points that are close together, or a bent one where
/// that would leave them.
fn through(p: &[V3]) -> Option<NurbsCurve> {
    let closed = p.len() > 3 && v3::dist(p[0], p[p.len() - 1]) < 1e-12;
    let own = if closed { &p[..p.len() - 1] } else { p };
    let (c, at) = construct::interpolate(own, closed).ok()?;
    let near = at.windows(2).enumerate().all(|(i, w)| {
        let (a, b) = (own[i], own[(i + 1) % own.len()]);
        let chord = v3::dist(a, b);
        (1..4).all(|k| {
            let t = k as f64 / 4.0;
            let q = c.point(w[0] + (w[1] - w[0]) * t);
            let on = v3::add(a, v3::scale(v3::sub(b, a), t));
            v3::dist(q, on) < 0.15 * chord
        })
    });
    if near {
        return Some(c);
    }
    let mut knots = vec![0.0];
    knots.extend((0..p.len()).map(|i| i as f64));
    knots.push((p.len() - 1) as f64);
    NurbsCurve::new(1, knots, p, None).ok()
}

/// Each knot once with how often it is there, the two at the ends once less.
fn knots(all: &[f64]) -> (usize, String) {
    let mut each: Vec<(f64, usize)> = Vec::new();
    for &k in all {
        match each.last_mut() {
            Some(l) if l.0 == k => l.1 += 1,
            _ => each.push((k, 1)),
        }
    }
    let n = each.len();
    each[0].1 -= 1;
    each[n - 1].1 -= 1;
    let text = each.iter().map(|(k, n)| format!("{k} {n} "));
    (n, text.collect())
}

fn spline(c: &NurbsCurve) -> String {
    let (lo, hi) = c.domain();
    let form = match v3::dist(c.point(lo), c.point(hi)) < 1e-9 {
        true => "closed",
        false => "open",
    };
    let all = c.homogeneous();
    let weighted = all.iter().any(|h| (h[3] - 1.0).abs() > 1e-12);
    let (n, text) = knots(c.knots());
    let mut s = format!(
        "intcurve-curve $-1 forward {{ exactcur {} {} {form} {n} {text}",
        if weighted { "nurbs" } else { "nubs" },
        c.degree(),
    );
    for h in all {
        let p = [0, 1, 2].map(|k| h[k] / h[3]);
        let _ = write!(s, "{} ", point(p));
        if weighted {
            let _ = write!(s, "{} ", h[3]);
        }
    }
    s + "0 null_surface null_surface nullbs nullbs I I } I I #"
}

/// A surface, and whether it looks the other way than the one it is of.
fn surface(s: &Surface) -> String {
    const ALL: &str = "I I I I #";
    match s {
        Surface::Plane {
            origin,
            normal,
            x_dir,
        } => {
            let (o, n, x) = (point(*origin), point(*normal), point(*x_dir));
            format!("plane-surface $-1 {o} {n} {x} forward_v {ALL}")
        }
        Surface::Cylinder {
            origin,
            axis,
            x_dir,
            radius,
        } => {
            let (o, z) = (point(*origin), point(*axis));
            let x = point(v3::scale(*x_dir, *radius));
            // After the cosine, how far round one of `u` is: the radius.
            // Files since ACIS 4.0 have it, and this is written as one.
            format!("cone-surface $-1 {o} {z} {x} 1 I I 0 1 {radius} forward {ALL}")
        }
        Surface::Cone {
            apex,
            axis,
            x_dir,
            half_angle,
        } => {
            // By a circle round it, here where that is 1 wide.
            let (sin, cos) = half_angle.sin_cos();
            let o = point(v3::add(*apex, v3::scale(*axis, cos / sin)));
            let (z, x) = (point(*axis), point(*x_dir));
            format!("cone-surface $-1 {o} {z} {x} 1 I I {sin} {cos} 1 forward {ALL}")
        }
        Surface::Sphere {
            center,
            axis,
            x_dir,
            radius,
        } => {
            let (c, x, z) = (point(*center), point(*x_dir), point(*axis));
            format!("sphere-surface $-1 {c} {radius} {x} {z} forward_v {ALL}")
        }
        Surface::Torus {
            center,
            axis,
            x_dir,
            major,
            minor,
        } => {
            let (c, x, z) = (point(*center), point(*x_dir), point(*axis));
            format!("torus-surface $-1 {c} {z} {major} {minor} {x} forward_v {ALL}")
        }
        Surface::Nurbs(n) => {
            let (nu, nv) = (n.n_u(), n.n_v());
            let all = (0..nv).flat_map(|v| (0..nu).map(move |u| (u, v)));
            let all: Vec<(V3, f64)> = all
                .map(|(u, v)| (n.control_point(u, v), n.weight(u, v)))
                .collect();
            let weighted = all.iter().any(|p| (p.1 - 1.0).abs() > 1e-12);
            let same = |a: &dyn Fn(usize) -> V3, b: &dyn Fn(usize) -> V3, n: usize| match (0..n)
                .all(|i| v3::dist(a(i), b(i)) < 1e-9)
            {
                true => "closed",
                false => "open",
            };
            let u = same(
                &|i| n.control_point(0, i),
                &|i| n.control_point(nu - 1, i),
                nv,
            );
            let v = same(
                &|i| n.control_point(i, 0),
                &|i| n.control_point(i, nv - 1),
                nu,
            );
            let ((ku, tu), (kv, tv)) = (knots(n.knots_u()), knots(n.knots_v()));
            let mut s = format!(
                "spline-surface $-1 forward {{ exactsur {} {} {} {}{u} {v} none none {ku} {kv} {tu}{tv}",
                if weighted { "nurbs" } else { "nubs" },
                n.degree_u(),
                n.degree_v(),
                if weighted { "both " } else { "" },
            );
            for (p, w) in all {
                let _ = write!(s, "{} ", point(p));
                if weighted {
                    let _ = write!(s, "{w} ");
                }
            }
            s + "0 } " + ALL
        }
    }
}

/// Writes solids, in millimetres, as SAT of version 4, which every program
/// that takes SAT reads.
///
/// An edge that is no line and no circle is written as a smooth line through
/// its points, which are `tolerance` from true. A solid of which a face cannot
/// be written is an error.
///
/// ```
/// use threers::brep::{Body, BooleanOp};
/// use threers::sat::{read, write, SatBody};
///
/// let block = Body::cuboid([40.0, 30.0, 10.0]);
/// let pin = Body::cylinder([0.0, 0.0, -9.0], [0.0, 0.0, 1.0], 6.0, 18.0);
/// let part = block.boolean(&pin, BooleanOp::Difference, 1e-3).unwrap();
/// let text = write(&[SatBody { body: part, color: Some([1.0, 0.5, 0.0]), solid: true }], 1e-3)?;
/// let back = read(text.as_bytes(), 1e-3)?;
/// assert!(back.bodies[0].solid && back.skipped.is_empty());
/// assert_eq!(back.bodies[0].body.faces().len(), 7);
/// # Ok::<(), threers::sat::SatError>(())
/// ```
pub fn write(bodies: &[SatBody], tolerance: f64) -> Result<String, SatError> {
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return fail("the tolerance is not above 0");
    }
    let mut out = Out::default();
    for (i, b) in bodies.iter().enumerate() {
        one(&mut out, b, tolerance).map_err(|e| SatError(format!("body {i}: {}", e.0)))?;
    }
    let mut text = format!(
        "400 {} {} 0\n7 threers 8 ACIS 4.0 24 Mon Jan 01 00:00:00 2024\n1 1e-06 1e-10\n",
        out.all.len(),
        bodies.len()
    );
    for r in &out.all {
        text.push_str(r);
        text.push('\n');
    }
    text.push_str("End-of-ACIS-data\n");
    Ok(text)
}

fn one(out: &mut Out, b: &SatBody, tolerance: f64) -> Result<(), SatError> {
    let body: &Body = &b.body;
    let (file, report) = crate::step::export(body, "", tolerance);
    if let Some(s) = report.skipped.first() {
        return fail(s.to_string());
    }
    let file = part21::parse(&file).map_err(|e| SatError(e.to_string()))?;
    let source = Source { of: file.index() };
    let cut = || SatError("a face of it has no boundary that can be written".into());
    // The faces in the order of the body's own, for their surfaces. One may be
    // two in the file, so they go by what the file says of them.
    let mut patches: Vec<Patch> = Vec::new();
    let mut surfaces: Vec<(u64, String)> = Vec::new();
    let on = |f: &Entity| f.args.get(2).and_then(Value::as_ref);
    for f in file.all("ADVANCED_FACE") {
        let face = f;
        let of = on(f).ok_or_else(cut)?;
        let known = surfaces.iter().position(|s| s.0 == of);
        let round = ["SPHERICAL_SURFACE", "TOROIDAL_SURFACE"];
        let round = source
            .of
            .get(&of)
            .is_some_and(|e| round.contains(&e.name.as_str()));
        // A whole ball or ring is cut up in the other file, and not here.
        let whole = round
            && file
                .all("ADVANCED_FACE")
                .filter(|f| on(f) == Some(of))
                .count()
                > 1;
        if whole && known.is_some() {
            continue;
        }
        let on = of;
        let surface = match known {
            Some(i) => i,
            None => {
                let s = read_surface(&source, on).ok_or_else(cut)?;
                surfaces.push((on, surface(&s)));
                surfaces.len() - 1
            }
        };
        let mut rings = Vec::new();
        let bounds = face.args.get(1).and_then(Value::as_list).ok_or_else(cut)?;
        for bound in bounds.iter().filter(|_| !whole) {
            let bound = bound.as_ref().ok_or_else(cut)?;
            let ring = source.by(bound, 1).ok_or_else(cut)?;
            // The tip of a cone is no boundary here.
            if source
                .of
                .get(&ring)
                .is_some_and(|e| e.name == "VERTEX_LOOP")
            {
                continue;
            }
            let back = source.args(bound).get(2).and_then(Value::as_bool) == Some(false);
            let all = source.args(ring).get(1).and_then(Value::as_list);
            let mut ring: Vec<Use> = Vec::new();
            for o in all.ok_or_else(cut)? {
                let o = o.as_ref().ok_or_else(cut)?;
                let along = source.args(o).get(4).and_then(Value::as_bool);
                ring.push((
                    source.by(o, 3).ok_or_else(cut)?,
                    (along == Some(false)) != back,
                ));
            }
            if back {
                ring.reverse();
            }
            rings.extend(without_seams(ring));
        }
        let flipped = f.args.get(3).and_then(Value::as_bool) == Some(false);
        patches.push(Patch {
            rings,
            surface,
            flipped,
        });
    }
    if patches.is_empty() {
        return fail("it has no faces");
    }

    // Faces that hang together are one shell.
    let mut shell: Vec<usize> = (0..patches.len()).collect();
    let mut users: BTreeMap<u64, Vec<(usize, usize, usize)>> = BTreeMap::new();
    for (i, p) in patches.iter().enumerate() {
        for (j, r) in p.rings.iter().enumerate() {
            for (k, u) in r.iter().enumerate() {
                users.entry(u.0).or_default().push((i, j, k));
            }
        }
    }
    fn root(all: &[usize], mut i: usize) -> usize {
        while all[i] != i {
            i = all[i];
        }
        i
    }
    for u in users.values() {
        for w in u.windows(2) {
            let (a, b) = (root(&shell, w[0].0), root(&shell, w[1].0));
            shell[a.max(b)] = a.min(b);
        }
    }
    let shells: Vec<usize> = (0..patches.len()).filter(|&i| shell[i] == i).collect();
    // Which of them are hollows, and in what.
    let inside: Vec<Option<usize>> = match shells.len() {
        1 => vec![None],
        _ if !b.solid => vec![None; shells.len()],
        _ if patches.len() != body.faces().len() => return Err(cut()),
        _ => {
            let of: Vec<usize> = (0..patches.len())
                .map(|i| {
                    shells
                        .iter()
                        .position(|s| *s == root(&shell, i))
                        .unwrap_or(0)
                })
                .collect();
            hollows(body, &of, shells.len(), tolerance)?
        }
    };

    let head = out.room();
    let color = b.color.map(|c| {
        let [r, g, b] = c;
        out.add(format!(
            "rgb_color-st-attrib $-1 $-1 $-1 {} {r} {g} {b} #",
            to(Some(head))
        ))
    });
    // Edges and their ends.
    let mut edge_at: HashMap<u64, usize> = HashMap::new();
    let mut vertex_at: HashMap<u64, usize> = HashMap::new();
    for e in users.keys() {
        edge_at.insert(*e, out.room());
    }
    for e in users.keys() {
        let own = edge_at[e];
        for k in [1, 2] {
            let v = source.by(*e, k).ok_or_else(cut)?;
            if let std::collections::hash_map::Entry::Vacant(at) = vertex_at.entry(v) {
                let p = source.by(v, 1).and_then(|p| source.place(p));
                let p = out.add(format!("point $-1 {} #", point(p.ok_or_else(cut)?)));
                let v = out.add(format!("vertex $-1 {} {} #", to(Some(own)), to(Some(p))));
                at.insert(v);
            }
        }
    }
    let surface_at: Vec<usize> = surfaces.iter().map(|s| out.add(s.1.clone())).collect();
    let face_at: Vec<usize> = patches.iter().map(|_| out.room()).collect();
    // A place for each edge in each ring.
    let mut use_at: HashMap<(usize, usize, usize), usize> = HashMap::new();
    let mut ring_at: HashMap<(usize, usize), usize> = HashMap::new();
    for (i, p) in patches.iter().enumerate() {
        for (j, r) in p.rings.iter().enumerate() {
            ring_at.insert((i, j), out.room());
            for k in 0..r.len() {
                use_at.insert((i, j, k), out.room());
            }
        }
    }
    for (e, all) in &users {
        let curve = source.by(*e, 3).and_then(|c| source.curve(c));
        let curve = curve.ok_or_else(|| SatError("an edge of it has no curve".into()))?;
        let curve = out.add(curve);
        let v = [1, 2].map(|k| source.by(*e, k).map(|v| vertex_at[&v]));
        let first = use_at[&all[0]];
        let text = format!(
            "edge $-1 {} {} {} {} forward #",
            to(v[0]),
            to(v[1]),
            to(Some(first)),
            to(Some(curve))
        );
        out.put(edge_at[e], text);
    }
    let sides = if b.solid { "single" } else { "double out" };
    for (i, p) in patches.iter().enumerate() {
        for (j, r) in p.rings.iter().enumerate() {
            let next = (j + 1 < p.rings.len()).then(|| ring_at[&(i, j + 1)]);
            let text = format!(
                "loop $-1 {} {} {} #",
                to(next),
                to(Some(use_at[&(i, j, 0)])),
                to(Some(face_at[i]))
            );
            out.put(ring_at[&(i, j)], text);
            for (k, (e, back)) in r.iter().enumerate() {
                let all = &users[e];
                let own = all.iter().position(|u| *u == (i, j, k)).unwrap_or(0);
                let partner = (all.len() > 1).then(|| use_at[&all[(own + 1) % all.len()]]);
                let n = r.len();
                let text = format!(
                    "coedge $-1 {} {} {} {} {} {} $-1 #",
                    to(Some(use_at[&(i, j, (k + 1) % n)])),
                    to(Some(use_at[&(i, j, (k + n - 1) % n)])),
                    to(partner),
                    to(Some(edge_at[e])),
                    if *back { "reversed" } else { "forward" },
                    to(Some(ring_at[&(i, j)]))
                );
                out.put(use_at[&(i, j, k)], text);
            }
        }
    }
    // A lump for each that hangs together, with a shell for it and for each
    // hollow in it.
    let lumps: Vec<usize> = (0..shells.len()).filter(|&n| inside[n].is_none()).collect();
    let lump_at: Vec<usize> = lumps.iter().map(|_| out.room()).collect();
    let shell_at: Vec<usize> = shells.iter().map(|_| out.room()).collect();
    for (n, s) in shells.iter().enumerate() {
        let own: Vec<usize> = (0..patches.len())
            .filter(|&i| root(&shell, i) == *s)
            .collect();
        for (k, &i) in own.iter().enumerate() {
            let p = &patches[i];
            let text = format!(
                "face $-1 {} {} {} $-1 {} {} {sides} #",
                to(own.get(k + 1).map(|i| face_at[*i])),
                to((!p.rings.is_empty()).then(|| ring_at[&(i, 0)])),
                to(Some(shell_at[n])),
                to(Some(surface_at[p.surface])),
                if p.flipped { "reversed" } else { "forward" }
            );
            out.put(face_at[i], text);
        }
        let outer = inside[n].unwrap_or(n);
        let next = (0..shells.len()).find(|&m| inside[m] == Some(outer) && (m > n || outer == n));
        let lump = lumps.iter().position(|l| *l == outer).map(|l| lump_at[l]);
        let text = format!(
            "shell $-1 {} $-1 {} $-1 {} #",
            to(next.map(|m| shell_at[m])),
            to(Some(face_at[own[0]])),
            to(lump)
        );
        out.put(shell_at[n], text);
    }
    for (k, &n) in lumps.iter().enumerate() {
        let next = lump_at.get(k + 1).copied();
        let text = format!(
            "lump $-1 {} {} {} #",
            to(next),
            to(Some(shell_at[n])),
            to(Some(head))
        );
        out.put(lump_at[k], text);
    }
    let text = format!(
        "body {} {} {} {} #",
        to(color),
        to(Some(lump_at[0])),
        to(NONE),
        to(NONE)
    );
    out.put(head, text);
    Ok(())
}

/// For each group of faces that hang together, the one that it is a hollow in.
fn hollows(
    body: &Body,
    of: &[usize],
    groups: usize,
    tolerance: f64,
) -> Result<Vec<Option<usize>>, SatError> {
    let (mesh, _, face) = body.tessellate_faces(tolerance);
    let mut size = vec![0.0; groups];
    let mut span = vec![([f64::MAX; 3], [f64::MIN; 3]); groups];
    if let (Some(p), Some(index)) = (mesh.get_attribute("position"), &mesh.index) {
        for (t, f) in index.as_chunks::<3>().0.iter().zip(&face) {
            let g = of[*f as usize];
            let c = t.map(|i| [0, 1, 2].map(|k| f64::from(p.array[i as usize * 3 + k])));
            size[g] += v3::dot(c[0], v3::cross(c[1], c[2])) / 6.0;
            for (c, k) in c.iter().flat_map(|c| (0..3).map(move |k| (c, k))) {
                span[g].0[k] = span[g].0[k].min(c[k]);
                span[g].1[k] = span[g].1[k].max(c[k]);
            }
        }
    }
    let within = |a: usize, b: usize| {
        (0..3).all(|k| span[a].0[k] >= span[b].0[k] && span[a].1[k] <= span[b].1[k])
    };
    let outer = |g: usize| {
        if size[g] > 0.0 {
            return Ok(None);
        }
        let all = (0..groups).filter(|&o| size[o] > 0.0 && within(g, o));
        let least = all.min_by(|a, b| size[*a].total_cmp(&size[*b]));
        let none = || SatError("a hollow of it is in nothing".into());
        least.map(Some).ok_or_else(none)
    };
    (0..groups).map(outer).collect()
}

/// A surface as the other file has it.
fn read_surface(s: &Source, id: u64) -> Option<Surface> {
    let e = s.of.get(&id)?;
    let real = |k: usize| e.args.get(k)?.as_real();
    let axes = || s.axes(s.by(id, 1)?);
    Some(match e.name.as_str() {
        "PLANE" => {
            let [origin, normal, x_dir] = axes()?;
            Surface::Plane {
                origin,
                normal,
                x_dir,
            }
        }
        "CYLINDRICAL_SURFACE" => {
            let [origin, axis, x_dir] = axes()?;
            Surface::Cylinder {
                origin,
                axis,
                x_dir,
                radius: real(2)?,
            }
        }
        "CONICAL_SURFACE" => {
            let [apex, axis, x_dir] = axes()?;
            Surface::Cone {
                apex,
                axis,
                x_dir,
                half_angle: real(3)?,
            }
        }
        "SPHERICAL_SURFACE" => {
            let [center, axis, x_dir] = axes()?;
            Surface::Sphere {
                center,
                axis,
                x_dir,
                radius: real(2)?,
            }
        }
        "TOROIDAL_SURFACE" => {
            let [center, axis, x_dir] = axes()?;
            Surface::Torus {
                center,
                axis,
                x_dir,
                major: real(2)?,
                minor: real(3)?,
            }
        }
        _ => {
            let whole = e.part("B_SPLINE_SURFACE");
            let knots = e.part("B_SPLINE_SURFACE_WITH_KNOTS")?;
            // Alone it has all in one, after its name.
            let (shape, knots) = match whole {
                Some(w) => (w, knots),
                None => (knots.get(1..8)?, knots.get(8..)?),
            };
            let ints = |v: &Value| -> Option<Vec<usize>> {
                v.as_list()?
                    .iter()
                    .map(|n| Some(n.as_int()? as usize))
                    .collect()
            };
            let reals = |v: &Value| -> Option<Vec<f64>> {
                v.as_list()?.iter().map(Value::as_real).collect()
            };
            let (du, dv) = (shape.first()?.as_int()?, shape.get(1)?.as_int()?);
            let rows = shape.get(2)?.as_list()?;
            let mut points = Vec::new();
            for r in rows {
                for p in r.as_list()? {
                    points.push(s.place(p.as_ref()?)?);
                }
            }
            let (nu, nv) = (rows.len(), points.len() / rows.len().max(1));
            let weights: Option<Vec<f64>> = match e.part("RATIONAL_B_SPLINE_SURFACE") {
                None => None,
                Some(w) => {
                    let rows = w.first()?.as_list()?.iter().map(reals);
                    Some(rows.collect::<Option<Vec<_>>>()?.concat())
                }
            };
            let full = |k: &Value, m: &Value| -> Option<Vec<f64>> {
                let (k, m) = (reals(k)?, ints(m)?);
                Some(k.iter().zip(&m).flat_map(|(k, m)| vec![*k; *m]).collect())
            };
            let ku = full(knots.get(2)?, knots.first()?)?;
            let kv = full(knots.get(3)?, knots.get(1)?)?;
            let n = crate::nurbs::NurbsSurface::new(
                du as usize,
                dv as usize,
                ku,
                kv,
                nu,
                nv,
                &points,
                weights.as_deref(),
            );
            Surface::nurbs(n.ok()?)
        }
    })
}
