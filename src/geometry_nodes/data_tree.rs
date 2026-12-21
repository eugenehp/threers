//! Grasshopper's data trees: values in branches, each branch at a path
//! (`{0;2}`), and nodes that line them up the way Grasshopper's components
//! do rather than per element of a geometry.
//!
//! A node taking several trees runs once per branch — branch `i` of each
//! input, the last branch reused when one input has fewer — and within a
//! branch once per item, the shorter list's last item reused (Grasshopper's
//! longest list). The result takes the paths of the input with the most
//! branches.
//!
//! Trees bridge to geometry: [`points_to_data`] reads positions (a branch
//! per curve), [`data_to_points`] and [`data_to_curves`] make points and a
//! polyline per branch, [`data_to_attribute`] stores a tree's values on a
//! domain.

use super::geometry::{Column, Curves, Domain, Geometry, PointCloud, Value};
use crate::math::Vector3;

/// Values in branches, each at a path; branches in path order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataTree {
    pub branches: Vec<(Vec<u32>, Vec<Value>)>,
}

/// The longest a data tree may grow (items over all branches), so a
/// cross reference of two big lists is an error, not an allocation that
/// aborts wasm.
pub const MAX_ITEMS: usize = 1 << 22;

impl DataTree {
    /// One branch, `{0}`.
    pub fn list(values: Vec<Value>) -> DataTree {
        DataTree {
            branches: vec![(vec![0], values)],
        }
    }

    pub fn item(v: Value) -> DataTree {
        DataTree::list(vec![v])
    }

    pub fn len(&self) -> usize {
        self.branches.iter().map(|b| b.1.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every value, branch after branch.
    pub fn flat(&self) -> Vec<Value> {
        self.branches
            .iter()
            .flat_map(|b| b.1.iter().copied())
            .collect()
    }

    fn checked(self) -> Result<DataTree, String> {
        if self.len() > MAX_ITEMS {
            return Err(format!("a data tree of more than {MAX_ITEMS} items"));
        }
        Ok(self)
    }

    /// Grasshopper's path notation: `{0;2}`.
    pub fn path_name(path: &[u32]) -> String {
        format!(
            "{{{}}}",
            path.iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(";")
        )
    }
}

/// Runs `f` once per matched branch and item of `inputs` (see the module):
/// `f` takes one item of each input and gives one value.
pub fn zip_items(
    inputs: &[&DataTree],
    f: impl Fn(&[Value]) -> Result<Value, String>,
) -> Result<DataTree, String> {
    zip_branches(inputs, |lists| {
        if lists.iter().any(|l| l.is_empty()) {
            return Ok(Vec::new());
        }
        let n = lists.iter().map(|l| l.len()).max().unwrap_or(0);
        (0..n)
            .map(|j| {
                f(&lists
                    .iter()
                    .map(|l| l[j.min(l.len() - 1)])
                    .collect::<Vec<_>>())
            })
            .collect()
    })
}

/// Runs `f` once per matched branch of `inputs`, on whole lists.
pub fn zip_branches(
    inputs: &[&DataTree],
    f: impl Fn(&[&[Value]]) -> Result<Vec<Value>, String>,
) -> Result<DataTree, String> {
    let Some(most) = inputs.iter().max_by_key(|t| t.branches.len()) else {
        return Ok(DataTree::default());
    };
    let mut out = DataTree::default();
    for (i, (path, _)) in most.branches.iter().enumerate() {
        let lists: Vec<&[Value]> = inputs
            .iter()
            .map(
                |t| match t.branches.get(i.min(t.branches.len().saturating_sub(1))) {
                    Some(b) => b.1.as_slice(),
                    None => &[],
                },
            )
            .collect();
        out.branches.push((path.clone(), f(&lists)?));
        if out.len() > MAX_ITEMS {
            return Err(format!("a data tree of more than {MAX_ITEMS} items"));
        }
    }
    Ok(out)
}

/// Graft: every item into a branch of its own, `{path;j}`.
pub fn graft(t: &DataTree) -> DataTree {
    let mut out = DataTree::default();
    for (path, items) in &t.branches {
        for (j, v) in items.iter().enumerate() {
            let mut p = path.clone();
            p.push(j as u32);
            out.branches.push((p, vec![*v]));
        }
    }
    out
}

/// Flatten: every item in one branch, `{0}`.
pub fn flatten(t: &DataTree) -> DataTree {
    DataTree::list(t.flat())
}

/// Simplify: the indices every path shares, taken off the front.
pub fn simplify(t: &DataTree) -> DataTree {
    if t.branches.len() < 2 {
        return DataTree {
            branches: t
                .branches
                .iter()
                .map(|(_, v)| (vec![0], v.clone()))
                .collect(),
        };
    }
    let first = &t.branches[0].0;
    let mut common = first.len();
    for (p, _) in &t.branches[1..] {
        common = common.min(p.iter().zip(first).take_while(|(a, b)| a == b).count());
    }
    let shortest = t.branches.iter().map(|b| b.0.len()).min().unwrap_or(0);
    let cut = common.min(shortest.saturating_sub(1));
    DataTree {
        branches: t
            .branches
            .iter()
            .map(|(p, v)| (p[cut..].to_vec(), v.clone()))
            .collect(),
    }
}

/// Partition List: each branch cut into lists of `size`, `{path;k}`.
pub fn partition(t: &DataTree, size: usize) -> DataTree {
    let size = size.max(1);
    let mut out = DataTree::default();
    for (path, items) in &t.branches {
        for (k, chunk) in items.chunks(size).enumerate() {
            let mut p = path.clone();
            p.push(k as u32);
            out.branches.push((p, chunk.to_vec()));
        }
    }
    out
}

/// Cross Reference (holistic): per matched branch, every pairing of an
/// item of `a` with an item of `b`, `a`'s items held while `b`'s run.
pub fn cross_reference(a: &DataTree, b: &DataTree) -> Result<(DataTree, DataTree), String> {
    if a.len().saturating_mul(b.len().max(1)) > MAX_ITEMS {
        return Err(format!("a cross reference of more than {MAX_ITEMS} pairs"));
    }
    let left = zip_branches(&[a, b], |l| {
        Ok(l[0]
            .iter()
            .flat_map(|x| std::iter::repeat_n(*x, l[1].len()))
            .collect())
    })?;
    let right = zip_branches(&[a, b], |l| {
        Ok((0..l[0].len()).flat_map(|_| l[1].iter().copied()).collect())
    })?;
    Ok((left, right))
}

/// List Item: per branch, the item at each index (wrapping, or clamped).
pub fn list_item(t: &DataTree, index: &DataTree, wrap: bool) -> Result<DataTree, String> {
    zip_branches(&[t, index], |l| {
        let (items, idx) = (l[0], l[1]);
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let n = items.len() as i64;
        Ok(idx
            .iter()
            .map(|i| {
                let i = i.as_int() as i64;
                let k = if wrap {
                    i.rem_euclid(n)
                } else {
                    i.clamp(0, n - 1)
                };
                items[k as usize]
            })
            .collect())
    })
}

/// Shift List: items moved `by` places along each branch, wrapping or
/// dropping off the end.
pub fn shift(t: &DataTree, by: i64, wrap: bool) -> DataTree {
    DataTree {
        branches: t
            .branches
            .iter()
            .map(|(p, items)| {
                let n = items.len() as i64;
                let out = if n == 0 {
                    Vec::new()
                } else if wrap {
                    (0..n)
                        .map(|j| items[(j + by).rem_euclid(n) as usize])
                        .collect()
                } else {
                    (0..n)
                        .filter_map(|j| {
                            items
                                .get((j + by).max(-1) as usize)
                                .filter(|_| j + by >= 0)
                                .copied()
                        })
                        .collect()
                };
                (p.clone(), out)
            })
            .collect(),
    }
}

pub fn reverse(t: &DataTree) -> DataTree {
    DataTree {
        branches: t
            .branches
            .iter()
            .map(|(p, v)| (p.clone(), v.iter().rev().copied().collect()))
            .collect(),
    }
}

/// Series: `count` numbers from `start` by `step`, per matched branch.
pub fn series(start: &DataTree, step: &DataTree, count: &DataTree) -> Result<DataTree, String> {
    zip_branches(&[start, step, count], |l| {
        let first = |k: usize| l[k].first().copied();
        let (Some(s), Some(d), Some(n)) = (first(0), first(1), first(2)) else {
            return Ok(Vec::new());
        };
        let n = n.as_int().max(0) as usize;
        if n > MAX_ITEMS {
            return Err(format!("a series of {n} numbers"));
        }
        let ints = matches!((s, d), (Value::Int(_), Value::Int(_)));
        Ok((0..n)
            .map(|k| {
                if ints {
                    Value::Int(s.as_int() + d.as_int() * k as i32)
                } else {
                    Value::Float(s.as_float() + d.as_float() * k as f32)
                }
            })
            .collect())
    })?
    .checked()
}

/// Range: `steps + 1` numbers evenly from `start` to `end`.
pub fn range(start: &DataTree, end: &DataTree, steps: &DataTree) -> Result<DataTree, String> {
    zip_branches(&[start, end, steps], |l| {
        let first = |k: usize| l[k].first().copied();
        let (Some(a), Some(b), Some(n)) = (first(0), first(1), first(2)) else {
            return Ok(Vec::new());
        };
        let n = n.as_int().max(1) as usize;
        if n > MAX_ITEMS {
            return Err(format!("a range of {n} steps"));
        }
        let (a, b) = (a.as_float(), b.as_float());
        Ok((0..=n)
            .map(|k| Value::Float(a + (b - a) * k as f32 / n as f32))
            .collect())
    })?
    .checked()
}

/// Math on trees, item by item: the Math node's operations (`Add`,
/// `Subtract`, `Multiply`, `Divide`, `Power`, `Minimum`, `Maximum`,
/// `Modulo`, and `Sine`, `Cosine`, `Absolute`, `Square Root` of `a`),
/// on numbers or, for the first four, vectors.
pub fn math(op: &str, a: &DataTree, b: &DataTree) -> Result<DataTree, String> {
    let op = op.to_string();
    zip_items(&[a, b], move |v| {
        let (x, y) = (v[0], v[1]);
        let vector = matches!(x, Value::Vector(_)) || matches!(y, Value::Vector(_));
        if vector {
            let (p, q) = (x.as_vector(), y.as_vector());
            let each = |f: fn(f32, f32) -> f32| {
                Value::Vector(Vector3::new(f(p.x, q.x), f(p.y, q.y), f(p.z, q.z)))
            };
            return Ok(match op.as_str() {
                "Add" => Value::Vector(p + q),
                "Subtract" => Value::Vector(p - q),
                "Multiply" => each(|a, b| a * b),
                "Divide" => each(|a, b| if b == 0.0 { 0.0 } else { a / b }),
                other => return Err(format!("{other} takes numbers, not vectors")),
            });
        }
        let (p, q) = (x.as_float(), y.as_float());
        Ok(Value::Float(match op.as_str() {
            "Add" => p + q,
            "Subtract" => p - q,
            "Multiply" => p * q,
            "Divide" => {
                if q == 0.0 {
                    0.0
                } else {
                    p / q
                }
            }
            "Power" => p.powf(q),
            "Minimum" => p.min(q),
            "Maximum" => p.max(q),
            "Modulo" => {
                if q == 0.0 {
                    0.0
                } else {
                    p.rem_euclid(q)
                }
            }
            "Sine" => p.sin(),
            "Cosine" => p.cos(),
            "Absolute" => p.abs(),
            "Square Root" => p.max(0.0).sqrt(),
            other => return Err(format!("no data math operation {other:?}")),
        }))
    })
}

/// Construct Point: vectors from three trees of numbers.
pub fn construct_point(x: &DataTree, y: &DataTree, z: &DataTree) -> Result<DataTree, String> {
    zip_items(&[x, y, z], |v| {
        Ok(Value::Vector(Vector3::new(
            v[0].as_float(),
            v[1].as_float(),
            v[2].as_float(),
        )))
    })
}

/// Deconstruct Point: a tree's vectors as three trees of numbers.
pub fn deconstruct_point(t: &DataTree) -> [DataTree; 3] {
    let comp = |k: usize| DataTree {
        branches: t
            .branches
            .iter()
            .map(|(p, items)| {
                (
                    p.clone(),
                    items
                        .iter()
                        .map(|v| {
                            let v = v.as_vector();
                            Value::Float([v.x, v.y, v.z][k])
                        })
                        .collect(),
                )
            })
            .collect(),
    };
    [comp(0), comp(1), comp(2)]
}

/// A geometry's positions as a tree: a branch per curve, then a branch for
/// the mesh's points, then one for the point cloud's.
pub fn points_to_data(g: &Geometry) -> DataTree {
    let mut out = DataTree::default();
    let mut k = 0u32;
    if let Some(c) = &g.curves {
        let c = super::curve_types::poly(&Geometry::from_curves(c.clone()))
            .curves
            .clone()
            .unwrap_or_default();
        for curve in 0..c.curves_len() {
            out.branches.push((
                vec![k],
                c.points(curve)
                    .map(|i| Value::Vector(c.positions[i]))
                    .collect(),
            ));
            k += 1;
        }
    }
    if let Some(m) = &g.mesh {
        out.branches.push((
            vec![k],
            m.positions.iter().map(|p| Value::Vector(*p)).collect(),
        ));
        k += 1;
    }
    if let Some(p) = &g.points {
        out.branches.push((
            vec![k],
            p.positions.iter().map(|p| Value::Vector(*p)).collect(),
        ));
    }
    out
}

/// Points at a tree's vectors, each knowing its `branch` and `item`.
pub fn data_to_points(t: &DataTree) -> Geometry {
    let mut cloud = PointCloud::default();
    let (mut branch, mut item) = (Vec::new(), Vec::new());
    for (b, (_, items)) in t.branches.iter().enumerate() {
        for (j, v) in items.iter().enumerate() {
            cloud.positions.push(v.as_vector());
            branch.push(b as i32);
            item.push(j as i32);
        }
    }
    cloud
        .attributes
        .insert("branch".into(), Column::Int(branch.into()));
    cloud
        .attributes
        .insert("item".into(), Column::Int(item.into()));
    Geometry::from_points(cloud)
}

/// A polyline through each branch's vectors (branches of fewer than two
/// skipped), closed or not.
pub fn data_to_curves(t: &DataTree, closed: bool) -> Geometry {
    let mut c = Curves {
        curve_offsets: vec![0].into(),
        ..Default::default()
    };
    let mut branch = Vec::new();
    for (b, (_, items)) in t.branches.iter().enumerate() {
        if items.len() < 2 {
            continue;
        }
        c.positions.extend(items.iter().map(|v| v.as_vector()));
        c.curve_offsets.push(c.positions.len() as u32);
        c.cyclic.push(closed && items.len() > 2);
        branch.push(b as i32);
    }
    if branch.is_empty() {
        return Geometry::default();
    }
    c.curve_attributes
        .insert("branch".into(), Column::Int(branch.into()));
    Geometry::from_curves(c)
}

/// A tree's values, flattened, as attribute `name` on `domain`: the last
/// value reused when there are fewer values than elements.
pub fn data_to_attribute(g: &Geometry, t: &DataTree, name: &str, domain: Domain) -> Geometry {
    let values = t.flat();
    if values.is_empty() {
        return g.clone();
    }
    let column = |n: usize| {
        Column::from_values(
            &(0..n)
                .map(|i| values[i.min(values.len() - 1)])
                .collect::<Vec<_>>(),
        )
    };
    let mut g = g.clone();
    if let Some(m) = &mut g.mesh {
        let d = if matches!(domain, Domain::Face | Domain::Corner) {
            domain
        } else {
            Domain::Point
        };
        let n = m.domain_size(d);
        if let Some(a) = m.attributes_mut(d) {
            a.insert(name.into(), column(n));
        }
    }
    if let Some(c) = &mut g.curves {
        if domain == Domain::Curve {
            c.curve_attributes
                .insert(name.into(), column(c.curves_len()));
        } else {
            c.point_attributes
                .insert(name.into(), column(c.positions.len()));
        }
    }
    if let Some(p) = &mut g.points {
        p.attributes.insert(name.into(), column(p.positions.len()));
    }
    if let Some(i) = &mut g.instances {
        i.attributes.insert(name.into(), column(i.len()));
    }
    g
}
