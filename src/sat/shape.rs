//! Bodies from records.

use super::records::{Record, Records, Token};
use super::{SatBody, SatModel, SatSkipped};
use crate::brep::assemble::{assemble, Net, Patch};
use crate::brep::sew::divided;
use crate::brep::Surface;
use crate::nurbs::{construct, v3, NurbsCurve, NurbsSurface, V3, V4};
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

type Made<T> = Result<T, String>;

fn no<T>(m: impl Into<String>) -> Made<T> {
    Err(m.into())
}

/// Where a body was put.
#[derive(Clone, Copy)]
struct Place {
    rows: [V3; 3],
    by: V3,
    size: f64,
}

impl Place {
    const NONE: Place = Place {
        rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        by: [0.0; 3],
        size: 1.0,
    };

    fn way(&self, v: V3) -> V3 {
        [0, 1, 2].map(|k| (0..3).map(|r| v[r] * self.rows[r][k]).sum())
    }

    fn at(&self, p: V3) -> V3 {
        v3::add(v3::scale(self.way(p), self.size), self.by)
    }

    /// Whether left is right in it.
    fn mirrors(&self) -> bool {
        v3::dot(v3::cross(self.rows[0], self.rows[1]), self.rows[2]) < 0.0
    }

    /// Whether it turns and sizes only.
    fn keeps_form(&self) -> bool {
        (0..3).all(|i| {
            (0..3).all(|j| {
                let want = f64::from(u8::from(i == j));
                (v3::dot(self.rows[i], self.rows[j]) - want).abs() < 1e-9
            })
        })
    }
}

/// A curve by a parameter, and how long it goes on before it is where it was.
struct Line {
    at: Box<dyn Fn(f64) -> V3>,
    foot: Box<dyn Fn(V3) -> f64>,
    round: Option<f64>,
    breaks: Vec<f64>,
}

pub(super) fn model(file: &Records, tolerance: f64) -> SatModel {
    let r = Reader {
        file,
        tolerance,
        parts: parts(file),
    };
    let mut out = SatModel {
        unit_mm: file.unit_mm,
        version: file.version,
        ..Default::default()
    };
    for (i, b) in file.all.iter().enumerate() {
        if b.name == "body" {
            r.body(i, b, &mut out);
        }
    }
    out
}

/// Where each part in braces starts that has a number of its own: others say
/// `ref` and that.
fn parts(file: &Records) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (i, r) in file.all.iter().enumerate() {
        for (k, w) in r.tokens.windows(2).enumerate() {
            if w[0] == Token::Open && w[1].word().is_some_and(|w| w != "ref") {
                out.push((i, k));
            }
        }
    }
    out
}

struct Reader<'a> {
    file: &'a Records,
    tolerance: f64,
    parts: Vec<(usize, usize)>,
}

impl<'a> Reader<'a> {
    fn get(&self, i: usize) -> Option<&'a Record> {
        self.file.all.get(i)
    }

    /// The first thing of a kind that a record points to.
    fn of(&self, r: &Record, kind: &str) -> Option<usize> {
        r.refs()
            .find(|&i| self.get(i).is_some_and(|r| r.kind() == kind))
    }

    /// One and all those after it in its chain.
    fn chain(&self, first: Option<usize>) -> Vec<usize> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut at = first;
        while let Some(i) = at.filter(|i| seen.insert(*i)) {
            out.push(i);
            let Some(r) = self.get(i) else { break };
            at = self.of(r, r.kind());
        }
        out
    }

    fn color(&self, owner: usize) -> Option<[f32; 3]> {
        self.file.all.iter().find_map(|r| {
            if !r.name.starts_with("rgb_color") || r.refs().last() != Some(owner) {
                return None;
            }
            let n: Vec<f64> = r.tokens.iter().filter_map(Token::num).collect();
            let [.., r, g, b] = n[..] else { return None };
            Some([r as f32, g as f32, b as f32])
        })
    }

    fn body(&self, at: usize, body: &Record, out: &mut SatModel) {
        let mut skip = |kind: &str, record: usize, why: String| {
            out.skipped.push(SatSkipped {
                kind: kind.into(),
                record,
                why,
            });
        };
        let place = match self.place(body) {
            Ok(p) => p,
            Err(why) => return skip("body", at, why),
        };
        let mut faces = Vec::new();
        for l in self.chain(self.of(body, "lump")) {
            for s in self.chain(self.get(l).and_then(|r| self.of(r, "shell"))) {
                let Some(shell) = self.get(s) else { continue };
                faces.extend(self.chain(self.of(shell, "face")));
                let mut more = self.chain(self.of(shell, "subshell"));
                while let Some(s) = more.pop() {
                    if let Some(r) = self.get(s) {
                        faces.extend(self.chain(self.of(r, "face")));
                    }
                }
                if let Some(w) = self.of(shell, "wire") {
                    skip("wire", w, "edges without a face".into());
                }
            }
        }
        if let Some(w) = self.of(body, "wire") {
            skip("wire", w, "edges without a face".into());
        }
        if faces.is_empty() {
            return;
        }
        let mut net = Net::default();
        let (mut edges, mut vertices) = (HashMap::new(), HashMap::new());
        let mut from = Vec::new();
        for f in faces {
            match self.face(f, &place, &mut net, &mut edges, &mut vertices) {
                Ok(p) => {
                    net.patches.push(p);
                    from.push(f);
                }
                Err(why) => skip("face", f, why),
            }
        }
        let (made, bad) = assemble(net, self.tolerance);
        let whole = bad.is_empty();
        for (i, why) in bad {
            skip("face", from[i], why);
        }
        if made.faces().is_empty() {
            return;
        }
        let mut uses = vec![0; made.edges().len()];
        for l in made.faces().iter().flat_map(|f| &f.edges) {
            uses[*l] += 1;
        }
        // A seam is in one face, twice; any other edge in two.
        let rings: HashSet<usize> = edges.values().copied().collect();
        let open = rings.iter().any(|&e| uses[e] == 1 && self.once(e, &edges));
        out.bodies.push(SatBody {
            color: self.color(at),
            solid: whole && !open && made.faces().len() == from.len().max(made.faces().len()),
            body: made,
        });
    }

    /// Whether an edge is gone along once only.
    fn once(&self, made: usize, edges: &HashMap<usize, usize>) -> bool {
        let Some((&e, _)) = edges.iter().find(|(_, m)| **m == made) else {
            return true;
        };
        let uses = |r: &&Record| r.kind() == "coedge" && self.of(r, "edge") == Some(e);
        let twice = self.file.all.iter().filter(uses).count() > 1;
        !twice && self.get(e).is_some_and(|r| self.of(r, "curve").is_some())
    }

    fn place(&self, body: &Record) -> Made<Place> {
        let Some(t) = self.of(body, "transform").and_then(|i| self.get(i)) else {
            return Ok(Place::NONE);
        };
        let after = t.tokens.iter().rposition(|t| matches!(t, Token::Ref(_)));
        let mut n = Vec::new();
        for t in t.tokens.iter().skip(after.map_or(0, |i| i + 1)) {
            match t {
                Token::Num(x) => n.push(*x),
                // A binary file may have all of it as one text.
                Token::Text(s) => {
                    n.extend(s.split_whitespace().map_while(|w| w.parse::<f64>().ok()))
                }
                _ => {}
            }
        }
        if n.len() == 14 {
            n.remove(0);
        }
        let [a, b, c, d, e, f, g, h, i, x, y, z, size, ..] = n[..] else {
            return no("its place is cut short");
        };
        let out = Place {
            rows: [[a, b, c], [d, e, f], [g, h, i]],
            by: [x, y, z],
            size,
        };
        if !out.keeps_form() || !(size > 0.0) {
            return no("it is put in place out of shape");
        }
        Ok(out)
    }

    fn face(
        &self,
        f: usize,
        place: &Place,
        net: &mut Net,
        edges: &mut HashMap<usize, usize>,
        vertices: &mut HashMap<usize, usize>,
    ) -> Made<Patch> {
        let r = self.get(f).ok_or("it is missing")?;
        let mut rings = Vec::new();
        for l in self.chain(self.of(r, "loop")) {
            let first = self.get(l).and_then(|r| self.of(r, "coedge"));
            let mut ring = Vec::new();
            let mut at = first;
            while let Some(c) = at {
                let co = self.get(c).ok_or("an outline of it is cut short")?;
                let e = self.of(co, "edge").ok_or("an outline of it is cut short")?;
                let made = match edges.get(&e) {
                    Some(&m) => m,
                    None => {
                        let run = self.edge(e, place, net, vertices)?;
                        net.edges.push(run);
                        edges.insert(e, net.edges.len() - 1);
                        net.edges.len() - 1
                    }
                };
                ring.push((made, !backwards(co)));
                if ring.len() > self.file.all.len() {
                    return no("an outline of it has no end");
                }
                at = self.of(co, "coedge").filter(|n| Some(*n) != first);
            }
            if place.mirrors() {
                ring.reverse();
                ring.iter_mut().for_each(|e| e.1 = !e.1);
            }
            rings.push(ring);
        }
        let s = self.of(r, "surface").and_then(|i| self.get(i));
        let s = s.ok_or("it has no surface")?;
        let on: Vec<V3> = (rings.iter().flatten())
            .flat_map(|e| net.edges[e.0].iter().map(|&v| net.vertices[v]))
            .collect();
        let (surface, inward) = self.surface(s, place, &on)?;
        Ok(Patch {
            surface,
            flipped: inward != backwards(r),
            rings,
        })
    }

    fn edge(
        &self,
        e: usize,
        place: &Place,
        net: &mut Net,
        vertices: &mut HashMap<usize, usize>,
    ) -> Made<Vec<usize>> {
        let r = self.get(e).ok_or("an edge of it is missing")?;
        let mut ends = Vec::new();
        for v in r.refs() {
            let Some(vertex) = self.get(v).filter(|r| r.kind() == "vertex") else {
                continue;
            };
            let made = match vertices.get(&v) {
                Some(&m) => m,
                None => {
                    let p = self.of(vertex, "point").and_then(|i| self.get(i));
                    let p = p
                        .and_then(|p| last(p, 3))
                        .ok_or("a corner of it is nowhere")?;
                    net.vertices.push(place.at([p[0], p[1], p[2]]));
                    vertices.insert(v, net.vertices.len() - 1);
                    net.vertices.len() - 1
                }
            };
            ends.push(made);
            if ends.len() == 2 {
                break;
            }
        }
        let [a, b] = ends[..] else {
            return no("an edge of it has no ends");
        };
        let Some(c) = self.of(r, "curve").and_then(|i| self.get(i)) else {
            // At the tip of a cone.
            return if a == b {
                Ok(vec![a])
            } else {
                no("an edge of it has no curve")
            };
        };
        if c.name.starts_with("straight") {
            return Ok(vec![a, b]);
        }
        if c.name.starts_with("degenerate") {
            return Ok(vec![a]);
        }
        let (line, against) = self.curve(c, place)?;
        let (p, q) = (net.vertices[a], net.vertices[b]);
        let (s, mut t) = ((line.foot)(p), (line.foot)(q));
        let up = backwards(r) == against;
        match line.round {
            Some(turn) => {
                let edge = 1e-9 * turn;
                if a == b {
                    t = if up { s + turn } else { s - turn };
                } else if up {
                    while t <= s + edge {
                        t += turn;
                    }
                } else {
                    while t >= s - edge {
                        t -= turn;
                    }
                }
            }
            None if (t > s) != up => return no("an edge of it goes against its curve"),
            None => {}
        }
        for (v, t) in [(p, s), (q, t)] {
            let off = v3::dist((line.at)(t), v);
            if off > 10.0 * self.tolerance {
                return no(format!("an edge of it ends {off} off its curve"));
            }
        }
        let (lo, hi) = (s.min(t), s.max(t));
        let mut breaks: Vec<f64> = (line.breaks.iter())
            .flat_map(|&b| {
                let turn = line.round.unwrap_or(0.0);
                [-1.0, 0.0, 1.0].map(|k| b + k * turn)
            })
            .filter(|b| *b > lo && *b < hi)
            .collect();
        breaks.sort_by(f64::total_cmp);
        let mut at = divided(&*line.at, (lo, hi), &breaks, self.tolerance, a == b);
        if !up {
            at.reverse();
        }
        let mut run = vec![a];
        for &t in &at[1..at.len() - 1] {
            net.vertices.push((line.at)(t));
            run.push(net.vertices.len() - 1);
        }
        run.push(b);
        Ok(run)
    }

    /// A curve, and whether the record goes along it the other way.
    fn curve(&self, c: &Record, place: &Place) -> Made<(Line, bool)> {
        match c.name.as_str() {
            "ellipse-curve" => {
                let n = geometry(c);
                let [cx, cy, cz, nx, ny, nz, mx, my, mz, ratio, ..] = n[..] else {
                    return no("an ellipse is cut short");
                };
                let o = place.at([cx, cy, cz]);
                let x = v3::scale(place.way([mx, my, mz]), place.size);
                let mut z = place.way([nx, ny, nz]);
                if place.mirrors() {
                    z = v3::scale(z, -1.0);
                }
                let z = v3::normalize(z).ok_or("an ellipse in no plane")?;
                let y = v3::scale(v3::cross(z, x), ratio);
                let (xx, yy) = (v3::dot(x, x), v3::dot(y, y));
                if !(xx > 0.0 && yy > 0.0) {
                    return no("an ellipse without a size");
                }
                Ok((
                    Line {
                        at: Box::new(move |t| {
                            let (s, c) = t.sin_cos();
                            v3::add(o, v3::add(v3::scale(x, c), v3::scale(y, s)))
                        }),
                        foot: Box::new(move |p| {
                            let d = v3::sub(p, o);
                            (v3::dot(d, y) / yy).atan2(v3::dot(d, x) / xx)
                        }),
                        round: Some(TAU),
                        breaks: Vec::new(),
                    },
                    false,
                ))
            }
            "intcurve-curve" => {
                let (r, k) = self.part(c)?;
                let n = (inside(r, k).into_iter()).find_map(|i| curve_at(&r.tokens, i));
                let n = n.ok_or("an edge of it has a curve that the file does not hold")??;
                let (control, weights) = parted(n.homogeneous(), |p| place.at(p));
                let n = NurbsCurve::new(n.degree(), n.knots().to_vec(), &control, Some(&weights))
                    .map_err(|e| format!("a spline is none: {e}"))?;
                let (lo, hi) = n.domain();
                let closed = v3::dist(n.point(lo), n.point(hi)) < self.tolerance;
                let round = closed.then_some(hi - lo);
                let (own, breaks) = (n.clone(), n.breakpoints());
                let line = Line {
                    at: Box::new(move |t| {
                        let t = match round {
                            Some(r) if t < lo || t > hi => lo + (t - lo).rem_euclid(r),
                            _ => t,
                        };
                        own.point(t)
                    }),
                    foot: Box::new(move |p| foot(&n, p)),
                    round,
                    breaks,
                };
                Ok((line, backwards(c)))
            }
            other => no(format!("an edge of it is along a {other}")),
        }
    }

    /// The braces of a record, or those of another that it names.
    fn part(&self, r: &'a Record) -> Made<(&'a Record, usize)> {
        let (mut r, mut k) = (r, r.tokens.iter().position(|t| *t == Token::Open));
        for _ in 0..8 {
            let at = k.ok_or("a spline of it is missing")?;
            if r.tokens.get(at + 1).and_then(Token::word) != Some("ref") {
                return Ok((r, at));
            }
            let n = r.tokens.get(at + 2).and_then(Token::num).unwrap_or(-1.0);
            let to = (n >= 0.0).then(|| self.parts.get(n as usize)).flatten();
            let &(i, at) = to.ok_or("a spline of it is missing")?;
            (r, k) = (&self.file.all[i], Some(at));
        }
        no("a spline of it is made of itself")
    }

    /// A surface, and whether the record's outside is against its normal.
    fn surface(&self, s: &Record, place: &Place, on: &[V3]) -> Made<(Surface, bool)> {
        let n = geometry(s);
        let v = |i: usize| -> Made<V3> {
            match n.get(i..i + 3) {
                Some(n) => Ok([n[0], n[1], n[2]]),
                None => no("its surface is cut short"),
            }
        };
        let unit = |v: V3| v3::normalize(place.way(v)).ok_or("its surface faces nowhere");
        match s.name.as_str() {
            "plane-surface" => {
                let normal = unit(v(3)?)?;
                Ok((Surface::plane(place.at(v(0)?), normal), false))
            }
            "sphere-surface" => {
                let r = *n.get(3).ok_or("its surface is cut short")? * place.size;
                if r == 0.0 {
                    return no("a ball without a size");
                }
                let mut out = Surface::sphere(place.at(v(0)?), r.abs());
                if let Some(z) = v(7).ok().and_then(|z| v3::normalize(place.way(z))) {
                    out = out.with_axis(z);
                }
                Ok((out, r < 0.0))
            }
            "torus-surface" => {
                let (Some(a), Some(b)) = (n.get(6), n.get(7)) else {
                    return no("its surface is cut short");
                };
                let (a, b) = (a * place.size, b * place.size);
                if b.abs() >= a {
                    return no("a ring that goes through itself");
                }
                let out = Surface::torus(place.at(v(0)?), unit(v(3)?)?, a, b.abs());
                Ok((out, b < 0.0))
            }
            "cone-surface" => {
                let (o, z) = (place.at(v(0)?), unit(v(3)?)?);
                let major = v3::scale(place.way(v(6)?), place.size);
                let [ratio, sin, cos, ..] = n[9.min(n.len())..] else {
                    return no("its surface is cut short");
                };
                let r = v3::norm(major);
                if !(r > 0.0 && cos != 0.0) {
                    return no("a cone without a size");
                }
                let slope = sin / cos;
                let out = if (ratio - 1.0).abs() > 1e-9 {
                    oval(o, z, major, ratio, slope, on)?
                } else if slope.abs() < 1e-12 {
                    Surface::cylinder(o, z, r)
                } else {
                    let apex = v3::sub(o, v3::scale(z, r / slope));
                    Surface::cone(apex, v3::scale(z, slope.signum()), slope.abs().atan())
                };
                Ok((out, cos < 0.0))
            }
            "spline-surface" => {
                let (r, k) = self.part(s)?;
                let n = (inside(r, k).into_iter()).find_map(|i| surface_at(&r.tokens, i));
                let n = n.ok_or("a surface that the file does not hold")??;
                let (control, weights) = parted(n.homogeneous(), |p| place.at(p));
                let (ku, kv) = (n.knots_u().to_vec(), n.knots_v().to_vec());
                let (du, dv) = (n.degree_u(), n.degree_v());
                let (w, h) = (n.n_u(), n.n_v());
                let n = NurbsSurface::new(du, dv, ku, kv, w, h, &control, Some(&weights))
                    .map_err(|e| format!("its surface is none: {e}"))?;
                Ok((Surface::nurbs(n), backwards(s) != place.mirrors()))
            }
            other => no(format!("it is on a {other}")),
        }
    }
}

/// Whether a record says that it goes the other way.
fn backwards(r: &Record) -> bool {
    let says = |t: &Token| match t.word() {
        Some("forward") => Some(false),
        Some("reversed") => Some(true),
        _ => None,
    };
    r.tokens.iter().find_map(says).unwrap_or(false)
}

/// The numbers of a curve or surface: those after what it points to, without
/// its ranges.
fn geometry(r: &Record) -> Vec<f64> {
    let after = r.tokens.iter().rposition(|t| matches!(t, Token::Ref(_)));
    let mut out = Vec::new();
    let mut ranged = false;
    for t in &r.tokens[after.map_or(0, |i| i + 1)..] {
        match t {
            // A limit is its letter and then a number.
            Token::Word(w) if w == "F" => ranged = true,
            // So is a binary one; but there `reversed` stands for it too.
            Token::Num(_) if ranged => ranged = false,
            Token::Num(x) => out.push(*x),
            Token::Word(w) if w == "reversed" && r.name == "cone-surface" => {
                ranged = out.len() == 10;
            }
            _ => {}
        }
    }
    out
}

fn last(r: &Record, n: usize) -> Option<Vec<f64>> {
    let all: Vec<f64> = r.tokens.iter().filter_map(Token::num).collect();
    (all.len() >= n).then(|| all[all.len() - n..].to_vec())
}

/// Places in the braces at `open`, and not in any within them.
fn inside(r: &Record, open: usize) -> Vec<usize> {
    let mut deep = 0;
    let mut out = Vec::new();
    for (i, t) in r.tokens.iter().enumerate().skip(open) {
        match t {
            Token::Open => deep += 1,
            Token::Close => {
                deep -= 1;
                if deep == 0 {
                    break;
                }
            }
            _ if deep == 1 => out.push(i),
            _ => {}
        }
    }
    out
}

/// Knots as a file has them, each once with how often: one less at the ends
/// than they are.
fn knots(t: &[Token], n: usize, degree: usize) -> Option<Made<(Vec<f64>, usize)>> {
    let mut all: Vec<(f64, usize)> = Vec::new();
    for w in t.get(..2 * n)?.chunks(2) {
        let times = w[1].num()?;
        if !(1.0..=64.0).contains(&times) {
            return None;
        }
        all.push((w[0].num()?, times as usize));
    }
    let poles = (all.iter().map(|k| k.1).sum::<usize>() + 1).checked_sub(degree)?;
    if all.len() < 2 || all[0].1 != degree || all[n - 1].1 != degree {
        return Some(no("a spline of it has loose ends"));
    }
    all[0].1 += 1;
    all[n - 1].1 += 1;
    let out = all.iter().flat_map(|&(x, k)| vec![x; k]).collect();
    Some(Ok((out, poles)))
}

/// Points, and weights where there are any.
fn points(t: &[Token], n: usize, rational: bool) -> Option<(Vec<V3>, Vec<f64>)> {
    let step = if rational { 4 } else { 3 };
    let mut out = (Vec::new(), Vec::new());
    for w in t.get(..n.checked_mul(step)?)?.chunks(step) {
        out.0.push([w[0].num()?, w[1].num()?, w[2].num()?]);
        out.1.push(if rational { w[3].num()? } else { 1.0 });
    }
    Some(out)
}

fn count(t: Option<&Token>) -> Option<usize> {
    let n = t?.num()?;
    (1.0..1e5).contains(&n).then_some(n as usize)
}

fn rational(t: &Token) -> Option<bool> {
    match t.word()? {
        "nurbs" => Some(true),
        "nubs" => Some(false),
        _ => None,
    }
}

/// `nubs 3 open 2 0 3 1 3` and the points.
fn curve_at(t: &[Token], i: usize) -> Option<Made<NurbsCurve>> {
    let weighted = rational(t.get(i)?)?;
    let degree = count(t.get(i + 1))?;
    t.get(i + 2)?.word()?;
    let n = count(t.get(i + 3))?;
    let (knots, poles) = match knots(t.get(i + 4..)?, n, degree)? {
        Ok(k) => k,
        Err(e) => return Some(Err(e)),
    };
    let (p, w) = points(t.get(i + 4 + 2 * n..)?, poles, weighted)?;
    let out = NurbsCurve::new(degree, knots, &p, Some(&w));
    Some(out.map_err(|e| format!("a spline is none: {e}")))
}

/// `nubs 3 3 open open none none 2 2`, the knots each way and the points.
fn surface_at(t: &[Token], i: usize) -> Option<Made<NurbsSurface>> {
    let weighted = rational(t.get(i)?)?;
    let (du, dv) = (count(t.get(i + 1))?, count(t.get(i + 2))?);
    let words = (t.get(i + 3..)?.iter())
        .take_while(|t| t.word().is_some())
        .count();
    if !(4..=5).contains(&words) {
        return None;
    }
    let at = i + 3 + words;
    let (nu, nv) = (count(t.get(at))?, count(t.get(at + 1))?);
    let both = (
        knots(t.get(at + 2..)?, nu, du)?,
        knots(t.get(at + 2 + 2 * nu..)?, nv, dv)?,
    );
    let ((ku, pu), (kv, pv)) = match both {
        (Ok(u), Ok(v)) => (u, v),
        (Err(e), _) | (_, Err(e)) => return Some(Err(e)),
    };
    let all = pu.checked_mul(pv)?;
    let (p, w) = points(t.get(at + 2 + 2 * nu + 2 * nv..)?, all, weighted)?;
    // The file goes along u first, the kernel along v.
    let order = (0..pu).flat_map(|u| (0..pv).map(move |v| v * pu + u));
    let (p, w): (Vec<V3>, Vec<f64>) = order.map(|k| (p[k], w[k])).unzip();
    let out = NurbsSurface::new(du, dv, ku, kv, pu, pv, &p, Some(&w));
    Some(out.map_err(|e| format!("its surface is none: {e}")))
}

/// Control points, moved, and their weights.
fn parted(all: &[V4], to: impl Fn(V3) -> V3) -> (Vec<V3>, Vec<f64>) {
    (all.iter())
        .map(|h| (to([h[0] / h[3], h[1] / h[3], h[2] / h[3]]), h[3]))
        .unzip()
}

/// The parameter of the nearest place on a curve.
fn foot(c: &NurbsCurve, p: V3) -> f64 {
    let (lo, hi) = c.domain();
    let n = 24 * (c.breakpoints().len().max(2) - 1);
    let far = |t: f64| v3::dist(c.point(t), p);
    let at = |i: usize| lo + (hi - lo) * i as f64 / n as f64;
    let best = (0..=n).min_by(|&a, &b| far(at(a)).total_cmp(&far(at(b))));
    let best = best.unwrap_or(0);
    let (mut a, mut b) = (at(best.saturating_sub(1)), at((best + 1).min(n)));
    for _ in 0..100 {
        let (s, t) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
        if far(s) < far(t) {
            b = t;
        } else {
            a = s;
        }
    }
    // An end is one where it is as near.
    let t = 0.5 * (a + b);
    let ends = [lo, hi]
        .into_iter()
        .find(|&e| far(e) <= far(t) + 1e-12 * (hi - lo));
    ends.unwrap_or(t)
}

/// A cone or pipe that is not round, as far as the outline on it goes.
fn oval(o: V3, z: V3, major: V3, ratio: f64, slope: f64, on: &[V3]) -> Made<Surface> {
    let r = v3::norm(major);
    let high = on.iter().map(|p| v3::dot(v3::sub(*p, o), z));
    let (mut lo, mut hi) = high.fold((f64::MAX, f64::MIN), |m, h| (m.0.min(h), m.1.max(h)));
    if !(lo <= hi) {
        return no("a cone without an outline");
    }
    if hi - lo < 1e-9 * r {
        // One ring only: to the tip.
        if slope == 0.0 {
            return no("a pipe without an end");
        }
        let tip = -r / slope;
        (lo, hi) = (lo.min(tip), hi.max(tip));
    }
    let ring = |h: f64| {
        let k = ((r + h * slope) / r).max(0.0);
        let (x, y) = (
            v3::scale(major, k),
            v3::scale(v3::cross(z, major), k * ratio),
        );
        let c = v3::add(o, v3::scale(z, h));
        let one = construct::circle([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0);
        let on = |q: V3| v3::add(c, v3::add(v3::scale(x, q[0]), v3::scale(y, q[1])));
        let (p, w) = parted(one.homogeneous(), on);
        NurbsCurve::new(2, one.knots().to_vec(), &p, Some(&w))
    };
    let made = ring(lo).and_then(|a| construct::ruled(&a, &ring(hi)?));
    made.map(Surface::nurbs)
        .map_err(|e| format!("its surface is none: {e}"))
}
