//! Flat parts laid on sheets so that little is left over.

use super::unfold::{FlatCurve, FlatSheet};
use super::CadError;
use crate::geometries::finger_box::{offset_round, region_area, regions_minus_rings, PlanarRegion};
use std::collections::HashMap;

type V2 = [f64; 2];

/// A flat part to cut, and how often.
#[derive(Debug, Clone)]
pub struct NestPart {
    pub outline: PlanarRegion,
    pub count: usize,
    /// How it may be turned, in radians; none is as it is. `[0, π]` keeps to
    /// the grain of a sheet.
    pub turns: Vec<f64>,
}

impl NestPart {
    /// Turned by quarters.
    pub fn new(outline: PlanarRegion, count: usize) -> NestPart {
        NestPart {
            outline,
            count,
            turns: (0..4)
                .map(|i| f64::from(i) * std::f64::consts::FRAC_PI_2)
                .collect(),
        }
    }

    /// Of an unfolded sheet, its curves to within `tolerance`.
    pub fn of_sheet(sheet: &FlatSheet, count: usize, tolerance: f64) -> NestPart {
        let ring = |o: &Vec<FlatCurve>| -> Vec<V2> {
            o.iter()
                .flat_map(|c| {
                    let mut p = c.points(tolerance);
                    p.pop();
                    p
                })
                .collect()
        };
        let mut rings = sheet.outlines.iter().map(ring);
        let outer = rings.next().unwrap_or_default();
        NestPart::new(
            PlanarRegion {
                outer,
                holes: rings.collect(),
            },
            count,
        )
    }
}

/// The sheets, and what is kept free on them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nesting {
    /// Of each sheet. Parts are laid from its lower left.
    pub size: V2,
    /// Between parts: the width of the cut and some.
    pub gap: f64,
    /// Along the sheet's edges.
    pub margin: f64,
    /// How closely outlines are followed, and by how much the gap may be
    /// short, so that parts fit which just touch.
    pub tolerance: f64,
}

/// Where a part lies: turned about its own origin, then moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Laid {
    /// By its number in what was given.
    pub part: usize,
    pub sheet: usize,
    pub turn: f64,
    pub at: V2,
}

impl Laid {
    /// Where a point of the part is on the sheet.
    pub fn point(&self, p: V2) -> V2 {
        let p = turned(p, self.turn);
        [p[0] + self.at[0], p[1] + self.at[1]]
    }

    /// The part's outline on the sheet.
    pub fn outline(&self, part: &NestPart) -> PlanarRegion {
        let on = |r: &Vec<V2>| r.iter().map(|p| self.point(*p)).collect();
        PlanarRegion {
            outer: on(&part.outline.outer),
            holes: part.outline.holes.iter().map(on).collect(),
        }
    }
}

/// What [`nest`] made of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Nested {
    pub laid: Vec<Laid>,
    /// How much of each sheet is part.
    pub used: Vec<f64>,
    /// Parts that no sheet has room for, by number, once for each.
    pub left: Vec<usize>,
}

fn turned(p: V2, by: f64) -> V2 {
    let (s, c) = by.sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// A part one way round, grown by half the gap.
struct Shape {
    /// Its outline and its holes.
    rings: Vec<Vec<V2>>,
    lo: V2,
    hi: V2,
}

/// Lays parts on sheets: the largest first, each where it lies lowest and
/// then furthest left, in the holes of others too if they fit. This is not the
/// best there is, which no program finds for more than a few parts, but it is
/// always the same for the same parts.
///
/// ```
/// use threers::cad::{nest, NestPart, Nesting};
/// use threers::geometries::finger_box::PlanarRegion;
///
/// let square = PlanarRegion {
///     outer: vec![[0.0, 0.0], [48.0, 0.0], [48.0, 48.0], [0.0, 48.0]],
///     holes: vec![],
/// };
/// let sheet = Nesting { size: [100.0, 100.0], gap: 2.0, margin: 1.0, tolerance: 0.01 };
/// let done = nest(&[NestPart::new(square, 5)], &sheet)?;
/// // Four on the first sheet, and one on another.
/// assert_eq!(done.used.len(), 2);
/// assert!((done.used[0] - 4.0 * 0.48 * 0.48).abs() < 1e-9);
/// # Ok::<(), threers::cad::CadError>(())
/// ```
pub fn nest(parts: &[NestPart], on: &Nesting) -> Result<Nested, CadError> {
    let Nesting {
        size,
        gap,
        margin,
        tolerance,
    } = *on;
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return fail("the tolerance is not above 0");
    }
    if size.iter().any(|s| !(*s > 2.0 * margin && s.is_finite())) || !(margin >= 0.0) {
        return fail("the sheets have no room within their margin");
    }
    if !(gap >= 0.0 && gap.is_finite()) {
        return fail("the gap between parts is below 0");
    }
    let mut shapes: Vec<Vec<(f64, Shape)>> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let sound = p.outline.outer.len() > 2 && region_area(&p.outline) > 0.0;
        let all = p.outline.holes.iter().chain([&p.outline.outer]).flatten();
        if !sound || all.flatten().any(|c| !c.is_finite()) {
            return fail(format!("part {i} has no outline"));
        }
        let fine = 0.25 * tolerance;
        let grown = offset_round(std::slice::from_ref(&p.outline), 0.5 * gap, fine);
        let Some(grown) = grown
            .into_iter()
            .max_by(|a, b| region_area(a).total_cmp(&region_area(b)))
        else {
            return fail(format!("part {i} has no outline"));
        };
        let turns = if p.turns.is_empty() {
            &[0.0][..]
        } else {
            &p.turns
        };
        let ways = turns.iter().map(|&turn| {
            let on = |r: &Vec<V2>| -> Vec<V2> {
                thinned(r, fine)
                    .into_iter()
                    .map(|p| turned(p, turn))
                    .collect()
            };
            let outer = on(&grown.outer);
            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for p in &outer {
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            let rings = std::iter::once(outer).chain(grown.holes.iter().map(on));
            let rings = rings.filter(|r| r.len() > 2).collect();
            (turn, Shape { rings, lo, hi })
        });
        shapes.push(ways.collect());
    }
    let mut order: Vec<usize> = (0..parts.len())
        .flat_map(|i| std::iter::repeat_n(i, parts[i].count))
        .collect();
    let area: Vec<f64> = parts.iter().map(|p| region_area(&p.outline)).collect();
    order.sort_by(|a, b| area[*b].total_cmp(&area[*a]).then(a.cmp(b)));
    // Where one shape may not be from another's place: kept, as parts repeat.
    let mut kept: HashMap<[usize; 4], Vec<Vec<V2>>> = HashMap::new();
    let mut out = Nested::default();
    let mut on_sheet: Vec<Vec<(usize, usize, V2)>> = Vec::new();
    let mut cannot: Vec<bool> = vec![false; parts.len()];
    // A part that fits where it just touches is to fit.
    let slack = tolerance;
    let edge = margin - 0.5 * gap;
    for i in order {
        if cannot[i] {
            out.left.push(i);
            continue;
        }
        let mut found: Option<(usize, usize, V2)> = None;
        for s in 0..=on_sheet.len() {
            let mut best: Option<(V2, usize, V2)> = None;
            for (w, (_, shape)) in shapes[i].iter().enumerate() {
                let lo = [0, 1].map(|k| edge - shape.lo[k]);
                let hi = [0, 1].map(|k| size[k] - edge - shape.hi[k]);
                if (0..2).any(|k| hi[k] < lo[k] - 0.5 * slack) {
                    continue;
                }
                let mut cuts: Vec<Vec<V2>> = Vec::new();
                for &(j, v, at) in on_sheet.get(s).into_iter().flatten() {
                    let blocked = kept
                        .entry([j, v, i, w])
                        .or_insert_with(|| blocked(&shapes[j][v].1, shape));
                    let moved = |r: &Vec<V2>| -> Vec<V2> {
                        r.iter().map(|p| [p[0] + at[0], p[1] + at[1]]).collect()
                    };
                    cuts.extend(blocked.iter().map(moved));
                }
                let h = 0.5 * slack;
                let room = vec![
                    [lo[0] - h, lo[1] - h],
                    [hi[0] + h, lo[1] - h],
                    [hi[0] + h, hi[1] + h],
                    [lo[0] - h, hi[1] + h],
                ];
                for r in regions_minus_rings(&room, &cuts, 0.25 * slack) {
                    for p in r.outer.iter().chain(r.holes.iter().flatten()) {
                        let p = [0, 1].map(|k| p[k].max(lo[k]).min(hi[k].max(lo[k])));
                        // Its top, then its right.
                        let far = [p[1] + shape.hi[1], p[0] + shape.hi[0]];
                        let less = best.as_ref().is_none_or(|b| {
                            far[0] < b.0[0] - slack
                                || far[0] < b.0[0] + slack && far[1] < b.0[1] - 1e-9
                        });
                        if less {
                            best = Some((far, w, p));
                        }
                    }
                }
            }
            if let Some((_, w, at)) = best {
                found = Some((s, w, at));
                break;
            }
        }
        let Some((sheet, w, at)) = found else {
            cannot[i] = true;
            out.left.push(i);
            continue;
        };
        if sheet == on_sheet.len() {
            on_sheet.push(Vec::new());
            out.used.push(0.0);
        }
        on_sheet[sheet].push((i, w, at));
        out.used[sheet] += area[i] / (size[0] * size[1]);
        out.laid.push(Laid {
            part: i,
            sheet,
            turn: shapes[i][w].0,
            at,
        });
    }
    Ok(out)
}

/// Where the origin of `b` may not be, `a`'s being at 0: rings to be taken
/// together.
fn blocked(a: &Shape, b: &Shape) -> Vec<Vec<V2>> {
    let minus: Vec<V2> = b.rings[0].iter().map(|p| [-p[0], -p[1]]).collect();
    let mut out = Vec::new();
    // Where their outlines cross.
    for r in &a.rings {
        for (i, p) in r.iter().enumerate() {
            let q = r[(i + 1) % r.len()];
            for (k, u) in minus.iter().enumerate() {
                let v = minus[(k + 1) % minus.len()];
                let sum = |a: &V2, b: &V2| [a[0] + b[0], a[1] + b[1]];
                out.push(vec![sum(p, u), sum(&q, u), sum(&q, &v), sum(p, &v)]);
            }
        }
    }
    // Where one is inside the other. What is in a hole is in neither.
    let first = a.rings[0][0];
    out.push(
        minus
            .iter()
            .map(|p| [p[0] + first[0], p[1] + first[1]])
            .collect(),
    );
    let own = PlanarRegion {
        outer: a.rings[0].clone(),
        holes: a.rings[1..].to_vec(),
    };
    let moved = |r: &[V2]| -> Vec<V2> {
        r.iter()
            .map(|p| [p[0] + minus[0][0], p[1] + minus[0][1]])
            .collect()
    };
    let inner = PlanarRegion {
        outer: moved(&own.outer),
        holes: own.holes.iter().map(|h| moved(h)).collect(),
    };
    crate::geometries::finger_box::joined(&out, &inner)
}

/// A ring without the points that say less than `tolerance`.
fn thinned(r: &[V2], tolerance: f64) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::new();
    for (i, p) in r.iter().enumerate() {
        let next = r[(i + 1) % r.len()];
        if let Some(l) = out.last() {
            let d = [next[0] - l[0], next[1] - l[1]];
            let e = [p[0] - l[0], p[1] - l[1]];
            let long = d[0].hypot(d[1]);
            let off = (d[0] * e[1] - d[1] * e[0]).abs() / long.max(1e-300);
            let on = d[0] * e[0] + d[1] * e[1] > 0.0;
            if e[0].hypot(e[1]) < 0.1 * tolerance || on && off < 0.1 * tolerance {
                continue;
            }
        }
        out.push(*p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn ring(c: V2, r: f64) -> Vec<V2> {
        (0..48)
            .map(|i| f64::from(i) / 24.0 * PI)
            .map(|a| [c[0] + r * a.cos(), c[1] + r * a.sin()])
            .collect()
    }

    fn whole(outer: Vec<V2>) -> PlanarRegion {
        PlanarRegion {
            outer,
            holes: vec![],
        }
    }

    fn apart(a: &PlanarRegion, b: &PlanarRegion) -> f64 {
        let sides = |r: &PlanarRegion| -> Vec<[V2; 2]> {
            let rings = std::iter::once(&r.outer).chain(&r.holes);
            rings
                .flat_map(|r| {
                    (0..r.len())
                        .map(|i| [r[i], r[(i + 1) % r.len()]])
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let to = |p: V2, s: &[V2; 2]| {
            let d = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
            let e = [p[0] - s[0][0], p[1] - s[0][1]];
            let t = ((e[0] * d[0] + e[1] * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
            (e[0] - d[0] * t).hypot(e[1] - d[1] * t)
        };
        let mut least = f64::MAX;
        for s in sides(a) {
            for t in sides(b) {
                least = least.min(to(s[0], &t)).min(to(t[0], &s));
            }
        }
        least
    }

    fn check(parts: &[NestPart], on: &Nesting, done: &Nested) {
        let all: Vec<(usize, PlanarRegion)> = done
            .laid
            .iter()
            .map(|l| (l.sheet, l.outline(&parts[l.part])))
            .collect();
        for (i, (s, a)) in all.iter().enumerate() {
            for p in &a.outer {
                for k in 0..2 {
                    let near = on.margin - 0.01;
                    assert!(p[k] > near && p[k] < on.size[k] - near, "{p:?}");
                }
            }
            for (t, b) in &all[i + 1..] {
                if s != t {
                    continue;
                }
                assert!(apart(a, b) > on.gap - on.tolerance, "{}", apart(a, b));
                let inside =
                    |p: V2, r: &PlanarRegion| crate::geometries::finger_box::region_contains(r, p);
                // Not one in the other, its middle looked at as they may
                // touch.
                let mid = |r: &PlanarRegion| {
                    let (p, q) = (r.outer[0], r.outer[2]);
                    [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])]
                };
                let own = |r: &PlanarRegion| inside(mid(r), r);
                assert!(!(own(a) && inside(mid(a), b)) && !(own(b) && inside(mid(b), a)));
            }
        }
    }

    #[test]
    fn parts_lie_close_and_never_closer() {
        let l = whole(vec![
            [0.0, 0.0],
            [60.0, 0.0],
            [60.0, 20.0],
            [20.0, 20.0],
            [20.0, 60.0],
            [0.0, 60.0],
        ]);
        let washer = PlanarRegion {
            outer: ring([0.0; 2], 30.0),
            holes: vec![ring([0.0; 2], 18.0)],
        };
        let parts = vec![
            NestPart::new(l, 6),
            NestPart::new(washer, 2),
            NestPart::new(whole(ring([5.0, 5.0], 8.0)), 9),
        ];
        let on = Nesting {
            size: [200.0, 180.0],
            gap: 3.0,
            margin: 5.0,
            tolerance: 0.05,
        };
        let done = nest(&parts, &on).unwrap();
        assert_eq!((done.laid.len(), done.left.len()), (17, 0));
        check(&parts, &on, &done);
        // A small one lies in a washer.
        let of = |k: usize| done.laid.iter().filter(move |l| l.part == k);
        let within = of(1).any(|w| {
            of(2).any(|d| {
                let c = d.point([5.0, 5.0]);
                d.sheet == w.sheet && (c[0] - w.at[0]).hypot(c[1] - w.at[1]) < 8.0
            })
        });
        assert!(within);
        assert!(done.used.len() == 1, "{:?}", done.used);
        assert_eq!(nest(&parts, &on).unwrap(), done);
    }

    #[test]
    fn what_just_fits_fits() {
        let strip = whole(vec![[0.0, 0.0], [90.0, 0.0], [90.0, 10.0], [0.0, 10.0]]);
        let parts = [NestPart {
            turns: vec![],
            ..NestPart::new(strip, 9)
        }];
        let on = Nesting {
            size: [100.0, 100.0],
            gap: 0.0,
            margin: 5.0,
            tolerance: 0.01,
        };
        let done = nest(&parts, &on).unwrap();
        check(&parts, &on, &done);
        assert_eq!(done.used.len(), 1);
        // One a little longer does not.
        let long = whole(vec![[0.0, 0.0], [91.0, 0.0], [91.0, 10.0], [0.0, 10.0]]);
        let none = nest(&[NestPart::new(long, 2)], &on).unwrap();
        assert_eq!(none.left, [0, 0]);
        assert!(nest(&parts, &Nesting { margin: 60.0, ..on }).is_err());
        assert!(nest(&[NestPart::new(whole(vec![]), 1)], &on).is_err());
    }
}
