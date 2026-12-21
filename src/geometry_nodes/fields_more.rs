//! Fields that read a geometry's structure: Blur Attribute, Evaluate on
//! Domain, Sample Curve.

use std::sync::Arc;

use super::field::{CurveContext, Field, FieldContext, MeshContext};
use super::geometry::{Domain, Geometry, Value};
use crate::math::Vector3;

/// What a [`Field::SampleCurve`] gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveSampleOutput {
    Position,
    Tangent,
    Normal,
    /// The `value` field, interpolated.
    Value,
}

fn mean(values: &[Value], idx: &[usize]) -> Value {
    let vector = matches!(values.first(), Some(Value::Vector(_)));
    if vector {
        Value::Vector(
            idx.iter()
                .fold(Vector3::ZERO, |a, &i| a + values[i].as_vector())
                * (1.0 / idx.len().max(1) as f32),
        )
    } else {
        Value::Float(
            idx.iter().map(|&i| values[i].as_float()).sum::<f32>() / idx.len().max(1) as f32,
        )
    }
}

fn mix(a: Value, b: Value, t: f32) -> Value {
    if matches!(a, Value::Vector(_)) || matches!(b, Value::Vector(_)) {
        Value::Vector(a.as_vector() + (b.as_vector() - a.as_vector()) * t)
    } else {
        Value::Float(a.as_float() + (b.as_float() - a.as_float()) * t)
    }
}

pub(super) fn blur(
    value: &Field,
    iterations: u32,
    weight: &Field,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let mut v = value.evaluate(ctx);
    let w: Vec<f32> = weight
        .evaluate(ctx)
        .iter()
        .map(|x| x.as_float().clamp(0.0, 1.0))
        .collect();
    // Neighbours in this domain.
    let nbrs: Vec<Vec<usize>> = if let Some((m, d)) = ctx.mesh() {
        match d {
            Domain::Point => {
                let mut n = vec![Vec::new(); m.positions.len()];
                for e in m.edges() {
                    n[e[0] as usize].push(e[1] as usize);
                    n[e[1] as usize].push(e[0] as usize);
                }
                n
            }
            Domain::Face => {
                let mut by_edge: std::collections::HashMap<[u32; 2], Vec<usize>> =
                    Default::default();
                for f in 0..m.faces_len() {
                    let face = m.face(f);
                    for i in 0..face.len() {
                        let (a, b) = (face[i], face[(i + 1) % face.len()]);
                        by_edge.entry([a.min(b), a.max(b)]).or_default().push(f);
                    }
                }
                let mut n = vec![Vec::new(); m.faces_len()];
                for fs in by_edge.values() {
                    for &a in fs {
                        for &b in fs {
                            if a != b && !n[a].contains(&b) {
                                n[a].push(b);
                            }
                        }
                    }
                }
                n
            }
            _ => return v,
        }
    } else if let Some((c, Domain::Point)) = ctx.curves() {
        let mut n = vec![Vec::new(); c.positions.len()];
        for k in 0..c.curves_len() {
            let r = c.points(k);
            let len = r.len();
            for (j, i) in r.clone().enumerate() {
                if j > 0 || c.cyclic[k] {
                    n[i].push(r.start + (j + len - 1) % len);
                }
                if j + 1 < len || c.cyclic[k] {
                    n[i].push(r.start + (j + 1) % len);
                }
            }
        }
        n
    } else {
        return v;
    };
    for _ in 0..iterations.min(1000) {
        let old = v.clone();
        for i in 0..v.len() {
            if !nbrs[i].is_empty() {
                v[i] = mix(old[i], mean(&old, &nbrs[i]), w[i]);
            }
        }
    }
    v
}

pub(super) fn on_domain(value: &Field, domain: Domain, ctx: &dyn FieldContext) -> Vec<Value> {
    if let Some((m, d)) = ctx.mesh()
        && matches!(
            domain,
            Domain::Point | Domain::Edge | Domain::Face | Domain::Corner
        )
    {
        let col = value.evaluate_column(&MeshContext { mesh: m, domain });
        return m.adapt(&col, domain, d).values();
    }
    if let Some((c, d)) = ctx.curves() {
        let col = value.evaluate_column(&CurveContext { curves: c, domain });
        return match (domain, d) {
            (a, b) if a == b => col.values(),
            // Each curve's points take their curve's value.
            (Domain::Curve, _) => {
                let idx: Vec<usize> = (0..c.curves_len())
                    .flat_map(|k| c.points(k).map(move |_| k))
                    .collect();
                col.gather(&idx).values()
            }
            // Each curve the mean of its points.
            _ => col
                .mean_of(
                    &(0..c.curves_len())
                        .map(|k| c.points(k).collect())
                        .collect::<Vec<_>>(),
                )
                .values(),
        };
    }
    value.evaluate(ctx)
}

pub(super) fn sample_curve(
    geometry: &Geometry,
    at: &Field,
    curve: &Field,
    by_length: bool,
    value: Option<&Field>,
    output: CurveSampleOutput,
    ctx: &dyn FieldContext,
) -> Vec<Value> {
    let g = super::curve_types::poly(geometry);
    let n = ctx.size();
    let Some(c) = &g.curves else {
        return vec![Value::Vector(Vector3::ZERO); n];
    };
    if c.curves_len() == 0 {
        return vec![Value::Vector(Vector3::ZERO); n];
    }
    let values = value.map(|v| {
        v.evaluate(&CurveContext {
            curves: c,
            domain: Domain::Point,
        })
    });
    let tangents = c.tangents();
    let normals = CurveContext {
        curves: c,
        domain: Domain::Point,
    }
    .normal_frames();
    let ats = at.evaluate(ctx);
    let curves = curve.evaluate(ctx);
    (0..n)
        .map(|e| {
            let k = curves[e].as_int().clamp(0, c.curves_len() as i32 - 1) as usize;
            let mut idx: Vec<usize> = c.points(k).collect();
            if c.cyclic[k] && idx.len() > 1 {
                idx.push(idx[0]);
            }
            let mut acc = vec![0.0f32];
            for w in idx.windows(2) {
                acc.push(acc.last().unwrap() + c.positions[w[0]].distance_to(c.positions[w[1]]));
            }
            let total = *acc.last().unwrap();
            let s = if by_length {
                ats[e].as_float()
            } else {
                ats[e].as_float() * total
            }
            .clamp(0.0, total);
            let seg = acc
                .windows(2)
                .position(|w| s <= w[1])
                .unwrap_or(acc.len().saturating_sub(2));
            let (a, b) = (idx[seg], idx[(seg + 1).min(idx.len() - 1)]);
            let (l0, l1) = (acc[seg], acc[(seg + 1).min(acc.len() - 1)]);
            let t = if l1 > l0 { (s - l0) / (l1 - l0) } else { 0.0 };
            match output {
                CurveSampleOutput::Position => {
                    Value::Vector(c.positions[a].lerp(c.positions[b], t))
                }
                CurveSampleOutput::Tangent => {
                    Value::Vector(tangents[a].lerp(tangents[b], t).normalize())
                }
                CurveSampleOutput::Normal => {
                    Value::Vector(normals[a].lerp(normals[b], t).normalize())
                }
                CurveSampleOutput::Value => match &values {
                    Some(v) => mix(v[a], v[b], t),
                    None => Value::Float(0.0),
                },
            }
        })
        .collect()
}

impl CurveContext<'_> {
    /// Each point's normal from the curves' rotation-minimising frames.
    pub(super) fn normal_frames(&self) -> Vec<Vector3> {
        let mut out = vec![Vector3::UP; self.curves.positions.len()];
        for k in 0..self.curves.curves_len() {
            for (i, (_, n, _)) in self
                .curves
                .points(k)
                .zip(super::nodes::curve_frames(self.curves, k))
            {
                out[i] = n;
            }
        }
        out
    }
}

/// Building the structure fields.
impl Field {
    pub fn hash(value: Field, seed: u32) -> Field {
        Field::Hash(Arc::new(value), seed)
    }

    pub fn blur(value: Field, iterations: u32, weight: Field) -> Field {
        Field::Blur {
            value: Arc::new(value),
            iterations,
            weight: Arc::new(weight),
        }
    }

    pub fn at_index(value: Field, index: Field) -> Field {
        Field::AtIndex {
            value: Arc::new(value),
            index: Arc::new(index),
        }
    }

    pub fn on_domain(value: Field, domain: Domain) -> Field {
        Field::OnDomain {
            value: Arc::new(value),
            domain,
        }
    }

    pub fn sample_curve(
        geometry: &Geometry,
        at: Field,
        curve: Field,
        by_length: bool,
        value: Option<Field>,
        output: CurveSampleOutput,
    ) -> Field {
        Field::SampleCurve {
            geometry: Arc::new(geometry.clone()),
            at: Arc::new(at),
            curve: Arc::new(curve),
            by_length,
            value: value.map(Arc::new),
            output,
        }
    }
}
