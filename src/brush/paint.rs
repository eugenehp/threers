//! Painting on a mesh: how it follows its joints, its vertex colours, and its
//! texture.

use super::surface::{Surface, Touch, GONE};
use super::{Brush, BrushError};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::{Color, Vector3};
use crate::rigging::strongest;
use crate::textures::{Texture, TextureFormat};
use std::collections::HashMap;

fn fail<T>(m: impl Into<String>) -> Result<T, BrushError> {
    Err(BrushError(m.into()))
}

/// Which points a brush reaches from a place and its mirrored ones, and how
/// strongly: the strongest where several do.
fn reach(surface: &Surface, brush: &Brush, at: Vector3) -> HashMap<u32, f32> {
    let mut out: HashMap<u32, f32> = HashMap::new();
    for (middle, _) in brush.middles(at) {
        let touch = surface.nearest(middle);
        let patch = surface.patch(&touch, brush.radius);
        for (i, far) in surface.points_of(&patch, touch.at, brush.radius) {
            let w = out.entry(i).or_insert(0.0);
            *w = w.max(brush.at(far) * brush.strength);
        }
    }
    out
}

/// Changes how much a mesh follows each of its joints.
///
/// The shares of a vertex always add up to one: what one joint gets the others
/// lose, as much as they have.
///
/// ```
/// use threers::brush::{Brush, WeightPainter};
/// use threers::{BoxGeometry, BufferAttribute, Vector3};
///
/// // A box that follows joint 0 all over.
/// let mut g = BoxGeometry::new(1.0, 1.0, 1.0);
/// let n = g.get_attribute("position").unwrap().count();
/// g.set_attribute("joint", BufferAttribute::new(vec![0.0; n * 4], 4));
/// g.set_attribute("weight", BufferAttribute::new([1.0, 0.0, 0.0, 0.0].repeat(n), 4));
/// let mut painter = WeightPainter::new(&g)?;
/// let brush = Brush::new(0.5).strength(1.0);
/// painter.paint(&brush, Vector3::new(0.5, 0.5, 0.5), 1, 1.0);
/// painter.apply(&mut g);
/// assert_eq!(g.get_attribute("joint").unwrap().array.iter().copied().fold(0.0, f32::max), 1.0);
/// # Ok::<(), threers::brush::BrushError>(())
/// ```
#[derive(Debug, Clone)]
pub struct WeightPainter {
    surface: Surface,
    /// Of each point, the joints and their shares.
    weights: Vec<Vec<(u32, f32)>>,
    /// Joints that keep their shares whatever is painted.
    locked: Vec<u32>,
}

impl WeightPainter {
    /// For a geometry with `joint` and `weight` attributes, in its rest pose
    /// or the one it has on screen.
    pub fn new(geometry: &BufferGeometry) -> Result<WeightPainter, BrushError> {
        let surface = Surface::new(geometry)?;
        let get = |n: &str| geometry.get_attribute(n).filter(|a| a.item_size == 4);
        let (Some(joint), Some(weight)) = (get("joint"), get("weight")) else {
            return fail("the mesh has no weights: a rig's weigh gives it some");
        };
        let mut weights = vec![Vec::new(); surface.points.len()];
        for (v, &i) in surface.of.iter().enumerate() {
            let own: &mut Vec<(u32, f32)> = &mut weights[i as usize];
            if own.is_empty() {
                let four = v * 4..v * 4 + 4;
                let all = joint.array[four.clone()].iter().zip(&weight.array[four]);
                own.extend(all.map(|(j, w)| (*j as u32, *w)).filter(|w| w.1 > 0.0));
            }
        }
        Ok(WeightPainter {
            surface,
            weights,
            locked: Vec::new(),
        })
    }

    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// Keeps a joint's shares as they are, or lets them change again.
    pub fn lock(&mut self, joint: u32, on: bool) {
        self.locked.retain(|j| *j != joint);
        if on {
            self.locked.push(joint);
        }
    }

    /// Draws a joint's share to `value` where the brush touches.
    pub fn paint(&mut self, brush: &Brush, at: Vector3, joint: u32, value: f32) {
        if self.locked.contains(&joint) {
            return;
        }
        for (i, w) in reach(&self.surface, brush, at) {
            let own = &self.weights[i as usize];
            let now = own.iter().find(|o| o.0 == joint).map_or(0.0, |o| o.1);
            self.set(i, joint, now + (value - now) * w.clamp(0.0, 1.0));
        }
    }

    /// Evens out a joint's shares where the brush touches.
    pub fn smooth(&mut self, brush: &Brush, at: Vector3, joint: u32) {
        if self.locked.contains(&joint) {
            return;
        }
        let share = |i: u32| {
            let own = &self.weights[i as usize];
            own.iter().find(|o| o.0 == joint).map_or(0.0, |o| o.1)
        };
        let all: Vec<(u32, f32)> = reach(&self.surface, brush, at)
            .into_iter()
            .map(|(i, w)| {
                let round = self.surface.neighbours(i);
                let mean = round.iter().map(|&j| share(j)).sum::<f32>() / round.len().max(1) as f32;
                (i, share(i) + (mean - share(i)) * w.clamp(0.0, 1.0))
            })
            .collect();
        for (i, v) in all {
            self.set(i, joint, v);
        }
    }

    fn set(&mut self, i: u32, joint: u32, value: f32) {
        let own = &mut self.weights[i as usize];
        let held: f32 = (own.iter())
            .filter(|o| o.0 != joint && self.locked.contains(&o.0))
            .map(|o| o.1)
            .sum();
        let free = (1.0 - held).max(0.0);
        let others: f32 = (own.iter())
            .filter(|o| o.0 != joint && !self.locked.contains(&o.0))
            .map(|o| o.1)
            .sum();
        // Nothing else to take what it loses: it keeps it.
        let value = if others > 0.0 {
            value.clamp(0.0, free)
        } else {
            free
        };
        for o in own.iter_mut() {
            if o.0 != joint && !self.locked.contains(&o.0) {
                o.1 *= (free - value) / others.max(1e-30);
            }
        }
        match own.iter_mut().find(|o| o.0 == joint) {
            Some(o) => o.1 = value,
            None => own.push((joint, value)),
        }
        own.retain(|o| o.1 > 1e-5);
    }

    /// A joint's share at each vertex, to show it.
    pub fn shares(&self, joint: u32) -> Vec<f32> {
        let of = |&i: &u32| {
            let own = &self.weights[i as usize];
            own.iter().find(|o| o.0 == joint).map_or(0.0, |o| o.1)
        };
        self.surface.of.iter().map(of).collect()
    }

    /// Writes the four strongest of each vertex to a geometry with the same
    /// vertices.
    pub fn apply(&self, geometry: &mut BufferGeometry) {
        let n = self.surface.of.len();
        let (mut joint, mut weight) = (Vec::with_capacity(n * 4), Vec::with_capacity(n * 4));
        for &i in &self.surface.of {
            let four = strongest(&self.weights[i as usize]);
            joint.extend(four.map(|f| f.0 as f32));
            weight.extend(four.map(|f| f.1));
        }
        geometry.set_attribute("joint", BufferAttribute::new(joint, 4));
        geometry.set_attribute("weight", BufferAttribute::new(weight, 4));
    }
}

/// Paints vertex colours, as fine as the mesh is.
#[derive(Debug, Clone)]
pub struct ColorPainter {
    surface: Surface,
    colors: Vec<[f32; 3]>,
}

impl ColorPainter {
    /// White where the mesh has no colours yet.
    pub fn new(geometry: &BufferGeometry) -> Result<ColorPainter, BrushError> {
        let surface = Surface::new(geometry)?;
        let n = surface.of.len();
        let colors = match geometry.get_attribute("color") {
            Some(a) if a.item_size >= 3 && a.count() == n => (0..n)
                .map(|i| [0, 1, 2].map(|k| a.array[i * a.item_size + k]))
                .collect(),
            _ => vec![[1.0; 3]; n],
        };
        Ok(ColorPainter { surface, colors })
    }

    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// Towards a colour where the brush touches.
    pub fn paint(&mut self, brush: &Brush, at: Vector3, color: Color) {
        let force = reach(&self.surface, brush, at);
        let to = [color.r, color.g, color.b];
        for (c, i) in self.colors.iter_mut().zip(&self.surface.of) {
            if let Some(w) = force.get(i) {
                for k in 0..3 {
                    c[k] += (to[k] - c[k]) * w.clamp(0.0, 1.0);
                }
            }
        }
    }

    /// Writes the colours to a geometry with the same vertices.
    pub fn apply(&self, geometry: &mut BufferGeometry) {
        let all = self.colors.iter().flatten().copied().collect();
        geometry.set_attribute("color", BufferAttribute::new(all, 3));
    }
}

/// How paint goes on a [`Canvas`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Add,
    /// Makes what is there clear.
    Erase,
}

/// A texture to paint on through the mesh that wears it.
///
/// The brush is round on the mesh, however its UVs lie, and goes over their
/// seams. Within one stroke paint does not build up: a slow hand leaves no
/// darker mark.
///
/// ```
/// use threers::brush::{Brush, Canvas};
/// use threers::{Color, SphereGeometry, Vector3};
///
/// let ball = SphereGeometry::new(1.0, 32, 16);
/// let mut canvas = Canvas::new(&ball, 256, 128, [255; 4])?;
/// let brush = Brush::new(0.4).strength(1.0);
/// canvas.start(&brush, Vector3::new(0.0, 0.0, 1.0), Color::from_hex(0xff0000));
/// canvas.move_to(Vector3::new(1.0, 0.0, 0.0));
/// canvas.end();
/// assert!(canvas.texture().data.chunks(4).any(|p| p == [255, 0, 0, 255]));
/// assert!(canvas.undo());
/// assert!(canvas.texture().data.iter().all(|&b| b == 255));
/// # Ok::<(), threers::brush::BrushError>(())
/// ```
#[derive(Debug, Clone)]
pub struct Canvas {
    pub blend: Blend,
    surface: Surface,
    /// The corners of each triangle in texels, from the first in the data.
    uv: Vec<[[f32; 2]; 3]>,
    texture: Texture,
    /// Texels beside the mesh's parts, and those they are like: a smooth look
    /// at the edge of one reads them.
    margin: Vec<(u32, u32)>,
    stroke: Option<Stroke>,
    done: Vec<Vec<(u32, [u8; 4])>>,
    undone: Vec<Vec<(u32, [u8; 4])>>,
}

#[derive(Debug, Clone)]
struct Stroke {
    brush: Brush,
    color: [u8; 3],
    last: Vector3,
    /// What each texel was, and how much paint it has.
    was: HashMap<u32, ([u8; 4], f32)>,
}

/// How far beside a part of the mesh its colours go on, in texels.
const MARGIN: usize = 4;

impl Canvas {
    /// An empty picture of one colour on a mesh with a `uv` attribute.
    pub fn new(
        geometry: &BufferGeometry,
        width: u32,
        height: u32,
        fill: [u8; 4],
    ) -> Result<Canvas, BrushError> {
        let data = fill.repeat(width as usize * height as usize);
        let texture = Texture::new(width, height, TextureFormat::Rgba8UnormSrgb, data);
        Canvas::on(geometry, texture)
    }

    /// A picture that is there already, in eight bits a channel.
    pub fn on(geometry: &BufferGeometry, texture: Texture) -> Result<Canvas, BrushError> {
        let eight = matches!(
            texture.format,
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
        );
        let (w, h) = (texture.width as usize, texture.height as usize);
        if !eight || w == 0 || h == 0 || texture.data.len() != w * h * 4 {
            return fail("only RGBA pictures of eight bits can be painted on");
        }
        let surface = Surface::new(geometry)?;
        let Some(uv) = geometry.get_attribute("uv").filter(|a| a.item_size == 2) else {
            return fail("the mesh has no UVs to paint by");
        };
        let uv: Vec<[[f32; 2]; 3]> = (0..geometry.triangle_count())
            .map(|t| {
                geometry.triangle(t).map(|i| {
                    let (u, v) = (uv.array[i as usize * 2], uv.array[i as usize * 2 + 1]);
                    let v = if texture.flip_y { 1.0 - v } else { v };
                    [u * w as f32, v * h as f32]
                })
            })
            .collect();
        // Which texels the mesh wears, and the nearest of those to the rest.
        let mut like = vec![u32::MAX; w * h];
        for (t, c) in uv.iter().enumerate() {
            if surface.triangles[t][0] != GONE {
                texels(*c, w, h, |i, _| like[i] = i as u32);
            }
        }
        let mut margin = Vec::new();
        let mut rim: Vec<usize> = (0..w * h).filter(|&i| like[i] != u32::MAX).collect();
        for _ in 0..MARGIN {
            let mut next = Vec::new();
            for i in rim {
                let (x, y) = (i % w, i / w);
                let round = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < w).then(|| i + 1),
                    (y > 0).then(|| i - w),
                    (y + 1 < h).then(|| i + w),
                ];
                for j in round.into_iter().flatten() {
                    if like[j] == u32::MAX {
                        like[j] = like[i];
                        margin.push((j as u32, like[i]));
                        next.push(j);
                    }
                }
            }
            rim = next;
        }
        Ok(Canvas {
            blend: Blend::default(),
            surface,
            uv,
            texture,
            margin,
            stroke: None,
            done: Vec::new(),
            undone: Vec::new(),
        })
    }

    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// The picture as it is now, for a material. It stays the same texture to
    /// the renderer, which takes up what changed.
    pub fn texture(&self) -> &Texture {
        &self.texture
    }

    /// Starts a stroke of a colour at a place on the mesh. The brush's
    /// strength is how well the paint covers.
    pub fn start(&mut self, brush: &Brush, at: Vector3, color: Color) {
        self.end();
        let hex = color.to_hex();
        self.stroke = Some(Stroke {
            brush: *brush,
            color: [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8],
            last: at,
            was: HashMap::new(),
        });
        self.dabs(&[at]);
    }

    /// Goes on to another place.
    pub fn move_to(&mut self, at: Vector3) {
        let Some(s) = &mut self.stroke else { return };
        let steps = s.brush.steps(s.last, at);
        if let Some(&end) = steps.last() {
            s.last = end;
            self.dabs(&steps);
        }
    }

    /// Ends the stroke.
    pub fn end(&mut self) {
        if let Some(s) = self.stroke.take() {
            self.done
                .push(s.was.into_iter().map(|(i, w)| (i, w.0)).collect());
            self.undone.clear();
        }
    }

    /// Takes the last stroke back. Says whether there was one.
    pub fn undo(&mut self) -> bool {
        self.end();
        let Some(was) = self.done.pop() else {
            return false;
        };
        let now = self.write(was);
        self.undone.push(now);
        true
    }

    /// Makes the last stroke taken back again.
    pub fn redo(&mut self) -> bool {
        let Some(was) = self.undone.pop() else {
            return false;
        };
        let now = self.write(was);
        self.done.push(now);
        true
    }

    /// Writes texels, those beside the mesh that are like them too, and gives
    /// what was there.
    fn write(&mut self, new: Vec<(u32, [u8; 4])>) -> Vec<(u32, [u8; 4])> {
        let data = std::sync::Arc::make_mut(&mut self.texture.data);
        let mut was = Vec::with_capacity(new.len());
        for (i, p) in &new {
            let at = &mut data[*i as usize * 4..][..4];
            was.push((*i, [at[0], at[1], at[2], at[3]]));
            at.copy_from_slice(p);
        }
        let new: HashMap<u32, [u8; 4]> = new.into_iter().collect();
        for (to, from) in &self.margin {
            if let Some(p) = new.get(from) {
                data[*to as usize * 4..][..4].copy_from_slice(p);
            }
        }
        self.texture.mips.clear();
        self.texture.upload_seq += 1;
        was
    }

    fn dabs(&mut self, places: &[Vector3]) {
        let Some(mut stroke) = self.stroke.take() else {
            return;
        };
        let (w, h) = (self.texture.width as usize, self.texture.height as usize);
        let brush = stroke.brush;
        let mut new: HashMap<u32, f32> = HashMap::new();
        for at in places.iter().flat_map(|p| brush.middles(*p)).map(|m| m.0) {
            let touch: Touch = self.surface.nearest(at);
            for t in self.surface.patch(&touch, brush.radius) {
                let c = self.surface.corners(t);
                texels(self.uv[t], w, h, |i, s| {
                    let p = c[0] * s[0] + c[1] * s[1] + c[2] * s[2];
                    let force = brush.at(p.distance_to(touch.at));
                    if force > 0.0 {
                        let e = new.entry(i as u32).or_insert(0.0);
                        *e = e.max(force);
                    }
                });
            }
        }
        let mut write = Vec::with_capacity(new.len());
        for (i, force) in new {
            let p = &self.texture.data[i as usize * 4..][..4];
            let e = stroke
                .was
                .entry(i)
                .or_insert(([p[0], p[1], p[2], p[3]], 0.0));
            if force <= e.1 {
                continue;
            }
            e.1 = force;
            write.push((i, self.mixed(e.0, stroke.color, force * brush.strength)));
        }
        self.write(write);
        self.stroke = Some(stroke);
    }

    /// A texel with so much paint on it.
    fn mixed(&self, under: [u8; 4], paint: [u8; 3], share: f32) -> [u8; 4] {
        let share = share.clamp(0.0, 1.0);
        let [r, g, b, a] = under.map(|c| f32::from(c) / 255.0);
        let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        if self.blend == Blend::Erase {
            return [under[0], under[1], under[2], byte(a * (1.0 - share))];
        }
        // What is under it counts as far as it is there.
        let out = share + a * (1.0 - share);
        let mix = |u: f32, p: u8| {
            let p = f32::from(p) / 255.0;
            let over = match self.blend {
                Blend::Normal | Blend::Erase => p,
                Blend::Multiply => u * p,
                Blend::Screen => u + p - u * p,
                Blend::Add => (u + p).min(1.0),
            };
            let over = p + (over - p) * a;
            byte((over * share + u * a * (1.0 - share)) / out.max(1e-6))
        };
        [
            mix(r, paint[0]),
            mix(g, paint[1]),
            mix(b, paint[2]),
            byte(out),
        ]
    }
}

/// The texels whose middles a triangle covers, and a few it only touches, with
/// the shares of its corners there.
fn texels(c: [[f32; 2]; 3], w: usize, h: usize, mut each: impl FnMut(usize, [f32; 3])) {
    let [a, b, d] = c;
    let cross = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let area = cross(a, b, d);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    let of = |k: usize, f: fn(f32, f32) -> f32| f(f(a[k], b[k]), d[k]);
    let lo = [0, 1].map(|k| of(k, f32::min).floor().max(0.0) as usize);
    let hi = [(0, w), (1, h)].map(|(k, n)| (of(k, f32::max).ceil().max(0.0) as usize).min(n));
    // Half a texel over its edges: what a smooth look there reads.
    let long = |p: [f32; 2], q: [f32; 2]| (q[0] - p[0]).hypot(q[1] - p[1]);
    let over = [long(b, d), long(d, a), long(a, b)].map(|l| 0.5 * l / area.abs());
    for y in lo[1]..hi[1] {
        for x in lo[0]..hi[0] {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let s = [cross(b, d, p), cross(d, a, p), cross(a, b, p)].map(|s| s / area);
            if (0..3).all(|k| s[k] >= -over[k]) {
                let s = s.map(|s| s.max(0.0));
                let sum = s[0] + s[1] + s[2];
                each(y * w + x, s.map(|s| s / sum));
            }
        }
    }
}
