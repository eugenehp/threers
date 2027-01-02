//! Shaping a mesh with a brush.

use super::surface::{Surface, Touch, GONE};
use super::{times, Brush, BrushError};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::Vector3;
use std::collections::HashMap;

/// What a [`Sculptor`]'s brush does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Lifts the surface out, as far as a tenth of the radius a touch.
    #[default]
    Draw,
    /// Lifts each point along its own normal: swells.
    Inflate,
    /// Fills up to a plane a little over the surface, as clay put on.
    Clay,
    /// Draws points to where their neighbours are.
    Smooth,
    /// Towards a plane through the middle.
    Flatten,
    /// Draws points together.
    Pinch,
    /// Presses in and draws together: a sharp groove, or a ridge the other
    /// way round.
    Crease,
    /// Takes what is under it along with the pointer.
    Grab,
    /// Keeps what it touches from the other tools.
    Mask,
}

/// What a stroke changed.
#[derive(Debug, Clone)]
enum Step {
    Moved(Vec<(u32, Vector3)>),
    Masked(Vec<f32>),
    /// The whole mesh, where its triangles changed.
    All(Box<Surface>, Vec<f32>, Option<BufferGeometry>),
}

/// A mesh being shaped.
///
/// [`start`](Self::start) a stroke where the pointer meets the surface,
/// [`move_to`](Self::move_to) the next places and [`end`](Self::end) it. Each
/// stroke can be undone.
#[derive(Debug, Clone)]
pub struct Sculptor {
    pub tool: Tool,
    pub brush: Brush,
    /// Does the opposite: presses in, or wipes a mask.
    pub invert: bool,
    /// How long the sides of triangles are to be under the brush. `None`
    /// leaves the triangles as they are. With it a mesh loses what its
    /// vertices had but for places: UVs, colours and weights.
    pub detail: Option<f32>,
    surface: Surface,
    mask: Vec<f32>,
    /// What the mesh came with, while its triangles are the same.
    source: Option<BufferGeometry>,
    last: Option<Vector3>,
    /// Where each point was when the stroke started.
    was: HashMap<u32, Vector3>,
    whole: Option<(Box<Surface>, Vec<f32>, Option<BufferGeometry>)>,
    /// What a grab holds, how firmly and turned how, and where it took hold.
    held: Vec<(u32, f32, Vector3)>,
    done: Vec<Step>,
    undone: Vec<Step>,
}

impl Sculptor {
    pub fn new(geometry: &BufferGeometry) -> Result<Sculptor, BrushError> {
        let surface = Surface::new(geometry)?;
        Ok(Sculptor {
            tool: Tool::default(),
            brush: Brush::new(0.1),
            invert: false,
            detail: None,
            mask: vec![0.0; surface.points.len()],
            surface,
            source: Some(geometry.clone()),
            last: None,
            was: HashMap::new(),
            whole: None,
            held: Vec::new(),
            done: Vec::new(),
            undone: Vec::new(),
        })
    }

    /// The mesh as it is now, to aim at.
    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// Starts a stroke at a place on the surface.
    pub fn start(&mut self, at: Vector3) {
        self.end();
        self.last = Some(at);
        self.was.clear();
        let remeshes = self.detail.is_some() && !matches!(self.tool, Tool::Mask | Tool::Grab);
        if remeshes || self.tool == Tool::Mask {
            let source = if remeshes { self.source.take() } else { None };
            self.whole = Some((Box::new(self.surface.clone()), self.mask.clone(), source));
        }
        if self.tool == Tool::Grab {
            self.held.clear();
            let mut best: HashMap<u32, (f32, Vector3)> = HashMap::new();
            for (middle, flip) in self.brush.middles(at) {
                let touch = self.surface.nearest(middle);
                let patch = self.surface.patch(&touch, self.brush.radius);
                let near = self.surface.points_of(&patch, touch.at, self.brush.radius);
                for (i, far) in near {
                    let w = self.brush.at(far) * (1.0 - self.mask[i as usize]);
                    let e = best.entry(i).or_insert((0.0, flip));
                    if w > e.0 {
                        *e = (w, flip);
                    }
                }
            }
            self.held = best.into_iter().map(|(i, (w, f))| (i, w, f)).collect();
            for &(i, ..) in &self.held {
                self.was.insert(i, self.surface.points[i as usize]);
            }
        } else {
            self.dab(at);
            self.settle();
        }
    }

    /// Goes on to another place: on the surface, or wherever the pointer went
    /// for a [`Tool::Grab`].
    pub fn move_to(&mut self, at: Vector3) {
        let Some(last) = self.last else { return };
        if self.tool == Tool::Grab {
            // Held by where it took hold, so that it comes back with the
            // pointer.
            let way = (at - last) * (2.0 * self.brush.strength).min(1.0);
            for &(i, w, flip) in &self.held {
                self.surface.points[i as usize] = self.was[&i] + times(way, flip) * w;
            }
            self.settle();
            return;
        }
        let steps = self.brush.steps(last, at);
        let Some(&end) = steps.last() else { return };
        for p in steps {
            self.dab(p);
        }
        self.last = Some(end);
        self.settle();
    }

    /// Ends the stroke.
    pub fn end(&mut self) {
        if self.last.take().is_none() {
            return;
        }
        self.held.clear();
        let step = match self.whole.take() {
            Some((_, mask, _)) if self.tool == Tool::Mask => Step::Masked(mask),
            Some((surface, mask, source)) => Step::All(surface, mask, source),
            None => Step::Moved(self.was.drain().collect()),
        };
        self.was.clear();
        self.done.push(step);
        self.undone.clear();
    }

    /// Takes the last stroke back. Says whether there was one.
    pub fn undo(&mut self) -> bool {
        self.end();
        let Some(step) = self.done.pop() else {
            return false;
        };
        let back = self.turn_back(step);
        self.undone.push(back);
        true
    }

    /// Makes the last stroke taken back again.
    pub fn redo(&mut self) -> bool {
        let Some(step) = self.undone.pop() else {
            return false;
        };
        let back = self.turn_back(step);
        self.done.push(back);
        true
    }

    fn turn_back(&mut self, step: Step) -> Step {
        match step {
            Step::Moved(was) => {
                let now = was
                    .iter()
                    .map(|&(i, p)| {
                        (
                            i,
                            std::mem::replace(&mut self.surface.points[i as usize], p),
                        )
                    })
                    .collect::<Vec<_>>();
                let moved: Vec<u32> = now.iter().map(|p| p.0).collect();
                self.turn_normals(&moved);
                self.surface.refit();
                Step::Moved(now)
            }
            Step::Masked(mask) => Step::Masked(std::mem::replace(&mut self.mask, mask)),
            Step::All(surface, mask, source) => Step::All(
                Box::new(std::mem::replace(&mut self.surface, *surface)),
                std::mem::replace(&mut self.mask, mask),
                std::mem::replace(&mut self.source, source),
            ),
        }
    }

    /// How much each point is kept from the tools, 0 to 1, by the numbers of
    /// [`geometry`](Self::geometry)'s vertices.
    pub fn mask(&self) -> Vec<f32> {
        match &self.source {
            Some(_) => self
                .surface
                .of
                .iter()
                .map(|&i| self.mask[i as usize])
                .collect(),
            None => {
                let used = (0..self.mask.len()).filter(|&i| !self.surface.around[i].is_empty());
                used.map(|i| self.mask[i]).collect()
            }
        }
    }

    pub fn clear_mask(&mut self) {
        self.end();
        let zero = vec![0.0; self.mask.len()];
        let was = std::mem::replace(&mut self.mask, zero);
        self.done.push(Step::Masked(was));
        self.undone.clear();
    }

    /// The mesh as it is now. While its triangles are the same it keeps all
    /// that it came with but for its places and normals.
    pub fn geometry(&self) -> BufferGeometry {
        let s = &self.surface;
        let flat = |all: &mut dyn Iterator<Item = Vector3>| {
            BufferAttribute::new(all.flat_map(|p| [p.x, p.y, p.z]).collect(), 3)
        };
        if let Some(source) = &self.source {
            let mut g = source.clone();
            let of = || s.of.iter().map(|&i| i as usize);
            g.set_attribute("position", flat(&mut of().map(|i| s.points[i])));
            g.set_attribute("normal", flat(&mut of().map(|i| s.normals[i])));
            return g;
        }
        let mut name = vec![0u32; s.points.len()];
        let mut used = Vec::new();
        for i in (0..s.points.len()).filter(|&i| !s.around[i].is_empty()) {
            name[i] = used.len() as u32;
            used.push(i);
        }
        let mut g = BufferGeometry::new();
        g.set_attribute("position", flat(&mut used.iter().map(|&i| s.points[i])));
        g.set_attribute("normal", flat(&mut used.iter().map(|&i| s.normals[i])));
        let live = s.triangles.iter().filter(|t| t[0] != GONE).flatten();
        g.set_index(live.map(|&i| name[i as usize]).collect());
        g
    }

    fn turn_normals(&mut self, moved: &[u32]) {
        let mut all: Vec<u32> = moved
            .iter()
            .flat_map(|&i| &self.surface.around[i as usize])
            .flat_map(|&t| self.surface.triangles[t as usize])
            .collect();
        all.sort_unstable();
        all.dedup();
        for i in all {
            self.surface.normals[i as usize] = self.surface.normal(i as usize);
        }
    }

    fn settle(&mut self) {
        let moved: Vec<u32> = match &self.whole {
            None => self.was.keys().copied().collect(),
            Some(_) if self.tool == Tool::Mask => return,
            Some(_) => {
                self.surface.link();
                return;
            }
        };
        self.turn_normals(&moved);
        self.surface.refit();
    }

    /// One touch, and those it is mirrored to.
    fn dab(&mut self, at: Vector3) {
        let mut moves: HashMap<u32, Vector3> = HashMap::new();
        for (middle, _) in self.brush.middles(at) {
            let mut touch = self.surface.nearest(middle);
            // Beside the surface there is nothing to touch.
            if touch.at.distance_to(middle) > self.brush.radius {
                continue;
            }
            let mut patch = self.surface.patch(&touch, self.brush.radius);
            if let (Some(size), true) = (self.detail, self.tool != Tool::Mask) {
                self.surface.refine(&patch, size.max(1e-6), &mut self.mask);
                self.surface.build();
                touch = self.surface.nearest(middle);
                patch = self.surface.patch(&touch, self.brush.radius);
                let near = patch.iter().flat_map(|&t| self.surface.triangles[t]);
                let near: Vec<u32> = near.collect();
                self.turn_normals(&near);
            }
            let moved = self.touch(&touch, &patch);
            for (i, p) in moved {
                // Where two sides meet each has its say.
                let sum = moves.entry(i).or_insert(Vector3::ZERO);
                *sum = *sum + p;
            }
        }
        for (i, way) in moves {
            let p = &mut self.surface.points[i as usize];
            if self.whole.is_none() {
                self.was.entry(i).or_insert(*p);
            }
            *p = *p + way;
        }
    }

    /// How far each point goes from one touch.
    fn touch(&mut self, touch: &Touch, patch: &[usize]) -> Vec<(u32, Vector3)> {
        let (brush, s) = (self.brush, &self.surface);
        let near = s.points_of(patch, touch.at, brush.radius);
        let force: Vec<(u32, f32)> = near
            .iter()
            .map(|&(i, far)| (i, brush.at(far) * brush.strength))
            .collect();
        if self.tool == Tool::Mask {
            let to = if self.invert { 0.0 } else { 1.0 };
            for (i, w) in force {
                let m = &mut self.mask[i as usize];
                *m += (to - *m) * w.clamp(0.0, 1.0);
            }
            return Vec::new();
        }
        let free = |i: u32| 1.0 - self.mask[i as usize];
        // The mean of what is under it, and the way out there.
        let (mut middle, mut out, mut sum) = (Vector3::ZERO, Vector3::ZERO, 0.0);
        for &(i, w) in &force {
            middle = middle + s.points[i as usize] * w;
            out = out + s.normals[i as usize] * w;
            sum += w;
        }
        if sum <= 0.0 {
            return Vec::new();
        }
        let middle = middle * (1.0 / sum);
        let out = if out.length() > 0.0 {
            out.normalize()
        } else {
            touch.normal
        };
        let way = if self.invert { -1.0 } else { 1.0 };
        let lift = 0.1 * brush.radius * way;
        let mut moves: Vec<(u32, Vector3)> = Vec::with_capacity(force.len());
        for &(i, w) in &force {
            let p = s.points[i as usize];
            let flat = |d: Vector3| d - out * d.dot(out);
            let m = match self.tool {
                Tool::Draw => out * lift,
                Tool::Inflate => s.normals[i as usize] * lift,
                Tool::Clay => {
                    let over = (middle + out * lift - p).dot(out);
                    // Only up to the plane, or down to it.
                    out * if over * way > 0.0 { over } else { 0.0 }
                }
                Tool::Flatten => out * (middle - p).dot(out),
                Tool::Pinch => flat(touch.at - p) * (0.3 * way),
                Tool::Crease => flat(touch.at - p) * 0.3 - out * lift,
                Tool::Smooth => {
                    let round = s.neighbours(i);
                    // At an open edge it goes along that only.
                    let edge: Vec<u32> = round
                        .iter()
                        .copied()
                        .filter(|j| {
                            let at = &s.around[*j as usize];
                            at.iter()
                                .filter(|t| s.around[i as usize].contains(t))
                                .count()
                                == 1
                        })
                        .collect();
                    let of = if edge.is_empty() { &round } else { &edge };
                    let sum = of
                        .iter()
                        .fold(Vector3::ZERO, |s, &j| s + self.surface.points[j as usize]);
                    sum * (1.0 / of.len().max(1) as f32) - p
                }
                Tool::Grab | Tool::Mask => Vector3::ZERO,
            };
            moves.push((i, m * (w * free(i))));
        }
        moves
    }
}
