//! Shapes to blend, made from shapes: mirrored, split into sides, given
//! steps on the way, and fixed where two meet.
//!
//! A face is sculpted as a few whole expressions; a rig needs them as many
//! small shapes that add up. A [`Shape`] is how far each vertex of a mesh
//! moves. [`Shape::mirrored`] gives the other side's, [`Shape::split`] a
//! left and a right that sum to the whole, [`Shape::transferred`] the same
//! shape on another mesh. A [`ShapeRig`] holds named shapes with the steps
//! a shape passes through on its way (`in-betweens`) and the fixes for two
//! shapes on at once (`combinations`), and writes them as the morph targets
//! every renderer blends, with the influences for any weights.
//!
//! ```
//! use threers::rigging::{Axis, Shape, ShapeRig};
//! use threers::{SphereGeometry, Vector3};
//!
//! let face = SphereGeometry::new(1.0, 24, 16);
//! // A smile sculpted on both sides at once: the corners of the mouth up.
//! let smile = Shape::new(face.positions().unwrap().map(|p| {
//!     Vector3::new(0.0, 0.2 * p.x.abs() * (p.z).max(0.0), 0.0)
//! }).collect());
//! let (left, right) = smile.split(&face, Axis::X, 0.2)?;
//!
//! let mut rig = ShapeRig::new(&face)?;
//! let l = rig.add("smileLeft", left)?;
//! let r = rig.add("smileRight", right)?;
//! let posed = rig.posed(&[(l, 1.0), (r, 0.3)]);
//! # let _ = posed;
//! # Ok::<(), threers::rigging::RigError>(())
//! ```

use super::{fail, RigError};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::deform::Wrap;
use crate::math::Vector3;

/// One of the three axes of a mesh's own space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    fn index(self) -> usize {
        self as usize
    }
}

/// How far each vertex of a mesh moves: one offset a vertex.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub deltas: Vec<Vector3>,
}

fn places(g: &BufferGeometry) -> Result<Vec<Vector3>, RigError> {
    match g.positions() {
        Some(p) => Ok(p.collect()),
        None => fail("the mesh has no positions"),
    }
}

impl Shape {
    pub fn new(deltas: Vec<Vector3>) -> Shape {
        Shape { deltas }
    }

    /// What takes `base` to `sculpted`, a copy of it with vertices moved.
    pub fn between(base: &BufferGeometry, sculpted: &BufferGeometry) -> Result<Shape, RigError> {
        let (a, b) = (places(base)?, places(sculpted)?);
        if a.len() != b.len() {
            return fail("the sculpted mesh is not a copy of the base");
        }
        Ok(Shape::new(a.iter().zip(&b).map(|(a, b)| *b - *a).collect()))
    }

    /// A morph target of a geometry, as a shape: what it adds, whether the
    /// geometry keeps its targets as offsets or as whole meshes.
    pub fn of_target(geometry: &BufferGeometry, target: usize) -> Result<Shape, RigError> {
        let Some(t) = (geometry.morph_attributes.get("position")).and_then(|t| t.get(target))
        else {
            return fail(format!("the mesh has no morph target {target}"));
        };
        let base = places(geometry)?;
        let at = |i: usize| {
            let a = &t.array[i * 3..i * 3 + 3];
            Vector3::new(a[0], a[1], a[2])
        };
        if t.item_size != 3 || t.count() != base.len() {
            return fail("the morph target is not the size of the mesh");
        }
        let relative = geometry.morph_targets_relative;
        Ok(Shape::new(
            (0..base.len())
                .map(|i| if relative { at(i) } else { at(i) - base[i] })
                .collect(),
        ))
    }

    /// The shape times a number: half of it, or past it.
    pub fn scaled(&self, by: f32) -> Shape {
        Shape::new(self.deltas.iter().map(|d| *d * by).collect())
    }

    /// Two shapes of one mesh summed.
    pub fn plus(&self, other: &Shape) -> Result<Shape, RigError> {
        if self.deltas.len() != other.deltas.len() {
            return fail("the shapes are of meshes of different sizes");
        }
        let sum = (self.deltas.iter().zip(&other.deltas)).map(|(a, b)| *a + *b);
        Ok(Shape::new(sum.collect()))
    }

    /// The furthest any vertex moves.
    pub fn reach(&self) -> f32 {
        self.deltas.iter().map(|d| d.length()).fold(0.0, f32::max)
    }

    fn fits(&self, base: &[Vector3]) -> Result<(), RigError> {
        if self.deltas.len() != base.len() {
            return fail(format!(
                "the shape has {} offsets, and the mesh {} vertices",
                self.deltas.len(),
                base.len()
            ));
        }
        Ok(())
    }

    /// The shape on the other side: what a left brow raised is to a right.
    /// Each vertex takes the offset, reflected across `axis`, of the vertex
    /// that is its reflection in the base. Fails if the base is not the
    /// same on both sides to within `tolerance`, naming how many vertices
    /// have no partner.
    pub fn mirrored(
        &self,
        base: &BufferGeometry,
        axis: Axis,
        tolerance: f32,
    ) -> Result<Shape, RigError> {
        let at = places(base)?;
        self.fits(&at)?;
        let k = axis.index();
        let flip = |mut p: Vector3| {
            match k {
                0 => p.x = -p.x,
                1 => p.y = -p.y,
                _ => p.z = -p.z,
            }
            p
        };
        // Sorted along another axis, to find each partner without trying all.
        let along = |p: Vector3| if k == 1 { p.x } else { p.y };
        let mut order: Vec<usize> = (0..at.len()).collect();
        order.sort_by(|&a, &b| along(at[a]).total_cmp(&along(at[b])));
        let mut lost = 0;
        let mut out = vec![Vector3::ZERO; at.len()];
        for (i, slot) in out.iter_mut().enumerate() {
            let want = flip(at[i]);
            let from = order.partition_point(|&j| along(at[j]) < along(want) - tolerance);
            let partner = order[from..]
                .iter()
                .take_while(|&&j| along(at[j]) <= along(want) + tolerance)
                .map(|&j| (j, (at[j] - want).length()))
                .filter(|c| c.1 <= tolerance)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match partner {
                Some((j, _)) => *slot = flip(self.deltas[j]),
                None => lost += 1,
            }
        }
        if lost > 0 {
            return fail(format!(
                "{lost} vertices have no partner across the {axis:?} axis"
            ));
        }
        Ok(Shape::new(out))
    }

    /// The shape as two, one each side of `axis`, that sum to it: the side
    /// where the axis is positive first. Within `blend` of the middle each
    /// has part of the shape, so that both on together leave no crease.
    pub fn split(
        &self,
        base: &BufferGeometry,
        axis: Axis,
        blend: f32,
    ) -> Result<(Shape, Shape), RigError> {
        let at = places(base)?;
        self.fits(&at)?;
        let k = axis.index();
        let share = |p: Vector3| {
            let x = p.to_array()[k];
            if blend <= 0.0 {
                return if x >= 0.0 { 1.0 } else { 0.0 };
            }
            let t = ((x / blend + 1.0) / 2.0).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let part = |positive: bool| {
            Shape::new(
                (at.iter().zip(&self.deltas))
                    .map(|(p, d)| *d * if positive { share(*p) } else { 1.0 - share(*p) })
                    .collect(),
            )
        };
        Ok((part(true), part(false)))
    }

    /// The shape on another mesh: one of another density, or a costume over
    /// the one it was sculpted on. `to` is wrapped on `base`
    /// ([`Wrap`]), `base` is moved by the shape, and the shape
    /// for `to` is how that carried it. The two meshes must lie together.
    pub fn transferred(
        &self,
        base: &BufferGeometry,
        to: &BufferGeometry,
    ) -> Result<Shape, RigError> {
        let at = places(base)?;
        self.fits(&at)?;
        let wrap = Wrap::bind(base, to).map_err(|e| RigError(e.0))?;
        let mut moved = base.clone();
        let flat: Vec<f32> = (at.iter().zip(&self.deltas))
            .flat_map(|(p, d)| (*p + *d).to_array())
            .collect();
        moved.set_attribute("position", BufferAttribute::new(flat, 3));
        let there = wrap.points(&moved).map_err(|e| RigError(e.0))?;
        let was = places(to)?;
        Ok(Shape::new(
            there.iter().zip(&was).map(|(a, b)| *a - *b).collect(),
        ))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Named {
    name: String,
    shape: Shape,
    /// Steps on the way: a weight between 0 and 1, and the shape there.
    steps: Vec<(f32, Shape)>,
}

#[derive(Debug, Clone, PartialEq)]
struct Combination {
    /// The shapes that must all be on.
    of: Vec<usize>,
    /// What is added when they are, over their plain sum.
    fix: Shape,
}

/// Named shapes of one mesh, with their steps and combinations.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeRig {
    base: Vec<Vector3>,
    shapes: Vec<Named>,
    combinations: Vec<Combination>,
}

impl ShapeRig {
    /// For a mesh, with no shapes yet.
    pub fn new(base: &BufferGeometry) -> Result<ShapeRig, RigError> {
        Ok(ShapeRig {
            base: places(base)?,
            shapes: Vec::new(),
            combinations: Vec::new(),
        })
    }

    /// Adds a shape, and returns its number.
    pub fn add(&mut self, name: impl Into<String>, shape: Shape) -> Result<usize, RigError> {
        shape.fits(&self.base)?;
        self.shapes.push(Named {
            name: name.into(),
            shape,
            steps: Vec::new(),
        });
        Ok(self.shapes.len() - 1)
    }

    /// The number of a shape by its name.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.shapes.iter().position(|s| s.name == name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.shapes.iter().map(|s| s.name.as_str())
    }

    /// Gives a shape a step on its way: at `weight`, between 0 and 1, the
    /// mesh is `step` and not that share of the whole shape. An eyelid
    /// closing goes round the eye, not through it. `step` is the whole
    /// offset at that weight, measured from the base as the shape is.
    pub fn add_step(&mut self, shape: usize, weight: f32, step: Shape) -> Result<(), RigError> {
        step.fits(&self.base)?;
        let Some(s) = self.shapes.get_mut(shape) else {
            return fail("there is no such shape");
        };
        if !(weight > 0.0 && weight < 1.0) {
            return fail("a step is at a weight between 0 and 1");
        }
        if s.steps.iter().any(|k| k.0 == weight) {
            return fail("the shape has a step at that weight already");
        }
        s.steps.push((weight, step));
        s.steps.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(())
    }

    /// Says what the mesh should be with several shapes all fully on:
    /// `together` is that whole offset from the base, sculpted to mend what
    /// their plain sum does (a smile and an open jaw that tear the corner
    /// of the mouth). The difference comes on as the product of the shapes'
    /// weights, so it is there only when they all are.
    pub fn add_combination(&mut self, of: &[usize], together: Shape) -> Result<(), RigError> {
        together.fits(&self.base)?;
        let mut of = of.to_vec();
        of.sort();
        of.dedup();
        if of.len() < 2 || of.iter().any(|&s| s >= self.shapes.len()) {
            return fail("a combination is of two or more shapes of the rig");
        }
        let mut fix = together;
        for &s in &of {
            let whole = &self.shapes[s].shape.deltas;
            fix.deltas
                .iter_mut()
                .zip(whole)
                .for_each(|(f, w)| *f = *f - *w);
        }
        // And the fixes of the combinations within it, which are on too.
        for c in &self.combinations {
            if c.of.iter().all(|s| of.contains(s)) {
                let within = &c.fix.deltas;
                fix.deltas
                    .iter_mut()
                    .zip(within)
                    .for_each(|(f, w)| *f = *f - *w);
            }
        }
        self.combinations.push(Combination { of, fix });
        Ok(())
    }

    /// Every morph target the rig needs, by name: each shape, then its
    /// steps (`name@weight`), then each combination (`a+b`).
    pub fn target_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in &self.shapes {
            out.push(s.name.clone());
        }
        for s in &self.shapes {
            out.extend(s.steps.iter().map(|k| format!("{}@{}", s.name, k.0)));
        }
        for c in &self.combinations {
            let names: Vec<&str> = c.of.iter().map(|&s| self.shapes[s].name.as_str()).collect();
            out.push(names.join("+"));
        }
        out
    }

    fn targets(&self) -> Vec<&Shape> {
        let mut out: Vec<&Shape> = self.shapes.iter().map(|s| &s.shape).collect();
        out.extend(
            self.shapes
                .iter()
                .flat_map(|s| s.steps.iter().map(|k| &k.1)),
        );
        out.extend(self.combinations.iter().map(|c| &c.fix));
        out
    }

    /// The influence of each target of [`target_names`](Self::target_names)
    /// for some shapes' weights, `(shape, weight)` each: what to write to a
    /// mesh's `morph_influences`. Shapes not named are off.
    pub fn influences(&self, weights: &[(usize, f32)]) -> Vec<f32> {
        let mut w = vec![0.0f32; self.shapes.len()];
        for &(s, weight) in weights {
            if let Some(slot) = w.get_mut(s) {
                *slot = weight;
            }
        }
        let mut out = Vec::new();
        let mut steps = Vec::new();
        for (s, shape) in self.shapes.iter().enumerate() {
            // Stops along the way: nothing at 0, each step, the whole at 1.
            let stops: Vec<f32> = std::iter::once(0.0)
                .chain(shape.steps.iter().map(|k| k.0))
                .chain(std::iter::once(1.0))
                .collect();
            let x = w[s];
            // How much of stop `k` is on: up from the stop before it, down
            // to the stop after; past the last, the whole goes on growing.
            let tent = |k: usize| {
                let here = stops[k];
                if x <= here {
                    let before = stops[k - 1];
                    ((x - before) / (here - before)).max(0.0)
                } else if k + 1 < stops.len() {
                    ((stops[k + 1] - x) / (stops[k + 1] - here)).max(0.0)
                } else {
                    1.0 + (x - here) / (here - stops[k - 1])
                }
            };
            let last = stops.len() - 1;
            // Below nothing, the whole shape backwards.
            out.push(if x < 0.0 && last == 1 { x } else { tent(last) });
            steps.extend((1..last).map(tent));
        }
        out.extend(steps);
        for c in &self.combinations {
            out.push(c.of.iter().map(|&s| w[s].clamp(0.0, 1.0)).product());
        }
        out
    }

    /// Where every vertex is for some shapes' weights.
    pub fn posed(&self, weights: &[(usize, f32)]) -> Vec<Vector3> {
        let mut out = self.base.clone();
        for (target, share) in self.targets().iter().zip(self.influences(weights)) {
            if share != 0.0 {
                (out.iter_mut().zip(&target.deltas)).for_each(|(p, d)| *p = *p + *d * share);
            }
        }
        out
    }

    /// `geometry`, the mesh the rig was made for, with the rig's targets as
    /// its morph targets: offsets, named as
    /// [`target_names`](Self::target_names). A step's target is what it
    /// adds at its weight. Targets it had before are replaced.
    pub fn write(&self, geometry: &BufferGeometry) -> Result<BufferGeometry, RigError> {
        if places(geometry)?.len() != self.base.len() {
            return fail("the mesh is not the one the rig was made for");
        }
        let mut out = geometry.clone();
        let targets = (self.targets().iter())
            .map(|t| {
                let flat = t.deltas.iter().flat_map(|d| d.to_array()).collect();
                BufferAttribute::new(flat, 3)
            })
            .collect();
        out.morph_attributes.clear();
        out.morph_targets_relative = true;
        out.morph_target_names = self.target_names();
        out.set_morph_attribute("position", targets);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::SphereGeometry;

    fn face() -> BufferGeometry {
        SphereGeometry::new(1.0, 24, 16)
    }

    fn shape(g: &BufferGeometry, f: impl Fn(Vector3) -> Vector3) -> Shape {
        Shape::new(g.positions().unwrap().map(f).collect())
    }

    fn near(a: &[Vector3], b: &[Vector3], by: f32) {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            assert!((*a - *b).length() < by, "{a:?} {b:?}");
        }
    }

    /// A shape made by a rule is mirrored by the rule mirrored.
    #[test]
    fn a_shape_is_mirrored_across_an_axis() {
        let g = face();
        let rule = |p: Vector3| Vector3::new(0.3 * p.y, 0.1 * p.x.max(0.0), 0.2 * p.x * p.z);
        let left = shape(&g, rule);
        let right = left.mirrored(&g, Axis::X, 1e-4).unwrap();
        let want = shape(&g, |p| {
            let d = rule(Vector3::new(-p.x, p.y, p.z));
            Vector3::new(-d.x, d.y, d.z)
        });
        near(&right.deltas, &want.deltas, 1e-5);
        // Twice is the shape; and across another axis.
        near(
            &right.mirrored(&g, Axis::X, 1e-4).unwrap().deltas,
            &left.deltas,
            1e-5,
        );
        let over = left.mirrored(&g, Axis::Y, 1e-4).unwrap();
        let want = shape(&g, |p| {
            let d = rule(Vector3::new(p.x, -p.y, p.z));
            Vector3::new(d.x, -d.y, d.z)
        });
        near(&over.deltas, &want.deltas, 1e-5);
        // A mesh that is not the same on both sides is refused, and says so.
        let mut lopsided = g.clone();
        let mut at = lopsided.get_attribute("position").unwrap().array.clone();
        at[0] += 0.3;
        at[30] += 0.3;
        lopsided.set_attribute("position", BufferAttribute::new(at, 3));
        let e = left.mirrored(&lopsided, Axis::X, 1e-4).unwrap_err();
        assert!(e.0.contains("no partner"), "{e}");
        assert!(Shape::new(vec![]).mirrored(&g, Axis::X, 1e-4).is_err());
    }

    #[test]
    fn a_shape_split_in_two_sums_to_itself() {
        let g = face();
        let whole = shape(&g, |p| Vector3::new(0.0, 0.2 + 0.1 * p.z, 0.05));
        let (left, right) = whole.split(&g, Axis::X, 0.4).unwrap();
        near(&left.plus(&right).unwrap().deltas, &whole.deltas, 1e-6);
        for (i, p) in g.positions().unwrap().enumerate() {
            if p.x > 0.4 {
                assert_eq!(
                    (left.deltas[i], right.deltas[i]),
                    (whole.deltas[i], Vector3::ZERO)
                );
            } else if p.x < -0.4 {
                assert_eq!(left.deltas[i], Vector3::ZERO);
            } else if p.x.abs() < 1e-6 {
                assert!((left.deltas[i] - whole.deltas[i] * 0.5).length() < 1e-6);
            }
        }
        // The two halves of a shape that is the same on both sides are
        // each other's mirror.
        near(
            &left.mirrored(&g, Axis::X, 1e-4).unwrap().deltas,
            &right.deltas,
            1e-5,
        );
        // With no blend it is cut at the middle.
        let (l, r) = whole.split(&g, Axis::X, 0.0).unwrap();
        assert!(l
            .deltas
            .iter()
            .zip(&r.deltas)
            .all(|(l, r)| *l == Vector3::ZERO || *r == Vector3::ZERO));
        assert!((whole.scaled(2.0).reach() - 2.0 * whole.reach()).abs() < 1e-6);
    }

    #[test]
    fn a_shape_is_read_off_a_sculpt_or_a_morph_target() {
        let g = face();
        let s = shape(&g, |p| p * 0.1);
        let mut sculpted = g.clone();
        let moved: Vec<f32> = g
            .positions()
            .unwrap()
            .flat_map(|p| (p * 1.1).to_array())
            .collect();
        sculpted.set_attribute("position", BufferAttribute::new(moved.clone(), 3));
        near(
            &Shape::between(&g, &sculpted).unwrap().deltas,
            &s.deltas,
            1e-6,
        );
        assert!(Shape::between(&g, &SphereGeometry::new(1.0, 8, 6)).is_err());
        // As a whole-mesh target, and as offsets.
        let mut with = g.clone();
        with.set_morph_attribute("position", vec![BufferAttribute::new(moved, 3)]);
        near(&Shape::of_target(&with, 0).unwrap().deltas, &s.deltas, 1e-6);
        with.morph_targets_relative = true;
        near(
            &Shape::of_target(&with, 0).unwrap().deltas,
            &sculpted.positions().unwrap().collect::<Vec<_>>(),
            1e-6,
        );
        assert!(Shape::of_target(&with, 3).is_err());
    }

    /// A shape that swells a ball swells a finer ball laid on it the same.
    #[test]
    fn a_shape_is_carried_to_another_mesh() {
        let (coarse, fine) = (face(), SphereGeometry::new(1.0, 40, 30));
        let swell = |p: Vector3| p * (0.2 * (1.0 + p.y));
        let moved = shape(&coarse, swell).transferred(&coarse, &fine).unwrap();
        assert_eq!(moved.deltas.len(), fine.positions().unwrap().count());
        let want = shape(&fine, swell);
        // To within the coarse ball's facets.
        near(&moved.deltas, &want.deltas, 0.02);
        assert!(moved.reach() > 0.35);
    }

    #[test]
    fn steps_are_passed_through_and_combinations_come_on_together() {
        let g = face();
        let up = |y: f32| shape(&g, move |_| Vector3::new(0.0, y, 0.0));
        let side = |x: f32| shape(&g, move |_| Vector3::new(x, 0.0, 0.0));
        let mut rig = ShapeRig::new(&g).unwrap();
        let blink = rig.add("blink", up(-1.0)).unwrap();
        let smile = rig.add("smile", side(1.0)).unwrap();
        // Half closed, the lid is forward of the straight way down.
        let bulge = shape(&g, |_| Vector3::new(0.0, -0.5, 0.3));
        rig.add_step(blink, 0.5, bulge).unwrap();
        // Both on, the cheek should be at (1, -1, 0.4), not at the plain sum.
        rig.add_combination(&[blink, smile], shape(&g, |_| Vector3::new(1.0, -1.0, 0.4)))
            .unwrap();
        assert_eq!(
            rig.target_names(),
            ["blink", "smile", "blink@0.5", "blink+smile"]
        );
        assert_eq!((rig.find("smile"), rig.find("frown")), (Some(1), None));
        let first = |w: &[(usize, f32)]| rig.posed(w)[7] - g.positions().unwrap().nth(7).unwrap();
        let close = |a: Vector3, b: [f32; 3]| {
            assert!(
                (a - Vector3::new(b[0], b[1], b[2])).length() < 1e-6,
                "{a:?} {b:?}"
            )
        };
        close(first(&[]), [0.0, 0.0, 0.0]);
        close(first(&[(blink, 0.5)]), [0.0, -0.5, 0.3]);
        close(first(&[(blink, 0.25)]), [0.0, -0.25, 0.15]);
        close(first(&[(blink, 0.75)]), [0.0, -0.75, 0.15]);
        close(first(&[(blink, 1.0)]), [0.0, -1.0, 0.0]);
        close(first(&[(smile, 0.5)]), [0.5, 0.0, 0.0]);
        close(first(&[(smile, -1.0)]), [-1.0, 0.0, 0.0]);
        close(first(&[(smile, 1.5)]), [1.5, 0.0, 0.0]);
        // Together: the sculpted whole; half and half, a quarter of the fix.
        close(first(&[(blink, 1.0), (smile, 1.0)]), [1.0, -1.0, 0.4]);
        close(first(&[(blink, 1.0), (smile, 0.5)]), [0.5, -1.0, 0.2]);
        assert_eq!(
            rig.influences(&[(blink, 1.0), (smile, 0.5)]),
            [1.0, 0.5, 0.0, 0.5]
        );
        // Written to the mesh, the renderers' own blend gives the same.
        let with = rig.write(&g).unwrap();
        assert_eq!(with.morph_target_count(), 4);
        assert_eq!(with.morph_target_names[2], "blink@0.5");
        let mesh =
            crate::core::Mesh::new(with, crate::materials::StandardMaterial::default().into());
        let mut mesh = mesh;
        mesh.morph_influences = rig.influences(&[(blink, 0.75), (smile, 0.4)]);
        let drawn: Vec<Vector3> = mesh.posed_geometry().positions().unwrap().collect();
        near(&drawn, &rig.posed(&[(blink, 0.75), (smile, 0.4)]), 1e-5);
        // What cannot be is refused.
        assert!(rig.add_step(blink, 1.0, up(0.0)).is_err());
        assert!(rig.add_step(blink, 0.5, up(0.0)).is_err());
        assert!(rig.add_step(9, 0.5, up(0.0)).is_err());
        assert!(rig.add_combination(&[blink], up(0.0)).is_err());
        assert!(rig.add_combination(&[blink, 9], up(0.0)).is_err());
        assert!(rig.add("short", Shape::new(vec![Vector3::ZERO])).is_err());
        assert!(rig.write(&SphereGeometry::new(1.0, 8, 6)).is_err());
    }
}
