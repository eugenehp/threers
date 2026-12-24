//! The order a box goes together in, worked out from its parts' shapes and
//! from gravity.
//!
//! Every part is sampled into columns along each axis: for each cell of the
//! plane across the axis, how far the part's wood reaches along it. A part
//! can slide along `+a` past another unless, in some column they share, the
//! other's wood lies further along than its own begins. That is what fingers
//! do to each other, and what a tab in a slot does: wood that would have to
//! pass through wood. A part's hole leaves its column empty, so a wall slides
//! off a divider's tab through the slot the tab sits in.
//!
//! The box is then taken apart, which never paints itself into a corner:
//! taking a part away only ever frees the others. Each round removes the part
//! that would go in last among those left. It must be able to slide clear
//! along an axis. Lower is never clear, because the ground is there. It
//! should rest on something, the ground or a part left in, when it goes in
//! under gravity. Coming in from above beats coming in from the side, and a
//! lid comes last. A bent strip whose slots hold boards in every direction
//! is bent round them rather than slid. Reversed, that is the assembly: each
//! step a part brought in along a path that crosses no wood, onto something
//! that holds it up, or marked as needing a hand ([`AssemblyStep::held`]).
//!
//! The parts of a lid are glued up on their own first and go on as one.

use std::collections::HashMap;

use super::{region_area, signed_area, BoxPart, Placement, PlanarRegion, SlabGroup, EPS};

/// How a step's part moves in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// The first part, laid down.
    Place,
    /// Lowered in from above, under its own weight at the end.
    Lower,
    /// Pushed in from the side.
    Push,
    /// A lid slid along its slots.
    Slide,
    /// A strip bent round the boards it holds.
    Wrap,
}

/// One step of putting the box together.
#[derive(Clone, Debug, PartialEq)]
pub struct AssemblyStep {
    /// Indices into the parts: one, or a lid's parts together.
    pub parts: Vec<usize>,
    /// Unit vector from where the part ends up towards where it comes from.
    pub approach: [f64; 3],
    pub motion: Motion,
    /// Nothing holds it up yet: it needs a hand, or a spacer, until a later
    /// step locks it in.
    pub held: bool,
    /// What to do, in words.
    pub text: String,
}

/// The whole assembly, and what the box weighs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssemblyPlan {
    pub steps: Vec<AssemblyStep>,
    /// Grams.
    pub mass: f64,
    /// Centre of mass of the finished box, mm.
    pub centre: [f64; 3],
}

/// Off-grid offset of the cell centres, so they do not fall on the round
/// numbers boards meet at.
const OFFSET: f64 = 0.123;

/// For one axis: per cell of the plane across it, the reach of the wood
/// along it.
#[derive(Clone, Debug, Default)]
struct Columns {
    cells: HashMap<(i32, i32), [f64; 2]>,
}

impl Columns {
    fn add(&mut self, key: (i32, i32), lo: f64, hi: f64) {
        let c = self
            .cells
            .entry(key)
            .or_insert([f64::INFINITY, f64::NEG_INFINITY]);
        c[0] = c[0].min(lo);
        c[1] = c[1].max(hi);
    }
}

/// A part, or a glued-up lid, as columns along each axis.
struct Body {
    parts: Vec<usize>,
    columns: [Columns; 3],
    min_y: f64,
    centre: [f64; 3],
    volume: f64,
    wrapped: bool,
    lid: bool,
    name: String,
}

/// The two axes across `a`, in increasing order.
fn across(a: usize) -> (usize, usize) {
    match a {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

struct Grid {
    h: f64,
}

impl Grid {
    /// The cell a coordinate lies in.
    fn cell(&self, x: f64) -> i32 {
        ((x - OFFSET * self.h) / self.h).floor() as i32
    }

    fn centre(&self, i: i32) -> f64 {
        (i as f64 + 0.5 + OFFSET) * self.h
    }

    /// The cells whose centres lie in `lo`..`hi`.
    fn cells_in(&self, lo: f64, hi: f64) -> std::ops::RangeInclusive<i32> {
        let a = ((lo / self.h) - 0.5 - OFFSET).ceil() as i32;
        let b = ((hi / self.h) - 0.5 - OFFSET).floor() as i32;
        a..=b
    }

    fn key(&self, a: usize, w: [f64; 3]) -> (i32, i32) {
        let (p, q) = across(a);
        (self.cell(w[p]), self.cell(w[q]))
    }
}

/// Where the region's edges cross the line where coordinate `1 - along` is
/// `at`, sorted along it: the region is inside between each pair.
fn crossings(regions: &[PlanarRegion], along: usize, at: f64) -> Vec<f64> {
    let other = 1 - along;
    let mut xs = Vec::new();
    for ring in regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(r.holes.iter()))
    {
        for k in 0..ring.len() {
            let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
            if (a[other] > at) != (b[other] > at) {
                let t = (at - a[other]) / (b[other] - a[other]);
                xs.push(a[along] + t * (b[along] - a[along]));
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs
}

fn bounds(regions: &[PlanarRegion]) -> [[f64; 2]; 2] {
    super::bounds2(regions)
}

/// Area-weighted centre of a region in its plane.
fn region_centre(r: &PlanarRegion) -> [f64; 2] {
    let ring_moment = |ring: &[[f64; 2]]| {
        let (mut cx, mut cy) = (0.0, 0.0);
        for k in 0..ring.len() {
            let (p, q) = (ring[k], ring[(k + 1) % ring.len()]);
            let c = p[0] * q[1] - q[0] * p[1];
            cx += (p[0] + q[0]) * c;
            cy += (p[1] + q[1]) * c;
        }
        let a = signed_area(ring);
        // Moments of the ring with its area's sign made positive.
        let s = if a < 0.0 { -1.0 } else { 1.0 };
        ([s * cx / 6.0, s * cy / 6.0], a.abs())
    };
    let (m, a) = ring_moment(&r.outer);
    let (mut mx, mut my, mut area) = (m[0], m[1], a);
    for h in &r.holes {
        let (m, a) = ring_moment(h);
        mx -= m[0];
        my -= m[1];
        area -= a;
    }
    [mx / area.max(EPS), my / area.max(EPS)]
}

fn sample_part(p: &BoxPart, g: &Grid, cols: &mut [Columns; 3]) -> ([f64; 3], f64) {
    match &p.place {
        Placement::Flat { normal, min, max } => {
            let n = *normal;
            let (u, v) = super::plane_axes(n);
            let (n0, n1) = (min[n], max[n]);
            let b = bounds(&p.regions);
            let world = |pu: f64, pv: f64, pn: f64| {
                let mut w = [0.0; 3];
                w[u] = pu;
                w[v] = pv;
                w[n] = pn;
                w
            };
            let thick: Vec<f64> = g.cells_in(n0, n1).map(|i| g.centre(i)).collect();
            // Rows across v: the wood's cells through the board (along n)
            // and its reach along u.
            for jv in g.cells_in(b[0][1], b[1][1]) {
                let cv = g.centre(jv);
                let xs = crossings(&p.regions, 0, cv);
                if xs.len() < 2 {
                    continue;
                }
                for pair in xs.as_chunks::<2>().0 {
                    for iu in g.cells_in(pair[0], pair[1]) {
                        let w = world(g.centre(iu), cv, 0.5 * (n0 + n1));
                        cols[n].add(g.key(n, w), n0, n1);
                    }
                }
                for &cn in &thick {
                    let w = world(0.0, cv, cn);
                    cols[u].add(g.key(u, w), xs[0], xs[xs.len() - 1]);
                }
            }
            // Columns along v.
            for iu in g.cells_in(b[0][0], b[1][0]) {
                let cu = g.centre(iu);
                let ys = crossings(&p.regions, 1, cu);
                if ys.len() < 2 {
                    continue;
                }
                for &cn in &thick {
                    let w = world(cu, 0.0, cn);
                    cols[v].add(g.key(v, w), ys[0], ys[ys.len() - 1]);
                }
            }
            let area: f64 = p.regions.iter().map(region_area).sum();
            let mut c = [0.0; 2];
            for r in &p.regions {
                let rc = region_centre(r);
                let a = region_area(r);
                c[0] += rc[0] * a;
                c[1] += rc[1] * a;
            }
            let c = [c[0] / area.max(EPS), c[1] / area.max(EPS)];
            (world(c[0], c[1], 0.5 * (n0 + n1)), area * (n1 - n0))
        }
        Placement::Wrapped(w) => {
            // Points through the bent wood, each filling the cell it is in.
            let step = 0.5 * g.h;
            let b = bounds(&p.regions);
            let depths = [
                w.thickness / 6.0,
                0.5 * w.thickness,
                5.0 * w.thickness / 6.0,
            ];
            let (mut sum, mut count) = ([0.0; 3], 0usize);
            let rows = ((b[1][1] - b[0][1]) / step).ceil() as usize;
            for r in 0..rows {
                let y = b[0][1] + (r as f64 + 0.5) * step;
                let xs = crossings(&p.regions, 0, y);
                for pair in xs.as_chunks::<2>().0 {
                    let n = ((pair[1] - pair[0]) / step).ceil() as usize;
                    for k in 0..n {
                        let x = pair[0] + (k as f64 + 0.5) * step;
                        for &d in &depths {
                            let q = w.world(x, y, d);
                            for (a, col) in cols.iter_mut().enumerate() {
                                col.add(g.key(a, q), q[a], q[a]);
                            }
                            for k in 0..3 {
                                sum[k] += q[k];
                            }
                            count += 1;
                        }
                    }
                }
            }
            let c = sum.map(|s| s / count.max(1) as f64);
            (c, p.area() * w.thickness)
        }
    }
}

/// The six directions a part can leave along: axis and sign.
const DIRS: [(usize, f64); 6] = [
    (1, 1.0),
    (0, 1.0),
    (0, -1.0),
    (2, 1.0),
    (2, -1.0),
    (1, -1.0),
];

/// Whether `q`'s wood lies in the way of `p` sliding along `(axis, sign)`.
fn blocks(p: &Body, q: &Body, axis: usize, sign: f64, eps: f64) -> bool {
    let (pc, qc) = (&p.columns[axis].cells, &q.columns[axis].cells);
    let (small, other, p_small) = if pc.len() <= qc.len() {
        (pc, qc, true)
    } else {
        (qc, pc, false)
    };
    small.iter().any(|(key, a)| {
        let Some(b) = other.get(key) else {
            return false;
        };
        let (pr, qr) = if p_small { (a, b) } else { (b, a) };
        if sign > 0.0 {
            qr[1] > pr[0] + eps
        } else {
            qr[0] < pr[1] - eps
        }
    })
}

/// Where a part comes in from, as the end of a sentence.
fn from_side(approach: [f64; 3]) -> &'static str {
    match approach {
        [x, _, _] if x > 0.5 => "from the right",
        [x, _, _] if x < -0.5 => "from the left",
        [_, _, z] if z > 0.5 => "from the front",
        [_, _, z] if z < -0.5 => "from behind",
        _ => "from above",
    }
}

/// A part's name as the object of a sentence: "the front wall", "the
/// bottom", "divider 1 (across)".
fn noun(name: &str) -> String {
    match name {
        "front" | "back" | "left" | "right" => format!("the {name} wall"),
        "sliding lid" => "the lid".to_string(),
        _ if name.starts_with("divider") => name.to_string(),
        _ => format!("the {name}"),
    }
}

/// Plans the assembly of the parts, and weighs them at `density` kg/m³.
pub fn plan_assembly(parts: &[BoxPart], density: f64) -> AssemblyPlan {
    let t_min = parts
        .iter()
        .map(|p| p.thickness)
        .fold(f64::INFINITY, f64::min);
    let extent = parts
        .iter()
        .flat_map(|p| p.regions.iter().flat_map(|r| r.outer.iter()))
        .fold(0.0f64, |m, q| m.max(q[0].abs()).max(q[1].abs()));
    // A third of a board, enough to see fingers and slots; coarser on a very
    // large box, so the work stays bounded.
    let g = Grid {
        h: (t_min / 3.0).clamp(0.4, 2.0).max(2.0 * extent / 500.0),
    };
    let eps = 0.05 * g.h;

    // A lid is glued up first and goes on whole.
    let mut bodies: Vec<Body> = Vec::new();
    let mut lid: Option<usize> = None;
    for (i, p) in parts.iter().enumerate() {
        if p.regions.is_empty() {
            continue;
        }
        let k = if let (SlabGroup::Lid, Some(k)) = (p.group, lid) {
            k
        } else {
            bodies.push(Body {
                parts: Vec::new(),
                columns: Default::default(),
                min_y: f64::INFINITY,
                centre: [0.0; 3],
                volume: 0.0,
                wrapped: false,
                lid: p.group == SlabGroup::Lid,
                name: if p.group == SlabGroup::Lid {
                    "lid".into()
                } else {
                    p.name.clone()
                },
            });
            if p.group == SlabGroup::Lid {
                lid = Some(bodies.len() - 1);
            }
            bodies.len() - 1
        };
        let b = &mut bodies[k];
        b.parts.push(i);
        let (c, vol) = sample_part(p, &g, &mut b.columns);
        let total = b.volume + vol;
        for a in 0..3 {
            b.centre[a] = (b.centre[a] * b.volume + c[a] * vol) / total.max(EPS);
        }
        b.volume = total;
        b.wrapped |= matches!(p.place, Placement::Wrapped(_));
        b.min_y = b.min_y.min(match &p.place {
            Placement::Flat { min, .. } => min[1],
            Placement::Wrapped(w) => w.y0,
        });
    }
    if bodies.iter().filter(|b| b.lid).count() == 1 {
        let k = bodies.iter().position(|b| b.lid).expect("lid");
        if bodies[k].parts.len() == 1 {
            bodies[k].name = parts[bodies[k].parts[0]].name.clone();
        }
    }

    // Which body is in the way of which, along each direction.
    let n = bodies.len();
    let mut blocked = vec![[false; 6]; n * n];
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            for (d, &(axis, sign)) in DIRS.iter().enumerate() {
                blocked[i * n + j][d] = blocks(&bodies[i], &bodies[j], axis, sign, eps);
            }
        }
    }

    // Taken apart: each round, the part that goes in last among those left.
    let mut left: Vec<usize> = (0..n).collect();
    let mut removed: Vec<(usize, Option<usize>, bool)> = Vec::new();
    while !left.is_empty() {
        let mut best: Option<(f64, usize, Option<usize>, bool)> = None;
        for &p in &left {
            let others = left.iter().copied().filter(|&q| q != p);
            let free = |d: usize| others.clone().all(|q| !blocked[p * n + q][d]);
            let on_ground = bodies[p].min_y <= 1e-6;
            let held_up = on_ground || others.clone().any(|q| blocked[p * n + q][5]);
            // Lower is never clear: the ground is there.
            let mut options: Vec<(f64, Option<usize>)> = (0..5)
                .filter(|&d| free(d))
                .map(|d| {
                    let (axis, sign) = DIRS[d];
                    let pref = if axis == 1 {
                        30.0
                    } else {
                        20.0 + if axis == 2 { 0.5 * sign } else { 0.0 }
                    };
                    (pref, Some(d))
                })
                .collect();
            if options.is_empty() && bodies[p].wrapped {
                options.push((10.0, None));
            }
            let Some(&(pref, d)) = options.iter().max_by(|a, b| a.0.total_cmp(&b.0)) else {
                continue;
            };
            let c = bodies[p].centre;
            let score = pref
                + if bodies[p].lid { 1000.0 } else { 0.0 }
                + if held_up { 50.0 } else { 0.0 }
                + 0.01 * c[1]
                + 0.001 * c[2]
                // Ties go in from left to right.
                + 0.0001 * c[0];
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, p, d, !held_up));
            }
        }
        let (p, d, held) = match best {
            Some((_, p, d, held)) => (p, d, held),
            // Nothing slides clear: should not happen; lift the one least
            // in the way so the plan still ends.
            None => {
                let p = *left
                    .iter()
                    .min_by_key(|&&p| {
                        left.iter()
                            .filter(|&&q| q != p && blocked[p * n + q][0])
                            .count()
                    })
                    .expect("a part left");
                (p, Some(0), true)
            }
        };
        removed.push((p, d, held));
        left.retain(|&q| q != p);
    }

    let mut steps = Vec::new();
    for (k, &(p, d, held)) in removed.iter().rev().enumerate() {
        let b = &bodies[p];
        let approach = match d {
            Some(d) => {
                let (axis, sign) = DIRS[d];
                let mut v = [0.0; 3];
                v[axis] = sign;
                v
            }
            None => [0.0, 1.0, 0.0],
        };
        let motion = match d {
            None => Motion::Wrap,
            _ if k == 0 => Motion::Place,
            Some(0) => Motion::Lower,
            _ if b.lid => Motion::Slide,
            _ => Motion::Push,
        };
        let name = noun(&b.name);
        let glued = b.lid && b.parts.len() > 1;
        let mut text = match motion {
            Motion::Place => format!("Lay {name} down"),
            Motion::Lower if glued => "Glue the lid up on its own, then lower it on".to_string(),
            Motion::Lower => format!("Lower {name} in from above"),
            Motion::Push => format!("Push {name} on {}", from_side(approach)),
            Motion::Slide => format!("Slide {name} in {}", from_side(approach)),
            Motion::Wrap => format!(
                "Bend {name} round the boards, one corner at a time, tabs into its slots, and close the comb joint at the back"
            ),
        };
        let mut chars = text.chars();
        if let Some(c) = chars.next() {
            text = c.to_uppercase().chain(chars).collect();
        }
        if held {
            text.push_str(if k == 0 {
                ", raised on spacers: the wall holds it up later"
            } else {
                ", and hold it there until the next part locks it in"
            });
        }
        steps.push(AssemblyStep {
            parts: b.parts.clone(),
            approach,
            motion,
            held,
            text,
        });
    }

    // Grams: mm³ × kg/m³ × 1e-6.
    let volume: f64 = bodies.iter().map(|b| b.volume).sum();
    let mut centre = [0.0; 3];
    for b in &bodies {
        for a in 0..3 {
            centre[a] += b.centre[a] * b.volume / volume.max(EPS);
        }
    }
    AssemblyPlan {
        steps,
        mass: volume * density * 1e-6,
        centre,
    }
}
