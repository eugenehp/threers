//! What the entities of an IGES file mean: curves, surfaces, trimmed sheets
//! and solids.

use super::{parse, Entity, IgesFile, Param, ParseError};
use crate::brep::{sew, Body, SewOptions, Surface};
use crate::nurbs::construct::{arc, extrude, interpolate, line, revolve, ruled};
use crate::nurbs::{v3, NurbsCurve, NurbsSurface, V3, V4};
use std::collections::HashSet;
use std::f64::consts::{PI, TAU};

/// A sheet or solid of a file.
#[derive(Debug, Clone)]
pub struct IgesBody {
    pub body: Body,
    /// The name of the group it was in, or the label of its first entity.
    pub name: String,
    pub color: Option<[f32; 3]>,
    /// Whether it is closed.
    pub solid: bool,
}

/// Something in a file that was left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgesSkipped {
    pub entity_type: i64,
    /// Its number among [`IgesFile::entities`].
    pub entity: usize,
    pub why: String,
}

/// The geometry of a file, in its own units.
#[derive(Debug, Clone, Default)]
pub struct IgesModel {
    /// Faces sewn where they meet: one body for each group of them, each solid
    /// and each sheet that stands alone.
    pub bodies: Vec<IgesBody>,
    /// Curves that are no part of a face.
    pub curves: Vec<NurbsCurve>,
    pub points: Vec<V3>,
    pub skipped: Vec<IgesSkipped>,
    /// Millimetres in one unit, where the file says.
    pub unit_mm: Option<f64>,
}

/// A turn and a shift.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Move {
    turn: [V3; 3],
    by: V3,
}

impl Move {
    const NONE: Move = Move {
        turn: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        by: [0.0; 3],
    };

    fn way(&self, v: V3) -> V3 {
        self.turn.map(|r| v3::dot(r, v))
    }

    fn at(&self, p: V3) -> V3 {
        v3::add(self.way(p), self.by)
    }

    /// The other first, and then this.
    fn after(&self, first: &Move) -> Move {
        let c = [0, 1, 2].map(|k| self.way(first.turn.map(|r| r[k])));
        Move {
            turn: [0, 1, 2].map(|r| [c[0][r], c[1][r], c[2][r]]),
            by: self.at(first.by),
        }
    }

    fn curve(&self, c: &NurbsCurve) -> Option<NurbsCurve> {
        let cw = c.homogeneous().iter().map(|h| self.control(*h)).collect();
        NurbsCurve::from_homogeneous(c.degree(), c.knots().to_vec(), cw).ok()
    }

    fn control(&self, h: V4) -> V4 {
        let p = v3::add(self.way([h[0], h[1], h[2]]), v3::scale(self.by, h[3]));
        [p[0], p[1], p[2], h[3]]
    }

    fn surface(&self, s: &NurbsSurface) -> Option<NurbsSurface> {
        let cw = s.homogeneous().iter().map(|h| self.control(*h)).collect();
        let (ku, kv) = (s.knots_u().to_vec(), s.knots_v().to_vec());
        NurbsSurface::from_homogeneous(s.degree_u(), s.degree_v(), ku, kv, s.n_u(), s.n_v(), cw)
            .ok()
    }
}

/// A surface as a file gives it: the kernel's, and the whole of it with the
/// parameters that the file's trimming curves are in.
struct Skin {
    /// Flat or round where it is that.
    plain: Option<Surface>,
    spline: Option<NurbsSurface>,
    at: Option<Box<dyn Fn(f64, f64) -> V3>>,
}

type Made<T> = Result<T, String>;

fn no<T>(m: impl Into<String>) -> Made<T> {
    Err(m.into())
}

struct Reader<'a> {
    file: &'a IgesFile,
    tolerance: f64,
}

/// The parameters of an entity, read one after the other.
struct Next<'a> {
    of: &'a [Param],
    at: usize,
}

impl Next<'_> {
    fn real(&mut self) -> Made<f64> {
        self.at += 1;
        match self.of.get(self.at - 1) {
            Some(Param::Void) => Ok(0.0),
            Some(p) => match p.as_real().filter(|r| r.is_finite()) {
                Some(r) => Ok(r),
                None => no("a number is missing"),
            },
            None => no("it ends too soon"),
        }
    }

    fn int(&mut self) -> Made<i64> {
        self.at += 1;
        match self.of.get(self.at - 1) {
            Some(Param::Void) => Ok(0),
            Some(p) => p.as_int().ok_or("a count is missing".into()),
            None => no("it ends too soon"),
        }
    }

    /// A count that the parameters left could hold.
    fn count(&mut self) -> Made<usize> {
        let n = self.int()?;
        match usize::try_from(n) {
            Ok(n) if n <= self.of.len() => Ok(n),
            _ => no(format!("it cannot have {n} parts")),
        }
    }

    fn point(&mut self) -> Made<V3> {
        Ok([self.real()?, self.real()?, self.real()?])
    }

    fn reals(&mut self, n: usize) -> Made<Vec<f64>> {
        if n > self.of.len() {
            return no("it ends too soon");
        }
        (0..n).map(|_| self.real()).collect()
    }
}

/// Reads the geometry of an IGES file.
///
/// Curves and surfaces come as they are, flat and round ones known for what
/// they are; `tolerance`, in the file's units, is for where trimming curves are
/// followed and faces sewn. Whatever could not be read is in
/// [`IgesModel::skipped`], with why.
///
/// Read are the curves 100, 102, 104, 106, 110, 112 and 126; the surfaces 108,
/// 114, 118, 120, 122, 128, 140 and 190 to 198; trimmed and bounded surfaces
/// (144, 143) and B-rep solids (186); points, groups, colours, transformations
/// and subfigures. Dimensions, notes and CSG trees are not.
///
/// ```
/// use threers::iges::{self, Directory, Entity, IgesFile, Param};
///
/// let real = |v: &[f64]| v.iter().map(|x| Param::Real(*x)).collect::<Vec<_>>();
/// let file = IgesFile {
///     entities: vec![Entity {
///         // An arc: half a circle round (1, 0).
///         directory: Directory::new(100, 0),
///         params: real(&[0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 0.0]),
///     }],
///     ..Default::default()
/// };
/// let model = iges::read(&iges::write(&file, &Default::default()), 1e-4)?;
/// let c = &model.curves[0];
/// let top = c.point(c.param_at(0.5));
/// assert!((top[1] - 1.0).abs() < 1e-9);
/// # Ok::<(), iges::ParseError>(())
/// ```
pub fn read(text: &str, tolerance: f64) -> Result<IgesModel, ParseError> {
    Ok(model(&parse(text)?, tolerance))
}

/// The geometry of a file already parsed. See [`read`].
pub fn model(file: &IgesFile, tolerance: f64) -> IgesModel {
    let r = Reader { file, tolerance };
    let mut out = IgesModel {
        unit_mm: file.unit_mm(),
        ..Default::default()
    };
    // What another one uses is no part of the model by itself. Groups say
    // what belongs together.
    let mut grouped: HashSet<usize> = HashSet::new();
    let mut groups: Vec<(usize, Vec<(usize, Move)>)> = Vec::new();
    for (i, e) in file.entities.iter().enumerate() {
        if e.directory.entity_type == 402 && matches!(e.directory.form, 1 | 7 | 14 | 15) {
            let all: Vec<usize> = e
                .params
                .iter()
                .skip(1)
                .filter_map(Param::as_entity)
                .collect();
            grouped.extend(&all);
            groups.push((i, all.into_iter().map(|e| (e, Move::NONE)).collect()));
        }
    }
    groups.retain(|g| !grouped.contains(&g.0));
    let mut alone: Vec<(usize, Move)> = Vec::new();
    for (i, e) in file.entities.iter().enumerate() {
        let d = &e.directory;
        let part = d.status[1] == 1 || matches!(d.status[2], 1 | 2 | 4 | 5);
        if d.entity_type != 402 && !part && !d.blank() && !grouped.contains(&i) {
            alone.push((i, Move::NONE));
        }
    }
    groups.push((usize::MAX, alone));
    for (g, all) in groups {
        let name = file
            .entities
            .get(g)
            .map(|e| e.directory.label.trim().to_string());
        r.group(&name.unwrap_or_default(), &all, &mut out, 0);
    }
    out
}

impl Reader<'_> {
    fn group(&self, name: &str, all: &[(usize, Move)], out: &mut IgesModel, deep: usize) {
        let mut sheets: Vec<(usize, Body)> = Vec::new();
        for &(i, to) in all {
            let Some(e) = self.file.entities.get(i) else {
                continue;
            };
            let d = &e.directory;
            if d.blank() {
                continue;
            }
            let mut skip = |why: String, entity: usize| {
                out.skipped.push(IgesSkipped {
                    entity_type: self.file.entities[entity].directory.entity_type,
                    entity,
                    why,
                });
            };
            match d.entity_type {
                // Colours, transformations, and what says something of others.
                0 | 124 | 302 | 304 | 308 | 310 | 314 | 320 | 404 | 406 | 410 | 416 => {}
                100 | 102 | 104 | 106 | 110 | 112 | 126 => match self.curve(i, &to, 0) {
                    Ok(c) => out.curves.push(c),
                    Err(_) if d.entity_type == 106 && matches!(d.form, 1..=3) => {
                        match self.copious(e) {
                            Ok(p) => {
                                let to = to.after(&self.own(d.transform));
                                out.points.extend(p.into_iter().map(|p| to.at(p)));
                            }
                            Err(why) => skip(why, i),
                        }
                    }
                    Err(why) => skip(why, i),
                },
                116 => {
                    let p = Next {
                        of: &e.params,
                        at: 0,
                    }
                    .point();
                    match p {
                        Ok(p) => out.points.push(to.after(&self.own(d.transform)).at(p)),
                        Err(why) => skip(why, i),
                    }
                }
                143 | 144 => match self.trimmed(i, &to) {
                    Ok(b) => sheets.push((i, b)),
                    Err(why) => skip(why, i),
                },
                108 if d.form == 0 => skip("a plane without an end".into(), i),
                108 | 114 | 118 | 120 | 122 | 128 | 140 => match self.whole(i, &to) {
                    Ok(b) => sheets.push((i, b)),
                    Err(why) => skip(why, i),
                },
                186 => {
                    let (faces, bad) = self.solid(i, &to);
                    bad.into_iter().for_each(|(i, why)| skip(why, i));
                    if !faces.is_empty() {
                        self.joined(name, i, &faces, out);
                    }
                }
                402 if deep < 16 => {
                    let own: Vec<_> = (e.params.iter().skip(1))
                        .filter_map(Param::as_entity)
                        .map(|i| (i, to))
                        .collect();
                    self.group(d.label.trim(), &own, out, deep + 1);
                }
                408 if deep < 16 => match self.instance(e, &to) {
                    Ok((name, own)) => self.group(&name, &own, out, deep + 1),
                    Err(why) => skip(why, i),
                },
                t => skip(format!("type {t} is not read"), i),
            }
        }
        if let Some((first, _)) = sheets.first() {
            let first = *first;
            let all: Vec<Body> = sheets.into_iter().map(|s| s.1).collect();
            self.joined(name, first, &all, out);
        }
    }

    /// What a subfigure puts where.
    fn instance(&self, e: &Entity, to: &Move) -> Made<(String, Vec<(usize, Move)>)> {
        let mut p = Next {
            of: &e.params,
            at: 1,
        };
        let of = e.params.first().and_then(Param::as_entity);
        let Some(of) = of.and_then(|i| self.file.entities.get(i)) else {
            return no("its subfigure is missing");
        };
        let by = p.point()?;
        let size = p.real().ok().filter(|s| *s != 0.0).unwrap_or(1.0);
        if (size - 1.0).abs() > 1e-9 {
            return no("a subfigure at another size is not read");
        }
        let own = Move { by, ..Move::NONE };
        let to = to.after(&self.own(e.directory.transform)).after(&own);
        let name = of.params.get(1).and_then(Param::as_text).unwrap_or("");
        let parts = of.params.iter().skip(3).filter_map(Param::as_entity);
        Ok((name.to_string(), parts.map(|i| (i, to)).collect()))
    }

    /// Sheets sewn into what they make, one body for each part that hangs
    /// together.
    fn joined(&self, name: &str, first: usize, sheets: &[Body], out: &mut IgesModel) {
        let d = &self.file.entities[first].directory;
        let name = if name.is_empty() {
            d.label.trim()
        } else {
            name
        };
        let mut add = |body: Body, solid: bool| {
            out.bodies.push(IgesBody {
                body,
                name: name.to_string(),
                color: self.color(d.color),
                solid,
            });
        };
        // Files say where things are to about a millionth, their writers made
        // them to less.
        for gap in [self.tolerance, 4.0 * self.tolerance] {
            if let Ok(s) = sew(sheets, &SewOptions::within(gap))
                && (s.is_solid() || gap > self.tolerance)
            {
                let solid = s.is_solid();
                return add(s.body, solid);
            }
        }
        sheets.iter().for_each(|s| add(s.clone(), false));
    }

    fn color(&self, c: i64) -> Option<[f32; 3]> {
        Some(match c {
            1 => [0.0; 3],
            2 => [1.0, 0.0, 0.0],
            3 => [0.0, 1.0, 0.0],
            4 => [0.0, 0.0, 1.0],
            5 => [1.0, 1.0, 0.0],
            6 => [1.0, 0.0, 1.0],
            7 => [0.0, 1.0, 1.0],
            8 => [1.0; 3],
            c if c < 0 => {
                let e = self.file.entity(-c)?;
                let p = e.params.get(..3)?;
                let p: Vec<f64> = p.iter().filter_map(Param::as_real).collect();
                let [r, g, b] = p[..] else { return None };
                [r, g, b].map(|x| (x / 100.0) as f32)
            }
            _ => return None,
        })
    }

    /// A transformation by its pointer, with those it has itself.
    fn own(&self, pointer: i64) -> Move {
        let mut out = Move::NONE;
        let mut at = pointer;
        for _ in 0..16 {
            let Some(e) = self.file.entity(at) else { break };
            let r: Vec<f64> = (e.params.iter())
                .map(|p| p.as_real().unwrap_or(0.0))
                .collect();
            if e.directory.entity_type != 124 || r.len() < 12 {
                break;
            }
            let m = Move {
                turn: [0, 4, 8].map(|i| [r[i], r[i + 1], r[i + 2]]),
                by: [r[3], r[7], r[11]],
            };
            out = m.after(&out);
            at = e.directory.transform;
        }
        out
    }

    fn get(&self, i: Option<usize>, deep: usize) -> Made<(&Entity, usize)> {
        if deep > 24 {
            return no("it is made of itself");
        }
        let i = i.ok_or("a part of it is missing")?;
        Ok((
            (self.file.entities.get(i)).ok_or("a part of it is missing")?,
            i,
        ))
    }

    fn copious(&self, e: &Entity) -> Made<Vec<V3>> {
        let mut p = Next {
            of: &e.params,
            at: 0,
        };
        let kind = p.int()?;
        let n = p.count()?;
        let z = if kind == 1 { p.real()? } else { 0.0 };
        (0..n)
            .map(|_| match kind {
                1 => Ok([p.real()?, p.real()?, z]),
                2 => p.point(),
                _ => {
                    let q = p.point()?;
                    p.point()?;
                    Ok(q)
                }
            })
            .collect()
    }

    fn curve(&self, i: usize, to: &Move, deep: usize) -> Made<NurbsCurve> {
        let (e, _) = self.get(Some(i), deep)?;
        let to = to.after(&self.own(e.directory.transform));
        let mut p = Next {
            of: &e.params,
            at: 0,
        };
        let bad = |e: crate::nurbs::NurbsError| format!("it is no curve: {e}");
        let c = match e.directory.entity_type {
            100 => {
                let z = p.real()?;
                let c = [p.real()?, p.real()?];
                let (a, b) = ([p.real()?, p.real()?], [p.real()?, p.real()?]);
                let of = |q: [f64; 2]| (q[1] - c[1]).atan2(q[0] - c[0]);
                let r = (a[0] - c[0]).hypot(a[1] - c[1]);
                if !(r > 0.0) {
                    return no("an arc without a size");
                }
                let mut turn = (of(b) - of(a)).rem_euclid(TAU);
                // Start and end in one place: all the way round.
                if turn * r < 1e-6 * r || v3::dist([a[0], a[1], 0.0], [b[0], b[1], 0.0]) < 1e-9 * r
                {
                    turn = TAU;
                }
                let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
                arc([c[0], c[1], z], x, y, r, of(a), of(a) + turn)
            }
            102 => {
                let n = p.count()?;
                let mut all = Vec::new();
                for _ in 0..n {
                    let i = e.params.get(p.at).and_then(Param::as_entity);
                    p.at += 1;
                    let (_, i) = self.get(i, deep)?;
                    all.push(self.curve(i, &Move::NONE, deep + 1)?);
                }
                chained(&all, self.tolerance)?
            }
            104 => conic(&mut p)?,
            106 => {
                if !matches!(e.directory.form, 11..=13 | 20 | 21 | 40 | 63) {
                    return no("points, and no curve");
                }
                let mut q = self.copious(e)?;
                q.dedup();
                if e.directory.form == 63 && q.first() != q.last() {
                    q.push(q[0]);
                }
                polyline(&q)?
            }
            110 => {
                if e.directory.form != 0 {
                    return no("a line without an end");
                }
                let (a, b) = (p.point()?, p.point()?);
                if a == b {
                    return no("a line without a length");
                }
                line(a, b)
            }
            112 => {
                p.int()?;
                p.int()?;
                p.int()?;
                let n = p.count()?;
                let t = p.reals(n + 1)?;
                let mut knots = vec![t[0]];
                let mut control: Vec<V3> = Vec::new();
                for i in 0..n {
                    let c = p.reals(12)?;
                    let h = t[i + 1] - t[i];
                    let b = [0, 4, 8].map(|k| power([c[k], c[k + 1], c[k + 2], c[k + 3]], h));
                    for k in usize::from(i > 0)..4 {
                        control.push(b.map(|b| b[k]));
                    }
                    knots.extend([t[i]; 3]);
                }
                knots.extend([t[n]; 4]);
                NurbsCurve::new(3, knots, &control, None).map_err(bad)?
            }
            126 => {
                let (k, m) = (p.count()?, p.count()?);
                p.at += 4;
                let knots = p.reals(k + m + 2)?;
                let weights = p.reals(k + 1)?;
                let points: Vec<V3> = (0..=k).map(|_| p.point()).collect::<Made<_>>()?;
                let c = NurbsCurve::new(m, knots, &points, Some(&weights)).map_err(bad)?;
                match (p.real(), p.real()) {
                    (Ok(a), Ok(b)) if a < b => stretch(c, a, b),
                    _ => c,
                }
            }
            130 => return no("offset curves are not read"),
            t => return no(format!("type {t} is no curve that is read")),
        };
        to.curve(&c)
            .ok_or("it is no curve where it was moved to".into())
    }

    /// A vector or place by its pointer.
    fn place(&self, v: Option<&Param>, to: &Move, way: bool) -> Made<V3> {
        let (e, _) = self.get(v.and_then(Param::as_entity), 0)?;
        let p = Next {
            of: &e.params,
            at: 0,
        }
        .point()?;
        let to = to.after(&self.own(e.directory.transform));
        Ok(if way { to.way(p) } else { to.at(p) })
    }

    fn skin(&self, i: usize, to: &Move, deep: usize) -> Made<Skin> {
        let (e, _) = self.get(Some(i), deep)?;
        let to = to.after(&self.own(e.directory.transform));
        let part = |k: usize| e.params.get(k).and_then(Param::as_entity);
        let mut p = Next {
            of: &e.params,
            at: 0,
        };
        let spline = |s: NurbsSurface| {
            let own = s.clone();
            Skin {
                plain: None,
                spline: Some(s),
                at: Some(Box::new(move |u, v| {
                    let (a, b) = (own.domain_u(), own.domain_v());
                    own.point(u.clamp(a.0, a.1), v.clamp(b.0, b.1))
                })),
            }
        };
        let only = |s: Surface| Skin {
            plain: Some(s),
            spline: None,
            at: None,
        };
        let unit = |v: V3| v3::normalize(v).ok_or("an axis without a way".to_string());
        Ok(match e.directory.entity_type {
            108 => {
                let n = p.point()?;
                let d = p.real()?;
                let l = v3::dot(n, n);
                if !(l > 0.0) {
                    return no("a plane that faces nowhere");
                }
                only(Surface::plane(to.at(v3::scale(n, d / l)), unit(to.way(n))?))
            }
            114 => {
                p.int()?;
                p.int()?;
                let (m, n) = (p.count()?, p.count()?);
                let (tu, tv) = (p.reals(m + 1)?, p.reals(n + 1)?);
                let (w, h) = (3 * m + 1, 3 * n + 1);
                let mut control = vec![[0.0; 3]; w * h];
                for i in 0..=m {
                    for j in 0..=n {
                        // The last of each row says nothing, and some leave
                        // the very last out.
                        if i == m {
                            break;
                        }
                        let c = p.reals(48)?;
                        if j == n {
                            continue;
                        }
                        let (du, dv) = (tu[i + 1] - tu[i], tv[j + 1] - tv[j]);
                        for x in 0..3 {
                            let rows = [0, 1, 2, 3].map(|r| {
                                let k = x * 16 + r * 4;
                                power([c[k], c[k + 1], c[k + 2], c[k + 3]], du)
                            });
                            for a in 0..4 {
                                let b = power([0, 1, 2, 3].map(|r| rows[r][a]), dv);
                                for (k, b) in b.into_iter().enumerate() {
                                    control[(3 * i + a) * h + 3 * j + k][x] = b;
                                }
                            }
                        }
                    }
                }
                let knots = |t: &[f64]| {
                    let mut k = vec![t[0]];
                    t.iter().for_each(|t| k.extend([*t; 3]));
                    k.push(t[t.len() - 1]);
                    k
                };
                let s = NurbsSurface::new(3, 3, knots(&tu), knots(&tv), w, h, &control, None)
                    .map_err(|e| format!("it is no surface: {e}"))?;
                spline(to.surface(&s).ok_or("it is no surface")?)
            }
            118 => {
                let a = self.curve(self.get(part(0), deep)?.1, &to, deep + 1)?;
                let mut b = self.curve(self.get(part(1), deep)?.1, &to, deep + 1)?;
                if e.params.get(2).and_then(Param::as_int) == Some(1) {
                    b = backwards(&b);
                }
                spline(ruled(&a, &b).map_err(|e| format!("it is no surface: {e}"))?)
            }
            120 => {
                let axis = self.curve(self.get(part(0), deep)?.1, &to, deep + 1)?;
                let of = self.curve(self.get(part(1), deep)?.1, &to, deep + 1)?;
                let (from, till) = match &e.params[..] {
                    [_, _, a, b, ..] => (a.as_real(), b.as_real()),
                    _ => (None, None),
                };
                let (from, till) = (from.unwrap_or(0.0), till.unwrap_or(TAU));
                let (o, q) = (axis.point(axis.domain().0), axis.point(axis.domain().1));
                let z = unit(v3::sub(q, o))?;
                let turn = (till - from).clamp(0.0, TAU);
                if !(turn > 0.0) {
                    return no("a surface turned by nothing");
                }
                let turned = about(o, z, from).curve(&of).ok_or("it is no surface")?;
                // The file's v starts at the axis's own second way; ours where
                // the curve is then.
                let (c, d) = (turned.clone(), from);
                let whole = revolve(&turned, o, z, turn);
                Skin {
                    plain: round(&of, o, z),
                    spline: Some(whole),
                    at: Some(Box::new(move |u, v| {
                        let (a, b) = c.domain();
                        about(o, z, v - d).at(c.point(u.clamp(a, b)))
                    })),
                }
            }
            122 => {
                let of = self.curve(self.get(part(0), deep)?.1, &to, deep + 1)?;
                let end = to.at(Next {
                    of: &e.params,
                    at: 1,
                }
                .point()?);
                let by = v3::sub(end, of.point(of.domain().0));
                let s = extrude(&of, by);
                let plain = pipe(&of, by);
                let c = of.clone();
                Skin {
                    plain,
                    spline: Some(s),
                    at: Some(Box::new(move |u, v| {
                        let (a, b) = c.domain();
                        v3::add(c.point(a + (b - a) * u), v3::scale(by, v))
                    })),
                }
            }
            128 => {
                let (k1, k2, m1, m2) = (p.count()?, p.count()?, p.count()?, p.count()?);
                p.at += 5;
                let (ku, kv) = (p.reals(k1 + m1 + 2)?, p.reals(k2 + m2 + 2)?);
                let n = (k1 + 1) * (k2 + 1);
                let weights = p.reals(n)?;
                let points: Vec<V3> = (0..n).map(|_| p.point()).collect::<Made<_>>()?;
                // The file goes along u first, the kernel along v.
                let (mut w, mut q) = (Vec::new(), Vec::new());
                for i in 0..=k1 {
                    for j in 0..=k2 {
                        w.push(weights[j * (k1 + 1) + i]);
                        q.push(points[j * (k1 + 1) + i]);
                    }
                }
                let s = NurbsSurface::new(m1, m2, ku, kv, k1 + 1, k2 + 1, &q, Some(&w))
                    .map_err(|e| format!("it is no surface: {e}"))?;
                spline(to.surface(&s).ok_or("it is no surface")?)
            }
            140 => {
                p.at = 3;
                let way = Next {
                    of: &e.params,
                    at: 0,
                }
                .point()?;
                let by = p.real()?;
                let of = self.skin(self.get(part(4), deep)?.1, &to, deep + 1)?;
                let Some(s) = of.spline else {
                    return no("an offset from a surface without an end");
                };
                let (u, v) = s.param_at(0.5, 0.5);
                let n = s.normal(u, v).ok_or("it is no surface")?;
                let by = if v3::dot(n, to.way(way)) < 0.0 {
                    -by
                } else {
                    by
                };
                let s = crate::nurbs::offset(&s, by, self.tolerance).map_err(|e| e.to_string())?;
                spline(s)
            }
            190 => only(Surface::plane(
                self.place(e.params.first(), &to, false)?,
                unit(self.place(e.params.get(1), &to, true)?)?,
            )),
            192 | 194 | 198 => {
                let o = self.place(e.params.first(), &to, false)?;
                let z = unit(self.place(e.params.get(1), &to, true)?)?;
                p.at = 2;
                let (a, b) = (p.real()?, p.real().unwrap_or(0.0));
                if !(a > 0.0) && e.directory.entity_type != 194 {
                    return no("a round surface without a size");
                }
                only(match e.directory.entity_type {
                    192 => Surface::cylinder(o, z, a),
                    198 => Surface::torus(o, z, a, b),
                    _ => {
                        let half = b.to_radians();
                        if !(half > 0.0 && half < PI / 2.0) {
                            return no("a cone without a slope");
                        }
                        // It widens along its axis, from the apex.
                        let apex = v3::sub(o, v3::scale(z, a / half.tan()));
                        Surface::cone(apex, z, half)
                    }
                })
            }
            196 => {
                let o = self.place(e.params.first(), &to, false)?;
                p.at = 1;
                let r = p.real()?;
                if !(r > 0.0) {
                    return no("a ball without a size");
                }
                let axis = self.place(e.params.get(2), &to, true).ok();
                let s = Surface::sphere(o, r);
                only(match axis.and_then(v3::normalize) {
                    Some(z) => s.with_axis(z),
                    None => s,
                })
            }
            143 | 144 => return no("a surface trimmed twice"),
            t => return no(format!("type {t} is no surface that is read")),
        })
    }

    /// A surface that nothing trims.
    fn whole(&self, i: usize, to: &Move) -> Made<Body> {
        let e = &self.file.entities[i];
        if e.directory.entity_type == 108 {
            let ring = e.params.get(4).and_then(Param::as_entity);
            let (ring, j) = self.get(ring, 0)?;
            let to = to.after(&self.own(e.directory.transform));
            let ring = match ring.directory.entity_type {
                142 => self.boundary(j, &to, None)?,
                _ => vec![self.curve(j, &to, 0)?],
            };
            let plane = self
                .skin(i, &Move::NONE, 0)?
                .plain
                .ok_or("it is no plane")?;
            return Body::trimmed_sheet(plane, &[ring], self.tolerance).map_err(|e| e.to_string());
        }
        let s = self
            .skin(i, to, 0)?
            .spline
            .ok_or("a surface without an end")?;
        Ok(Body::sheet(&s, self.tolerance))
    }

    /// The curves in space round a face, from a 142. Where it has none, from
    /// the ones in the surface's parameters.
    fn boundary(&self, i: usize, to: &Move, skin: Option<&Skin>) -> Made<Vec<NurbsCurve>> {
        let (e, _) = self.get(Some(i), 0)?;
        if e.directory.entity_type != 142 {
            return no("its outline is none");
        }
        let to = to.after(&self.own(e.directory.transform));
        let part = |k: usize| e.params.get(k).and_then(Param::as_entity);
        if let Some(c) = part(3) {
            return self.chain(c, &to);
        }
        let Some(at) = skin.and_then(|s| s.at.as_ref()) else {
            return no("its outline is in parameters only");
        };
        let b = self.chain(part(2).ok_or("it has no outline")?, &Move::NONE)?;
        (b.iter())
            .map(|c| {
                let n = 32 * (c.breakpoints().len() - 1).max(1);
                let p: Vec<V3> = (0..=n)
                    .map(|k| c.point(c.param_at(k as f64 / n as f64)))
                    .map(|q| at(q[0], q[1]))
                    .collect();
                let mut q = p.clone();
                q.dedup_by(|a, b| v3::dist(*a, *b) < 1e-9);
                let c = interpolate(&q, false).map_err(|e| format!("its outline is none: {e}"))?;
                Ok(c.0)
            })
            .collect()
    }

    /// A curve's parts, each smooth in itself.
    fn chain(&self, i: usize, to: &Move) -> Made<Vec<NurbsCurve>> {
        let (e, _) = self.get(Some(i), 0)?;
        if e.directory.entity_type != 102 {
            return Ok(vec![self.curve(i, to, 0)?]);
        }
        let to = to.after(&self.own(e.directory.transform));
        let mut out = Vec::new();
        for p in e.params.iter().skip(1).filter_map(Param::as_entity) {
            let (q, _) = self.get(Some(p), 0)?;
            if q.directory.entity_type == 102 {
                out.extend(self.chain(p, &to)?);
            } else {
                match self.curve(p, &to, 1) {
                    Ok(c) => out.push(c),
                    // At a pole some write a line from a point to itself.
                    Err(_) if matches!(q.directory.entity_type, 110 | 126) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if out.is_empty() {
            return no("its outline is none");
        }
        Ok(out)
    }

    /// All of a surface, where an outline is its own sides there and back: a
    /// ball's or a cone's, whose place in the parameters a pole hides.
    fn all_of_it(&self, skin: &Skin, ring: &[NurbsCurve]) -> Option<Body> {
        let whole = Body::sheet(skin.spline.as_ref()?, self.tolerance);
        let run = |v: &[usize]| v.iter().map(|&v| whole.vertices()[v]).collect::<Vec<V3>>();
        let sides: Vec<Vec<V3>> = whole.edges().iter().map(|e| run(&e.vertices)).collect();
        let outline: Vec<Vec<V3>> = (ring.iter())
            .map(|c| {
                let n = 32 * (c.breakpoints().len() - 1).max(1);
                (0..=n)
                    .map(|k| c.point(c.param_at(k as f64 / n as f64)))
                    .collect()
            })
            .collect();
        let on = |q: V3, rows: &[Vec<V3>], within: f64| {
            rows.iter().flat_map(|r| r.windows(2)).any(|w| {
                let d = v3::sub(w[1], w[0]);
                let l = v3::dot(d, d).max(f64::MIN_POSITIVE);
                let t = (v3::dot(v3::sub(q, w[0]), d) / l).clamp(0.0, 1.0);
                v3::dist(q, v3::add(w[0], v3::scale(d, t))) <= within
            })
        };
        let size = sides
            .iter()
            .flatten()
            .fold(0.0f64, |m, q| m.max(v3::dist(*q, sides[0][0])));
        // The outline's own chords are coarser than the tolerance.
        let coarse = 2e-3 * size + 2.0 * self.tolerance;
        let all = outline
            .iter()
            .flatten()
            .all(|q| on(*q, &sides, 2.0 * self.tolerance))
            && sides.iter().flatten().all(|q| on(*q, &outline, coarse));
        all.then_some(whole)
    }

    fn trimmed(&self, i: usize, to: &Move) -> Made<Body> {
        let e = &self.file.entities[i];
        let to = to.after(&self.own(e.directory.transform));
        let part = |k: usize| e.params.get(k).and_then(Param::as_entity);
        if e.directory.entity_type == 143 {
            let skin = self.skin(self.get(part(1), 0)?.1, &to, 0)?;
            let n = e.params.get(2).and_then(Param::as_int).unwrap_or(0).max(0) as usize;
            let mut rings = Vec::new();
            for k in 0..n.min(e.params.len()) {
                let (b, _) = self.get(part(3 + k), 0)?;
                let mut p = Next {
                    of: &b.params,
                    at: 3,
                };
                let mut ring = Vec::new();
                for _ in 0..p.count()? {
                    let c = b.params.get(p.at).and_then(Param::as_entity);
                    p.at += 1;
                    let back = p.int()? == 2;
                    p.at += 1 + p.of.get(p.at).and_then(Param::as_int).unwrap_or(0).max(0) as usize;
                    let own = self.chain(self.get(c, 0)?.1, &to)?;
                    ring.extend(turned(own, back));
                }
                rings.push(ring);
            }
            return self.face(&skin, &rings);
        }
        let (_, s) = self.get(part(0), 0)?;
        let skin = self.skin(s, &to, 0)?;
        let mut p = Next {
            of: &e.params,
            at: 1,
        };
        let (outer, inner) = (p.int()?, p.count()?);
        if outer == 0 && inner == 0 {
            return self.whole(s, &to);
        }
        let mut rings = Vec::new();
        if outer == 1 {
            let (_, b) = self.get(part(3), 0)?;
            rings.push(self.boundary(b, &to, Some(&skin))?);
        } else {
            // Its outside is the surface's own.
            let s = skin.spline.as_ref().ok_or("a surface without an end")?;
            rings.push(sides(s)?);
        }
        for k in 0..inner {
            let (_, b) = self.get(part(4 + k), 0)?;
            rings.push(self.boundary(b, &to, Some(&skin))?);
        }
        self.face(&skin, &rings)
    }

    fn face(&self, skin: &Skin, rings: &[Vec<NurbsCurve>]) -> Made<Body> {
        let mut why = "a surface without a form".to_string();
        let all = [skin.plain.clone(), skin.spline.clone().map(Surface::nurbs)];
        for s in all.into_iter().flatten() {
            match Body::trimmed_sheet(s, rings, self.tolerance) {
                Ok(b) => return Ok(b),
                Err(e) => why = e.to_string(),
            }
        }
        let whole = match rings {
            [one] => self.all_of_it(skin, one),
            _ => None,
        };
        whole.ok_or(why)
    }

    /// The faces of a solid, and what could not be made of it.
    #[allow(clippy::type_complexity)]
    fn solid(&self, i: usize, to: &Move) -> (Vec<Body>, Vec<(usize, String)>) {
        let e = &self.file.entities[i];
        let to = to.after(&self.own(e.directory.transform));
        let (mut out, mut bad) = (Vec::new(), Vec::new());
        // The shell outside, and those of its hollows, every other parameter.
        let mut shells = vec![e.params.first().and_then(Param::as_entity)];
        shells.extend(e.params.iter().skip(3).step_by(2).map(Param::as_entity));
        for s in shells.into_iter().flatten() {
            let Some(shell) = self.file.entities.get(s) else {
                continue;
            };
            for f in shell
                .params
                .iter()
                .skip(1)
                .step_by(2)
                .filter_map(Param::as_entity)
            {
                match self.solid_face(f, &to) {
                    Ok(b) => out.push(b),
                    Err(why) => bad.push((f, why)),
                }
            }
        }
        if out.is_empty() && bad.is_empty() {
            bad.push((i, "a solid without faces".into()));
        }
        (out, bad)
    }

    fn solid_face(&self, f: usize, to: &Move) -> Made<Body> {
        let (e, _) = self.get(Some(f), 0)?;
        let part = |k: usize| e.params.get(k).and_then(Param::as_entity);
        let skin = self.skin(self.get(part(0), 0)?.1, to, 0)?;
        let mut rings = Vec::new();
        for l in e.params.iter().skip(3).filter_map(Param::as_entity) {
            let (l, _) = self.get(Some(l), 0)?;
            let mut p = Next {
                of: &l.params,
                at: 0,
            };
            let mut ring = Vec::new();
            for _ in 0..p.count()? {
                let kind = p.int()?;
                let list = l.params.get(p.at).and_then(Param::as_entity);
                p.at += 1;
                let (which, along) = (p.int()?, p.int()? == 1);
                let more = p.count()?;
                p.at += 2 * more;
                // A vertex by itself is a pole.
                if kind == 1 {
                    continue;
                }
                let (list, _) = self.get(list, 0)?;
                let at = 1 + 5 * (which.max(1) as usize - 1);
                let c = list.params.get(at).and_then(Param::as_entity);
                ring.extend(turned(self.chain(self.get(c, 0)?.1, to)?, !along));
            }
            if !ring.is_empty() {
                rings.push(ring);
            }
        }
        if rings.is_empty() {
            let s = skin.spline.ok_or("a face without an outline")?;
            return Ok(Body::sheet(&s, self.tolerance));
        }
        self.face(&skin, &rings)
    }
}

/// A turn about an axis.
fn about(o: V3, z: V3, angle: f64) -> Move {
    let (s, c) = angle.sin_cos();
    let turn = |v: V3| {
        let k = v3::scale(z, v3::dot(z, v) * (1.0 - c));
        v3::add(v3::add(v3::scale(v, c), v3::scale(v3::cross(z, v), s)), k)
    };
    let col = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(turn);
    let turn = Move {
        turn: [0, 1, 2].map(|r| [col[0][r], col[1][r], col[2][r]]),
        by: [0.0; 3],
    };
    Move {
        by: v3::sub(o, turn.way(o)),
        ..turn
    }
}

/// The round or flat surface that a curve turned about an axis is, if it is
/// one.
fn round(c: &NurbsCurve, o: V3, z: V3) -> Option<Surface> {
    let p: Vec<V3> = (0..=8)
        .map(|k| c.point(c.param_at(k as f64 / 8.0)))
        .collect();
    let size = p.iter().map(|q| v3::dist(*q, o)).fold(0.0, f64::max);
    let near = 1e-7 * size;
    let high = |q: V3| v3::dot(v3::sub(q, o), z);
    let wide = |q: V3| v3::norm(v3::sub(v3::sub(q, o), v3::scale(z, high(q))));
    let (a, b) = (p[0], p[8]);
    let way = v3::normalize(v3::sub(b, a));
    let straight = way.is_some_and(|d| {
        let off = |q: &V3| v3::norm(v3::cross(v3::sub(*q, a), d)) <= near;
        p.iter().all(off)
    });
    if straight {
        let d = way?;
        // In one plane with the axis, or it is a hyperboloid.
        if v3::dot(v3::cross(d, z), v3::sub(a, o)).abs() > near {
            return None;
        }
        let (dw, dh) = (wide(b) - wide(a), high(b) - high(a));
        // Not through the axis.
        if v3::dot(
            v3::sub(v3::sub(a, o), v3::scale(z, high(a))),
            v3::sub(v3::sub(b, o), v3::scale(z, high(b))),
        ) < -near * size
        {
            return None;
        }
        if dh.abs() <= near {
            return Some(Surface::plane(v3::add(o, v3::scale(z, high(a))), z));
        }
        if dw.abs() <= near {
            return Some(Surface::cylinder(o, z, wide(a)));
        }
        let apex = high(a) - wide(a) * dh / dw;
        let up = if dw * dh > 0.0 { z } else { v3::scale(z, -1.0) };
        return Some(Surface::cone(
            v3::add(o, v3::scale(z, apex)),
            up,
            (dw / dh).abs().atan(),
        ));
    }
    // An arc in a plane with the axis.
    let (m, r) = circle_of(p[0], p[4], p[8]).or_else(|| circle_of(p[0], p[3], p[6]))?;
    if p.iter().any(|q| (v3::dist(*q, m) - r).abs() > near) {
        return None;
    }
    let flat = |q: &V3| {
        let n = v3::cross(z, v3::sub(p[0], o));
        let n = v3::normalize(n).or_else(|| v3::normalize(v3::cross(z, v3::sub(p[4], o))));
        n.is_some_and(|n| v3::dot(n, v3::sub(*q, o)).abs() <= near)
    };
    if !p.iter().all(flat) {
        return None;
    }
    let centre = v3::add(o, v3::scale(z, high(m)));
    if wide(m) <= near {
        return Some(Surface::sphere(centre, r).with_axis(z));
    }
    (wide(m) > r + near).then(|| Surface::torus(centre, z, wide(m), r))
}

/// The plane or cylinder that a curve pushed along is, if it is one.
fn pipe(c: &NurbsCurve, by: V3) -> Option<Surface> {
    let p: Vec<V3> = (0..=8)
        .map(|k| c.point(c.param_at(k as f64 / 8.0)))
        .collect();
    let z = v3::normalize(by)?;
    let size = p.iter().map(|q| v3::dist(*q, p[0])).fold(0.0, f64::max);
    let near = 1e-7 * size;
    // Flat where no place on it is off the plane of its way and the furthest.
    let far = p
        .iter()
        .max_by(|a, b| v3::dist(**a, p[0]).total_cmp(&v3::dist(**b, p[0])))?;
    if let Some(n) = v3::normalize(v3::cross(v3::sub(*far, p[0]), z))
        && p.iter()
            .all(|q| v3::dot(v3::sub(*q, p[0]), n).abs() <= near)
    {
        return Some(Surface::plane(p[0], n));
    }
    let level = |q: V3| v3::sub(q, v3::scale(z, v3::dot(v3::sub(q, p[0]), z)));
    let (m, r) = circle_of(level(p[0]), level(p[3]), level(p[6]))?;
    let on = |q: &V3| (v3::dist(level(*q), m) - r).abs() <= near;
    // Square to its way, or it is an ellipse's.
    p.iter().all(on).then(|| Surface::cylinder(m, z, r))
}

fn circle_of(a: V3, b: V3, c: V3) -> Option<(V3, f64)> {
    let (u, v) = (v3::sub(b, a), v3::sub(c, a));
    let n = v3::cross(u, v);
    let l = v3::dot(n, n);
    if l <= 1e-20 * v3::dot(u, u) * v3::dot(v, v) || l == 0.0 {
        return None;
    }
    let to = v3::add(
        v3::scale(v3::cross(n, u), v3::dot(v, v)),
        v3::scale(v3::cross(v, n), v3::dot(u, u)),
    );
    let to = v3::scale(to, 0.5 / l);
    Some((v3::add(a, to), v3::norm(to)))
}

/// A cubic in powers of what is past its start, over `h`, by control points.
fn power(c: [f64; 4], h: f64) -> [f64; 4] {
    let (b, c2, d) = (c[1] * h, c[2] * h * h, c[3] * h * h * h);
    let a = c[0];
    [a, a + b / 3.0, a + 2.0 * b / 3.0 + c2 / 3.0, a + b + c2 + d]
}

fn polyline(p: &[V3]) -> Made<NurbsCurve> {
    if p.len() < 2 {
        return no("a curve through too few places");
    }
    let mut knots = vec![0.0];
    knots.extend((0..p.len()).map(|i| i as f64));
    knots.push(p.len() as f64 - 1.0);
    NurbsCurve::new(1, knots, p, None).map_err(|e| format!("it is no curve: {e}"))
}

fn backwards(c: &NurbsCurve) -> NurbsCurve {
    let k = c.knots();
    let sum = k[0] + k[k.len() - 1];
    let knots = k.iter().rev().map(|x| sum - x).collect();
    let cw = c.homogeneous().iter().rev().copied().collect();
    NurbsCurve::from_homogeneous(c.degree(), knots, cw).unwrap_or_else(|_| c.clone())
}

fn turned(c: Vec<NurbsCurve>, back: bool) -> Vec<NurbsCurve> {
    if back {
        c.iter().rev().map(backwards).collect()
    } else {
        c
    }
}

/// The part of a curve between two parameters.
fn stretch(c: NurbsCurve, a: f64, b: f64) -> NurbsCurve {
    let d = c.domain();
    let edge = 1e-9 * (d.1 - d.0);
    let mut c = c;
    if b < d.1 - edge
        && let Some((l, _)) = crate::nurbs::knot::split(&c, b)
    {
        c = l;
    }
    if a > d.0 + edge
        && let Some((_, r)) = crate::nurbs::knot::split(&c, a)
    {
        c = r;
    }
    c
}

/// Curves head to tail as one.
fn chained(all: &[NurbsCurve], tolerance: f64) -> Made<NurbsCurve> {
    let Some(first) = all.first() else {
        return no("a chain of no curves");
    };
    if all.len() == 1 {
        return Ok(first.clone());
    }
    let degree = all.iter().map(NurbsCurve::degree).max().unwrap_or(1);
    let (mut knots, mut control) = (vec![0.0; degree + 1], Vec::<V4>::new());
    let mut at = 0.0;
    for c in all {
        if let Some(e) = control.last() {
            let p = [e[0] / e[3], e[1] / e[3], e[2] / e[3]];
            let by = v3::dist(p, c.point(c.domain().0));
            if by > 10.0 * tolerance {
                return no(format!("the curves of a chain are {by} apart"));
            }
        }
        // As Beziers, so that each keeps its form whatever the next has.
        let c = crate::nurbs::knot::elevate_degree(c, degree - c.degree());
        for b in &crate::nurbs::knot::bezier_segments(&c) {
            let w = match control.last() {
                Some(e) => e[3] / b[0][3],
                None => 1.0,
            };
            let skip = usize::from(!control.is_empty());
            control.extend(b.iter().skip(skip).map(|h| h.map(|x| x * w)));
            at += 1.0;
            knots.extend(vec![at; degree]);
        }
    }
    knots.push(at);
    NurbsCurve::from_homogeneous(degree, knots, control).map_err(|e| format!("it is no curve: {e}"))
}

/// The four sides of a surface, going round.
fn sides(s: &NurbsSurface) -> Made<Vec<NurbsCurve>> {
    let n = 64;
    let go = |f: &dyn Fn(f64) -> (f64, f64)| -> Made<NurbsCurve> {
        let p: Vec<V3> = (0..=n)
            .map(|i| f(i as f64 / n as f64))
            .map(|(a, b)| s.param_at(a, b))
            .map(|(u, v)| s.point(u, v))
            .collect();
        let c = interpolate(&p, false).map_err(|e| format!("its side is none: {e}"))?;
        Ok(c.0)
    };
    Ok(vec![
        go(&|t| (t, 0.0))?,
        go(&|t| (1.0, t))?,
        go(&|t| (1.0 - t, 1.0))?,
        go(&|t| (0.0, 1.0 - t))?,
    ])
}

/// A conic arc: `A x² + B x y + C y² + D x + E y + F = 0` at a height, from one
/// place on it to another, against the clock.
fn conic(p: &mut Next) -> Made<NurbsCurve> {
    let c = p.reals(6)?;
    let z = p.real()?;
    let (s, e) = ([p.real()?, p.real()?], [p.real()?, p.real()?]);
    let bad = |e: crate::nurbs::NurbsError| format!("it is no curve: {e}");
    let det = 4.0 * c[0] * c[2] - c[1] * c[1];
    let big = (c[0].abs() + c[1].abs() + c[2].abs()).powi(2);
    if det > 1e-12 * big {
        // An ellipse: its middle, its two ways and how far it is along each.
        let m = [
            (c[1] * c[4] - 2.0 * c[2] * c[3]) / det,
            (c[1] * c[3] - 2.0 * c[0] * c[4]) / det,
        ];
        let f = c[5] + 0.5 * (c[3] * m[0] + c[4] * m[1]);
        let t = 0.5 * c[1].atan2(c[0] - c[2]);
        let (x, y) = ([t.cos(), t.sin()], [-t.sin(), t.cos()]);
        let q = |v: [f64; 2]| c[0] * v[0] * v[0] + c[1] * v[0] * v[1] + c[2] * v[1] * v[1];
        let (a, b) = ((-f / q(x)).sqrt(), (-f / q(y)).sqrt());
        if !(a > 0.0 && b > 0.0) {
            return no("an ellipse without a size");
        }
        let angle = |p: [f64; 2]| {
            let d = [p[0] - m[0], p[1] - m[1]];
            ((d[0] * y[0] + d[1] * y[1]) / b).atan2((d[0] * x[0] + d[1] * x[1]) / a)
        };
        let from = angle(s);
        let mut turn = (angle(e) - from).rem_euclid(TAU);
        if turn < 1e-9 {
            turn = TAU;
        }
        let one = arc(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            from,
            from + turn,
        );
        let cw = (one.homogeneous().iter())
            .map(|h| {
                let k = [0, 1].map(|k| a * h[0] * x[k] + b * h[1] * y[k] + m[k] * h[3]);
                [k[0], k[1], z * h[3], h[3]]
            })
            .collect();
        return NurbsCurve::from_homogeneous(2, one.knots().to_vec(), cw).map_err(bad);
    }
    // A parabola or hyperbola is one piece: its ends, where its lines there
    // meet, and how near to that it goes.
    let value = |p: [f64; 2]| {
        c[0] * p[0] * p[0]
            + c[1] * p[0] * p[1]
            + c[2] * p[1] * p[1]
            + c[3] * p[0]
            + c[4] * p[1]
            + c[5]
    };
    let slope = |p: [f64; 2]| {
        [
            2.0 * c[0] * p[0] + c[1] * p[1] + c[3],
            c[1] * p[0] + 2.0 * c[2] * p[1] + c[4],
        ]
    };
    let (g, h) = (slope(s), slope(e));
    let d = g[0] * h[1] - g[1] * h[0];
    let (gs, he) = (g[0] * s[0] + g[1] * s[1], h[0] * e[0] + h[1] * e[1]);
    if d == 0.0 {
        return no("a conic without a bend");
    }
    let m = [(gs * h[1] - he * g[1]) / d, (g[0] * he - h[0] * gs) / d];
    let half = [0.5 * (s[0] + e[0]), 0.5 * (s[1] + e[1])];
    // From between the ends towards there, where it goes through.
    let at = |t: f64| [0, 1].map(|k| half[k] + (m[k] - half[k]) * t);
    let (mut lo, mut hi) = (0.0, 1.0);
    if (value(at(0.0)) < 0.0) == (value(at(1.0)) < 0.0) {
        return no("the ends of a conic are not on it");
    }
    for _ in 0..80 {
        let t = 0.5 * (lo + hi);
        if (value(at(t)) < 0.0) == (value(at(0.0)) < 0.0) {
            lo = t;
        } else {
            hi = t;
        }
    }
    let t = 0.5 * (lo + hi);
    let weight = t / (1.0 - t);
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let points = [s, m, e].map(|p| [p[0], p[1], z]);
    NurbsCurve::new(2, knots, &points, Some(&[1.0, weight, 1.0])).map_err(bad)
}

#[cfg(test)]
mod tests;
