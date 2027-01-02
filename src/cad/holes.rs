//! Holes found in a solid, whoever made it.

use super::dimension::DimensionStyle;
use super::history::Part;
use super::reshape::edge_faces;
use crate::brep::{Body, Surface};
use crate::nurbs::{v3, V3};
use std::f64::consts::TAU;

/// A length of a hole, of one shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoleStep {
    Bore {
        diameter: f64,
        depth: f64,
    },
    /// From one diameter to another, further in.
    Cone {
        from: f64,
        to: f64,
        depth: f64,
    },
}

impl HoleStep {
    pub(super) fn depth(&self) -> f64 {
        match self {
            HoleStep::Bore { depth, .. } | HoleStep::Cone { depth, .. } => *depth,
        }
    }
}

/// A round hole that [`holes`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundHole {
    /// The middle of its mouth; the wider one of a hole right through.
    pub at: V3,
    /// Out of it.
    pub axis: V3,
    /// Of its narrowest bore.
    pub diameter: f64,
    /// How far down that bore ends, from the mouth.
    pub depth: f64,
    pub through: bool,
    /// From the mouth in, without the point a drill leaves.
    pub steps: Vec<HoleStep>,
    /// The name of its thread: `"M6"`.
    pub thread: Option<String>,
    /// Its round faces.
    pub faces: Vec<usize>,
}

impl FoundHole {
    /// `"⌀6 through, ⌀11 × 5 deep"`: the bore, and what is at its mouths.
    pub fn says(&self, style: &DimensionStyle) -> String {
        let bore = |s: &HoleStep| matches!(s, HoleStep::Bore { diameter, .. } if (diameter - self.diameter).abs() < 1e-6 * self.diameter);
        let size = match &self.thread {
            Some(t) => t.clone(),
            None => format!("⌀{}", style.length(self.diameter)),
        };
        let mut out = match self.through {
            true => format!("{size} through"),
            false => format!("{size} × {} deep", style.length(self.depth)),
        };
        let last = self.steps.len().saturating_sub(1);
        let narrow = self.steps.iter().position(bore).unwrap_or(0);
        for (i, s) in self.steps.iter().enumerate().filter(|s| !bore(s.1)) {
            out += &match *s {
                HoleStep::Bore { diameter, depth } => {
                    format!(
                        ", ⌀{} × {} deep",
                        style.length(diameter),
                        style.length(depth)
                    )
                }
                HoleStep::Cone { from, to, depth } => {
                    let angle = 2.0 * (0.5 * (from - to).abs()).atan2(depth);
                    let angle = format!("{:.1}", angle.to_degrees());
                    let angle = angle.trim_end_matches('0').trim_end_matches('.');
                    format!(", ⌀{} × {angle}°", style.length(from.max(to)))
                }
            };
            if i > narrow && i == last && self.through {
                out += " from behind";
            }
        }
        out
    }
}

/// A round face looking in on its axis.
struct Inner {
    face: usize,
    /// Along the axis, and the radius there.
    ends: [(f64, f64); 2],
    cone: bool,
    /// The angles there are points at.
    angles: Vec<f64>,
}

/// The round holes in a part: bores right round, with the wider bores and
/// cones in line with them. Slots and rounded corners are none, nor are
/// hollows with no mouth.
pub fn holes(part: &Part, tolerance: f64) -> Vec<FoundHole> {
    let mut all = bores(&part.body, tolerance);
    for h in &mut all {
        h.thread = h.faces.iter().find_map(|f| {
            let name = &part.names[*f];
            let mut t = part.threads.iter();
            t.find(|t| t.inside && t.face == *name).map(|t| t.name())
        });
    }
    all
}

/// Without their threads.
pub(super) fn bores(body: &Body, tolerance: f64) -> Vec<FoundHole> {
    let size = super::reshape::size_of(body.vertices());
    let uses = edge_faces(body);
    // By the line they are about: a point on it, and its way.
    let mut lines: Vec<(V3, V3, Vec<Inner>)> = Vec::new();
    for (i, f) in body.faces().iter().enumerate().filter(|f| f.1.flipped) {
        let (on, axis, cone) = match body.surfaces()[f.surface] {
            Surface::Cylinder { origin, axis, .. } => (origin, axis, false),
            Surface::Cone { apex, axis, .. } => (apex, axis, true),
            _ => continue,
        };
        let found = lines.iter().position(|(o, a, _)| {
            v3::norm(v3::cross(*a, axis)) < 1e-6
                && v3::norm(v3::cross(v3::sub(on, *o), *a)) < 1e-6 * size + 0.1 * tolerance
        });
        let k = found.unwrap_or_else(|| {
            lines.push((on, axis, Vec::new()));
            lines.len() - 1
        });
        let (o, a, all) = &mut lines[k];
        let x = crate::nurbs::construct::perpendicular(*a);
        let y = v3::cross(*a, x);
        let mut ends = [(f64::MAX, 0.0), (f64::MIN, 0.0)];
        let mut angles = Vec::new();
        for &v in f.edges.iter().flat_map(|&e| &body.edges()[e].vertices) {
            let d = v3::sub(body.vertices()[v], *o);
            let t = v3::dot(d, *a);
            let (p, q) = (v3::dot(d, x), v3::dot(d, y));
            let r = p.hypot(q);
            if t < ends[0].0 {
                ends[0] = (t, r);
            }
            if t > ends[1].0 {
                ends[1] = (t, r);
            }
            if r > tolerance {
                angles.push(q.atan2(p));
            }
        }
        // The point of a cone is no vertex where its one edge is its rim.
        if cone && ends[1].0 - ends[0].0 <= tolerance {
            let d = v3::dot(v3::sub(on, *o), *a);
            if d < ends[0].0 {
                ends[0] = (d, 0.0);
            } else {
                ends[1] = (d, 0.0);
            }
        }
        if ends[0].0 < ends[1].0 {
            all.push(Inner {
                face: i,
                ends,
                cone,
                angles,
            });
        }
    }
    let mut out = Vec::new();
    for (o, a, mut all) in lines {
        all.sort_by(|a, b| a.ends[0].0.total_cmp(&b.ends[0].0));
        // Pieces of one length of it, then lengths that run on.
        let mut steps: Vec<Vec<Inner>> = Vec::new();
        for i in all {
            let one = steps.iter_mut().find(|s| {
                s[0].cone == i.cone
                    && (0..2).all(|k| {
                        let (p, q) = (s[0].ends[k], i.ends[k]);
                        (p.0 - q.0).abs() <= 4.0 * tolerance && (p.1 - q.1).abs() <= 4.0 * tolerance
                    })
            });
            match one {
                Some(s) => s.push(i),
                None => steps.push(vec![i]),
            }
        }
        steps.retain(|s| {
            let mut all: Vec<f64> = s.iter().flat_map(|i| i.angles.iter().copied()).collect();
            all.sort_by(f64::total_cmp);
            let Some((first, last)) = all.first().zip(all.last()) else {
                return false;
            };
            let gap = all.windows(2).map(|w| w[1] - w[0]);
            gap.fold(first + TAU - last, f64::max) < 1.7
        });
        let mut runs: Vec<Vec<Vec<Inner>>> = Vec::new();
        for s in steps {
            match runs.last_mut() {
                Some(r)
                    if (r[r.len() - 1][0].ends[1].0 - s[0].ends[0].0).abs() <= 4.0 * tolerance =>
                {
                    r.push(s)
                }
                _ => runs.push(vec![s]),
            }
        }
        for run in runs {
            let own: Vec<usize> = run.iter().flatten().map(|i| i.face).collect();
            // The face after it looks the way out.
            let open = |s: &[Inner], end: usize| {
                let t = s[0].ends[end].0;
                let way = if end == 0 { -1.0 } else { 1.0 };
                let edges = s.iter().flat_map(|i| &body.faces()[i.face].edges);
                edges.copied().any(|e| {
                    let v = &body.edges()[e].vertices;
                    let at = |v: usize| v3::dot(v3::sub(body.vertices()[v], o), a);
                    let Some(&v) = v.iter().find(|v| (at(**v) - t).abs() <= 1e-6 * size) else {
                        return false;
                    };
                    let p = body.vertices()[v];
                    uses[e].iter().filter(|g| !own.contains(g)).any(|&g| {
                        let g = &body.faces()[g];
                        let s = &body.surfaces()[g.surface];
                        let n = s.invert(p).and_then(|(u, v)| s.normal(u, v));
                        let out = if g.flipped { -way } else { way };
                        n.is_some_and(|n| v3::dot(n, a) * out > 0.1)
                    })
                })
            };
            let (low, high) = (open(&run[0], 0), open(&run[run.len() - 1], 1));
            let wide = |k: usize| {
                let s = if k == 0 { &run[0] } else { &run[run.len() - 1] };
                s[0].ends[k].1
            };
            // From the mouth in.
            let up = match (low, high) {
                (false, false) => continue,
                (true, true) => wide(1) >= wide(0) - tolerance,
                _ => high,
            };
            let (way, mut run) = (if up { 1.0 } else { -1.0 }, run);
            if up {
                run.reverse();
            }
            let (mouth, foot) = if up { (1, 0) } else { (0, 1) };
            let top = run[0][0].ends[mouth].0;
            let narrowest = run.iter().filter(|s| !s[0].cone);
            let Some(narrow) = narrowest.min_by(|a, b| a[0].ends[0].1.total_cmp(&b[0].ends[0].1))
            else {
                continue;
            };
            let diameter = 2.0 * narrow[0].ends[0].1;
            let depth = (top - narrow[0].ends[foot].0) * way;
            let mut steps: Vec<HoleStep> = Vec::new();
            for s in &run {
                let (near, far) = (s[0].ends[mouth], s[0].ends[foot]);
                let depth = (near.0 - far.0).abs();
                steps.push(match s[0].cone {
                    false => HoleStep::Bore {
                        diameter: 2.0 * near.1,
                        depth,
                    },
                    true => HoleStep::Cone {
                        from: 2.0 * near.1,
                        to: 2.0 * far.1,
                        depth,
                    },
                });
            }
            let through = low && high;
            if !through
                && let Some(HoleStep::Cone { to, .. }) = steps.last()
                && *to <= 2.0 * tolerance
            {
                steps.pop();
            }
            debug_assert!(steps.iter().all(|s| s.depth() >= 0.0));
            out.push(FoundHole {
                at: v3::add(o, v3::scale(a, top)),
                axis: v3::scale(a, way),
                diameter,
                depth,
                through,
                steps,
                thread: None,
                faces: own,
            });
        }
    }
    out.sort_by_key(|h| h.faces.iter().min().copied());
    out
}
